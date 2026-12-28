#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(
    clippy::implicit_clone,
    clippy::map_unwrap_or,
    clippy::redundant_closure_for_method_calls
)]
use crate::design::spatial_glass::GlassRect;
use crate::dock::badge_motion::BadgePose;
use crate::dock::dcomp::color_rgba;
use crate::dock::*;
use crate::ui::flyout::FlyoutButton;
use opentaskbar_core::settings::DockShellStyle;
use opentaskbar_ui::chip_look::TailAction;
use opentaskbar_ui::motion::snap_if_rest;
use windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT_MEDIUM;
use windows_sys::Win32::Foundation::SIZE;
use windows_sys::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, SelectObject,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    HWND_TOPMOST, MA_NOACTIVATE, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SetWindowPos,
    ShowWindow, ULW_ALPHA, UpdateLayeredWindow, WM_MOUSEACTIVATE, WS_EX_LAYERED, WS_EX_TRANSPARENT,
};

pub(super) fn mosaic_binding_changed(bound: (&str, bool, u64), current: (&str, bool, u64)) -> bool {
    bound != current
}

/// Chips the once-a-second background tick repaints while a widget flyout's
/// modal loop holds the dock timer: the clock's seconds, media progress and the
/// widget the flyout belongs to. Other chips keep their data fresh through the
/// runtime tick and are repainted by the next full dock tick.
pub(super) fn background_chip_repaints(id: &str, open_id: Option<&str>) -> bool {
    matches!(id, "clock" | "media") || open_id == Some(id)
}

fn position_shell_bubble(
    node: &VisualNode,
    surface: &IDCompositionSurface,
    size_px: f32,
    box_px: (f32, f32, f32),
    scale: f32,
    shift_px: (f32, f32),
) {
    let (left, top, cell) = box_px;
    let inset = (cell - size_px * scale) * 0.5;
    node.set_content(Some(surface));
    node.set_transform(
        scale,
        scale,
        left + inset + shift_px.0,
        top + inset + shift_px.1,
    );
}

const CHIP_HOVER_FADE: Duration = Duration::from_millis(120);
/// Edge of an app overlay badge (`SetOverlayIcon`), matching the numbered badge pill height.
const OVERLAY_BADGE_DIPS: f32 = 18.0;

impl WidgetVisual {
    fn position_glass_hover(
        &mut self,
        dcomp: &DcompEngine,
        rect: GlassRect,
        hovered: bool,
        animate: bool,
        now: Instant,
    ) {
        if !hovered && (self.glass_hover.is_none() || self.bg.opacity.is_none()) {
            self.bg.hide();
            return;
        }
        let size_px = (rect.w_px as u32, rect.h_px as u32);
        let radius_px = rect.radius_px;
        let target = if hovered { 1.0 } else { 0.0 };
        let needs_surface = self
            .glass_hover
            .as_ref()
            .is_none_or(|hover| hover.size_px != size_px || hover.radius_px != radius_px);
        if needs_surface {
            let surface = match dcomp.create_rounded_rect_surface(
                size_px.0,
                size_px.1,
                radius_px,
                (255, 255, 255, 0.075),
            ) {
                Ok(surface) => surface,
                Err(error) => {
                    dcomp::log_graphics_error(
                        "Glass hover surface creation failed",
                        format_args!("({}x{}): {error}", size_px.0, size_px.1),
                    );
                    self.bg.hide();
                    return;
                }
            };
            if let Err(error) = self.bg.try_set_content(Some(&surface)) {
                dcomp::log_graphics_error("Glass hover SetContent failed", &error);
                self.bg.hide();
                return;
            }
        }
        if needs_surface
            || self
                .glass_hover
                .as_ref()
                .is_some_and(|hover| hover.target != target)
        {
            let from = if animate {
                self.glass_hover.as_ref().map_or(0.0, |hover| {
                    let progress = (now.saturating_duration_since(hover.started).as_secs_f32()
                        / CHIP_HOVER_FADE.as_secs_f32())
                    .min(1.0);
                    hover.from + (hover.target - hover.from) * progress
                })
            } else {
                target
            };
            dcomp.animate_node_opacity(&self.bg, from, target, CHIP_HOVER_FADE.as_secs_f32());
            self.glass_hover = Some(GlassChipHover {
                size_px,
                radius_px,
                from,
                target,
                started: now,
            });
        }
        self.bg.set_transform(1.0, 1.0, rect.x_px, rect.y_px);
    }
}

/// Places a count or dot badge at its corner (physical px), scaled about its center.
fn place_badge(badge: &VisualNode, corner: (f32, f32), size_px: f32, small: f32, pose: BadgePose) {
    let scale = small * pose.scale;
    let inset = size_px * (1.0 - pose.scale) * 0.5;
    badge.set_rect_and_opacity(
        scale,
        scale,
        corner.0.round() + inset,
        corner.1.round() + inset,
        pose.opacity,
    );
}

impl DockState {
    /// Whether the glass hover light exists for this dock: the spatial glass
    /// host must be attached with its pointer light turned on. Without it the
    /// smoothing channels would spin for nothing, so every aim/step is gated.
    pub(crate) fn glass_light_available(&self) -> bool {
        self.spatial_glass
            .as_ref()
            .is_some_and(|glass| glass.pointer_light_enabled())
    }

    /// Aims the glass hover light at the pointer (window px). Called at most
    /// once per coalesced `WM_MOUSEMOVE`; the follow spring does the gliding
    /// on the next frame, so a 1-8 kHz mouse never commits more than that.
    pub(crate) fn aim_glass_light(&mut self, x_px: f32, y_px: f32) {
        if !self.glass_light_available() {
            return;
        }
        self.glass_light
            .aim(x_px, y_px, self.animations_effective());
        self.ensure_animation();
    }

    /// The pointer left the dock: the light freezes in place and its intensity
    /// fades out with the shared `Gentle` settle, then parks off-screen.
    pub(crate) fn exit_glass_light(&mut self) {
        if !self.glass_light_available() {
            // No smoothing to run: park the light immediately as before.
            if let Some(glass) = &mut self.spatial_glass {
                glass.clear_pointer();
            }
            return;
        }
        self.glass_light.exit(self.animations_effective());
        self.ensure_animation();
    }

    pub(crate) fn update_visuals(&mut self) {
        self.invalidate_layout();
        self.draw_frame(None);
    }

    /// Returns whether the window input region is current after the commit.
    pub(crate) fn draw_frame(&mut self, prepared: Option<sync::FrameGeometry>) -> bool {
        if crate::dock::dcomp::recovery::suppressed() {
            // A graphics fault is waiting for its backed-off retry: submitting
            // more work would only hammer the lost device.
            return false;
        }
        crate::dock::widget_transfer::set_surface_bounds(
            self.hwnd,
            self.visible_pill_screen_rect(),
        );
        let now = Instant::now();
        if self.sync_hover_effect(now) {
            self.ensure_animation();
        }
        let animations = self.icon_animations;
        let badge_motion_on = micro_animations_effective(&self.settings);
        let dpi = self.dpi;
        let profile = self.size_profile();
        let base = profile.cell;
        let icon_size = profile.icon;
        let mut scratch = std::mem::take(&mut self.frame_scratch);
        let frame = if let Some(frame) = prepared {
            if scratch.placed_cells.is_empty() {
                self.place_frame_cells(&frame, &scratch.widths, &mut scratch.placed_cells);
            }
            frame
        } else {
            self.frame_geometry(now, &mut scratch)
        };
        // The final placed cells are known: mirror them into the accessible
        // child windows once per painted frame (never from hit testing).
        self.sync_accessible(&frame, &scratch.placed_cells);
        let (win_w, win_h) = frame.window;
        let (pill_left, pill_top, pill_w, pill_h) = frame.pill;
        let sm = frame.scroll;
        let slot_count = self.slots.len().min(self.slot_visuals.len());
        scratch.reset(slot_count, sm.apps_start_x, self.stack_visuals.len());
        let FrameScratch {
            app_centers,
            stack_rects,
            widget_rects,
            placed_cells: content,
            ..
        } = &mut scratch;

        // Auto-hide slide translation on root visual (zero child recalculation).
        // While a native compositor flight plays, the root offsets/opacity are
        // bound to its curves; a static write here would fight them, so only
        // the CPU-side progress is kept fresh for hit testing and the settle.
        if self.hide_native {
            self.hide_motion.sample(now);
        }
        let native_hide_flight = self.hide_native && self.hide_motion.active;
        let edge = effective_edge(&self.settings);
        let vertical = layout::is_vertical(edge);
        let axis = layout::axis_for_edge(edge);
        let pill_thickness = if vertical { pill_w } else { pill_h };
        let hide_shift_px = (self.hide_motion.value
            * hide_offset(edge, pill_thickness + VERTICAL_EDGE_GAP + 10.0)
            * dpi)
            .round();
        let (hide_x_px, hide_y_px) = if vertical {
            (hide_shift_px, 0.0)
        } else {
            (0.0, hide_shift_px)
        };
        // OLED burn-in care: a deterministic 1-2 px cyclic nudge of the whole dock
        // content (zero when disabled; O(1), no extra frames).
        let (burn_dx, burn_dy) =
            burn_in_shift_px(&self.settings, self.burn_in_epoch.elapsed().as_secs() / 60);
        let hide_x_px = hide_x_px + (burn_dx as f32 * dpi).round();
        let hide_y_px = hide_y_px + (burn_dy as f32 * dpi).round();
        if !native_hide_flight {
            self.dcomp.set_root_offset_x(hide_x_px);
            self.dcomp.set_root_offset_y(hide_y_px);
        }
        let hide_opacity = (1.0 - self.hide_motion.value * 0.85).clamp(0.0, 1.0);
        if !native_hide_flight && (hide_opacity - self.hide_opacity_applied).abs() > f32::EPSILON {
            let target_alpha = (self.ambient_opacity * hide_opacity).clamp(0.0, 1.0);
            self.dcomp
                .animate_root_opacity(target_alpha, target_alpha, 0.0);
            if let Some(ref mut glass) = self.spatial_glass {
                glass.set_opacity(target_alpha);
            }
            self.hide_opacity_applied = hide_opacity;
        }

        let pill_rect = frame.rect();
        let (main_start, main_end) = axis.main_span(pill_rect);
        let pill_span = (main_start, main_end);
        let rtl_horiz = layout::rtl_horizontal(axis);
        let (cross_start, cross_end) = axis.cross_span(pill_rect);
        let (apps_span, tray_span) = self.shell_island_spans(&sm, pill_rect, frame.apps_w, content);
        let to_pixels = |(start, end): (f32, f32)| {
            let (start, end) = axis.phys_main_span(pill_span, start, end);
            let rect = axis.rect(start, cross_start, end, cross_end);
            let x_px = (rect.0 * dpi).round();
            let y_px = (rect.1 * dpi).round();
            GlassRect {
                x_px,
                y_px,
                w_px: ((rect.2 * dpi).round() - x_px).max(1.0),
                h_px: ((rect.3 * dpi).round() - y_px).max(1.0),
                radius_px: self.pill_radius_dips * dpi,
            }
        };
        let apps_rect = to_pixels(apps_span);
        let tray_rect = tray_span.map(to_pixels);
        let glass_animating = self.is_animating() || self.resize_drag.is_some();
        if let Some(glass) = &mut self.spatial_glass {
            #[cfg(nui_counters)]
            let material_started = std::time::Instant::now();
            if let Err(error) = glass.sync_rects_paced(
                apps_rect,
                tray_rect,
                dpi,
                (hide_x_px, hide_y_px),
                glass_animating,
            ) {
                self.dcomp.note_failure(&error);
                if glass.keeps_failing() {
                    dcomp::recovery::use_plain_surface();
                    // SAFETY: posts to this dock's own window on its UI thread;
                    // the switch must not run in the middle of a frame.
                    unsafe { PostMessageW(self.hwnd as HWND, WM_APP_GRAPHICS_FAULT, 0, 0) };
                }
            }
            #[cfg(nui_counters)]
            crate::dock::dcomp::counters::record_material_update(material_started.elapsed());
            if let Some(wait) = glass.pending_look() {
                let wait = wait.as_millis() as u32 + 1;
                // SAFETY: a one-shot timer on this dock's own window; arming it
                // again only moves it.
                unsafe { SetTimer(self.hwnd as HWND, TIMER_GLASS_LOOK, wait, None) };
            }
            // The hover light only moves composition properties (offset +
            // intensity); the sheen surface itself is never re-rasterized.
            self.glass_light.apply(glass);
        }
        if self.settings.dock_shell_style == DockShellStyle::Bare {
            self.pill.hide();
        } else if vertical {
            self.pill.position_vertical(
                apps_rect.x_px,
                apps_rect.y_px,
                apps_rect.w_px,
                apps_rect.h_px,
            );
        } else {
            self.pill
                .position(apps_rect.x_px, apps_rect.y_px, apps_rect.w_px);
        }
        if let Some(pill) = &self.pill_tray {
            if let Some(rect) = tray_rect {
                if vertical {
                    pill.position_vertical(rect.x_px, rect.y_px, rect.w_px, rect.h_px);
                } else {
                    pill.position(rect.x_px, rect.y_px, rect.w_px);
                }
            } else {
                pill.hide();
            }
        }

        let (_, icon_base_bottom, dot_top) = app_icon_vertical_metrics(pill_top, pill_h, icon_size);

        // Shell buttons stay upright while following the strip's active axis.
        let (pill_cross_start, pill_cross_end) = axis.cross_span(pill_rect);
        let shell_cross_start = pill_cross_start + (pill_cross_end - pill_cross_start - base) * 0.5;
        let pill_cross_center = (pill_cross_start + pill_cross_end) * 0.5;
        let box_sz_px = (base * dpi).ceil();
        let small = layout::small_dock_factor(pill_thickness);
        let shell_glyph_surf_px = self.shell_glyph_surf_px.max(1) as f32;
        let bubble_px = (icon_container_size_dips_with(self.size_profile()) * dpi).ceil();
        let glyph_scale = if self.icon_bubble.is_some() {
            BUBBLE_GLYPH_SCALE
        } else {
            1.0
        };
        let icons_at_rest = self.icons_at_rest();
        let show_dividers = layout::dock_separators_visible(self.settings.dock_shell_style);
        for kind in ShellButton::ALL {
            let i = kind.index();
            if !is_shell_button_visible(&self.settings, kind) {
                self.shell_bgs[i].hide();
                self.shell_icons[i].hide();
                continue;
            }
            // Single source of truth with hit testing and Start anchoring.
            let main_start = self.shell_center_in_cells(kind, &sm, content) - base * 0.5;
            let main_start = axis.phys_x_from_width(pill_span, main_start, base);
            let (box_x, box_y, _, _) = axis.rect(
                main_start,
                shell_cross_start,
                main_start + base,
                shell_cross_start + base,
            );
            let box_x_px = (box_x * dpi).round();
            let box_y_px = (box_y * dpi).round();
            let hovered = self.hovered_shell == Some(kind);
            let pressed = self.pressed_shell == Some(kind);
            let hover_t = ((self.shell_scales[i] - 1.0) / 0.07).clamp(0.0, 1.0);
            let press_scale = self.shell_press_scales[i];
            let (rem_scale, rem_opacity) = self.edit.shell_removal_pose(kind).unwrap_or((1.0, 1.0));
            let scale = self.shell_scales[i] * press_scale * rem_scale;
            let press_dip_px = (1.0 - press_scale) * 10.0 * dpi;
            let lift_px = if pressed {
                0.6 * dpi
            } else {
                -1.8 * hover_t * dpi
            };
            let cross_shift_px = if vertical {
                let cross_shift = if pressed {
                    -bounce_direction(edge) * 0.6
                } else {
                    bounce_direction(edge) * 1.8 * hover_t
                };
                (cross_shift - bounce_direction(edge) * (1.0 - press_scale) * 10.0) * dpi
            } else {
                lift_px
            };
            if rem_opacity < 1.0 {
                self.shell_bgs[i].hide();
            } else if let Some(bubble) = &self.icon_bubble {
                position_shell_bubble(
                    &self.shell_bgs[i],
                    bubble,
                    bubble_px,
                    (box_x_px, box_y_px, box_sz_px),
                    scale,
                    if vertical {
                        (cross_shift_px, 0.0)
                    } else {
                        (0.0, lift_px + press_dip_px)
                    },
                );
            } else if pressed {
                let bg_s = 0.94_f32;
                let bg_off = box_sz_px * (1.0 - bg_s) * 0.5;
                self.shell_bgs[i].set_content(Some(&self.shell_bg_press));
                self.shell_bgs[i].set_transform(
                    bg_s,
                    bg_s,
                    box_x_px + bg_off + if vertical { cross_shift_px } else { 0.0 },
                    box_y_px + bg_off,
                );
            } else if hovered || hover_t > 0.04 {
                let bg_s = if hovered && hover_t <= 0.04 {
                    1.0
                } else {
                    0.86 + 0.14 * hover_t
                };
                let bg_off = box_sz_px * (1.0 - bg_s) * 0.5;
                self.shell_bgs[i].set_content(Some(&self.shell_bg_hover));
                self.shell_bgs[i].set_transform(
                    bg_s,
                    bg_s,
                    box_x_px + bg_off + if vertical { cross_shift_px } else { 0.0 },
                    box_y_px + bg_off,
                );
            } else {
                self.shell_bgs[i].hide();
            }

            let drawn_px = shell_glyph_surf_px * scale;
            let shift_x_px = if vertical { cross_shift_px } else { 0.0 };
            let shift_y_px = if vertical {
                0.0
            } else {
                lift_px + press_dip_px
            };
            let gx_px = shell_glyph_origin_px(box_x_px, box_sz_px, drawn_px, shift_x_px, scale);
            let gy_px = shell_glyph_origin_px(box_y_px, box_sz_px, drawn_px, shift_y_px, scale);
            self.shell_icons[i].set_rect_and_opacity(scale, scale, gx_px, gy_px, rem_opacity);
        }

        let divider_cross = pill_cross_center;
        let lead_count = lead_shell_count(&self.settings);
        if !show_dividers || lead_count == 0 {
            self.divider.hide();
        } else {
            let div_main =
                sm.shell_start_x + section_width(base, self.shell_gap(), lead_count) + 8.0;
            if vertical {
                let surface_w = 1.5 * dpi;
                let surface_h = layout::divider_height_dips(pill_thickness) * dpi;
                let center = (divider_cross * dpi, div_main * dpi);
                self.divider.set_rotated_transform(
                    1.0,
                    1.0,
                    center.0 - surface_w * 0.5,
                    center.1 - surface_h * 0.5,
                    90.0,
                    center,
                );
            } else {
                let cross = pill_top + (pill_h - layout::divider_height_dips(pill_thickness)) * 0.5;
                let div_x = axis.phys_x_from_width(pill_span, div_main, 1.5);
                self.divider
                    .set_transform(1.0, 1.0, (div_x * dpi).round(), (cross * dpi).round());
            }
        }

        // Hardware-clip scrollable content along the dock's main axis.
        self.scroll_offset = sm.offset;
        self.scroll_target = self.scroll_target.clamp(0.0, sm.max_scroll);
        let clip_inset_px = (1.0 * dpi).max(1.0);
        // While a `<` / `>` chevron is shown, its edge band is excluded from the
        // content clip so scrolled widget text ("13°C", "C: %43") can never
        // render underneath the translucent chevron scrim.
        let (chevron_left_dips, chevron_right_dips) =
            scroll_chevron_insets(sm.can_scroll_left, sm.can_scroll_right);
        let clip_main_start = main_start + clip_inset_px / dpi + chevron_left_dips;
        let clip_main_end =
            (main_end - self.edit.reserve_dips() - clip_inset_px / dpi - chevron_right_dips)
                .max(clip_main_start);
        let clip_cross_start = cross_start + clip_inset_px / dpi;
        let clip_cross_end = (cross_end - clip_inset_px / dpi).max(clip_cross_start);
        let (phys_clip_start, phys_clip_end) =
            axis.phys_main_span(pill_span, clip_main_start, clip_main_end);
        let pill_clip = axis.rect(
            phys_clip_start,
            clip_cross_start,
            phys_clip_end,
            clip_cross_end,
        );
        let clip_left_px = (pill_clip.0 * dpi).round();
        let clip_top_px = (pill_clip.1 * dpi).round();
        let clip_right_px = (pill_clip.2 * dpi).round().max(clip_left_px);
        let clip_bottom_px = (pill_clip.3 * dpi).round().max(clip_top_px);
        let clip_radius_px = (self.pill_radius_dips * dpi - clip_inset_px).clamp(
            0.0,
            ((clip_bottom_px - clip_top_px).min(clip_right_px - clip_left_px)) * 0.5,
        );
        DcompEngine::update_rounded_clip_rect(
            &self.pill_scroll_clip,
            clip_left_px,
            clip_top_px,
            clip_right_px,
            clip_bottom_px,
            clip_radius_px,
            clip_radius_px,
        );
        let scroll_clip_rect = if vertical {
            axis.rect(clip_main_start, 0.0, clip_main_end, win_w)
        } else {
            axis.rect(phys_clip_start, 0.0, phys_clip_end, pill_top + pill_h)
        };
        DcompEngine::update_rounded_clip_rect(
            &self.scroll_clip,
            (scroll_clip_rect.0 * dpi).round(),
            (scroll_clip_rect.1 * dpi).round(),
            (scroll_clip_rect.2 * dpi).round(),
            (scroll_clip_rect.3 * dpi).round(),
            0.0,
            clip_radius_px,
        );
        // Horizontal clips square the inset side. Side docks already use the
        // pill's top and bottom capsule ends as their main-axis scroll bands.
        let inset_pair = (chevron_left_dips > 0.0, chevron_right_dips > 0.0);
        let phys_inset_pair = if rtl_horiz {
            (inset_pair.1, inset_pair.0)
        } else {
            inset_pair
        };
        if !vertical && (phys_inset_pair.0 || phys_inset_pair.1) {
            square_inset_clip_corners(&self.pill_scroll_clip, phys_inset_pair.0, phys_inset_pair.1);
            square_inset_clip_corners(&self.scroll_clip, phys_inset_pair.0, phys_inset_pair.1);
        }
        if inset_pair != self.last_scroll_clip_inset {
            self.last_scroll_clip_inset = inset_pair;
            self.dcomp.mark_dirty();
        }

        // 3. Unified main strip (apps, folder stacks, widgets) computed once per frame.
        let active_drag = self.drag.filter(|d| d.active);
        let transfer_marker =
            self.preview_widget_transfer(content, self.widget_start_x(&sm, frame.apps_w));
        for cell in content.iter() {
            match cell.item {
                layout::ContentItem::App(index) if index < slot_count => {
                    app_centers[index] = cell.center();
                }
                layout::ContentItem::Stack(index) => stack_rects[index] = cell.rect,
                layout::ContentItem::Widget(index) => widget_rects.push((index, cell.rect)),
                _ => {}
            }
        }
        let (indicator_min, indicator_max, indicator_height, indicator_radius) =
            indicator_dimensions(self.settings.active_indicator_style);
        let dot_surf_w_px = (indicator_max * dpi).ceil();
        let dot_surf_h_px = (indicator_height * dpi).ceil();
        // An app slot that lands after a drop stays hidden behind its ghost.
        let landing_app = match self.landing_item() {
            Some((layout::ContentItem::App(index), _)) => Some(index),
            _ => None,
        };
        // `(slot, main center, icon bottom, icon size)` the ghost lowers onto.
        let mut ghost_anchor = None;
        // A held press squishes the icon along the press axis (none with motion off).
        let held_press = press_scale_for(animations.press_depth);
        let motion_on = self.animations_effective();
        for (idx, &slot_center) in app_centers.iter().enumerate() {
            let dragging_this = active_drag.is_some_and(|d| d.idx == idx);
            let press_factor = self.slots[idx].press_scale;
            let (squish_x, squish_y) =
                axis_scale(press_squish(press_factor, held_press, motion_on), vertical);
            let press_dip_dips = (1.0 - press_factor) * 14.0;
            // Icon artwork is smaller than the cell (reference icon 28/34/38 vs cell 38/44/50).
            let dim = icon_size * self.slots[idx].scale * press_factor;
            let events = self.slot_event_pose(idx, &animations, now);
            let lift = self.slot_lift(self.slots[idx].scale, pill_top, pill_h);
            let slide_x = self.slots[idx].slide_x;
            // No hover icon variant is ever loaded (`insert_loaded_icon_surface`
            // has no `#hover` producer), so the frame path must not format and
            // probe a hover key on every magnification frame.
            let source_key = slot_icon_key(&self.slots[idx]).unwrap_or(Cow::Borrowed(""));
            let source_ref = source_key.as_ref();
            let close = close_progress(
                self.slots[idx].close_started,
                self.slots[idx].close_duration,
                now,
            );
            let exiting = self.slots[idx].is_exiting();
            let opening = self.slots[idx].open_started.is_some() && !exiting;
            let arrival = if opening {
                let progress = open_progress(
                    self.slots[idx].open_started,
                    self.slots[idx].open_duration,
                    now,
                );
                appear_pose(&animations.appear, progress)
            } else {
                IconPose::REST
            };
            // An unpinned icon leaves the dock; a pinned one only dips.
            let departure = if exiting {
                vanish_pose(&animations.vanish, close)
            } else if self.slots[idx].close_started.is_some() {
                pinned_close_pose(&animations.vanish, close)
            } else {
                IconPose::REST
            };
            let mut pose = events.combine(arrival).combine(departure);
            if let Some((rem_scale, rem_opacity)) = self.edit.app_removal_pose(&self.slots[idx].key)
            {
                pose.scale_x *= rem_scale;
                pose.scale_y *= rem_scale;
                pose.opacity *= rem_opacity;
            }
            let desired_opacity = pose.opacity;
            if desired_opacity < 1.0 || self.slot_visuals[idx].fading {
                self.slot_visuals[idx].icon.set_opacity(desired_opacity);
                self.slot_visuals[idx].fading = desired_opacity < 1.0;
            }

            let loaded_icon = self.icon_surfaces.get(source_ref);
            let has_real_icon = loaded_icon.is_some();
            let surface_gen = loaded_icon.map_or(0, |entry| entry.generation);
            let primary_icon_px =
                loaded_icon.map_or(icon_cache::ICON_PX as f32, |entry| entry.surface_px as f32);
            if self.slot_visuals[idx].bound_source != source_ref
                || self.slot_visuals[idx].bound_has_icon != has_real_icon
                || self.slot_visuals[idx].bound_surface_gen != surface_gen
            {
                let source = source_ref.to_owned();
                let label = self.slots[idx].label.clone();
                let (mut surf, backdrop) = match self.icon_surfaces.get(&source) {
                    Some(entry) => (Some(entry.surface.clone()), entry.backdrop.clone()),
                    None => (None, None),
                };
                if surf.is_none() {
                    surf = self.fallback_surface_for(&label);
                }
                Self::bind_icon_group(
                    &self.slot_visuals[idx].icon_glyph,
                    &self.slot_visuals[idx].icon_backdrop,
                    surf.as_ref(),
                    backdrop.as_ref(),
                );
                self.slot_visuals[idx].bound_source = source;
                self.slot_visuals[idx].bound_has_icon = has_real_icon;
                self.slot_visuals[idx].bound_surface_gen = surface_gen;
            }

            let layout_frac = self.slots[idx].layout_fraction(now);
            if dragging_this || landing_app == Some(idx) {
                ghost_anchor = Some((
                    idx,
                    slot_center + slide_x,
                    icon_base_bottom - lift * layout_frac,
                    dim,
                ));
                if let Some(sec) = &self.slot_visuals[idx].secondary_icon {
                    sec.hide();
                }
                for cell_vis in &self.slot_visuals[idx].mosaic_cells {
                    if let Some(node) = &cell_vis.icon {
                        node.hide();
                    }
                }
                self.slot_visuals[idx].icon.hide();
                for node in [
                    &self.slot_visuals[idx].bg,
                    &self.slot_visuals[idx].active_tile,
                    &self.slot_visuals[idx].attention_tile,
                ]
                .into_iter()
                .flatten()
                {
                    node.hide();
                }
                self.slot_visuals[idx].dot.hide();
                if let Some(badge) = &self.slot_visuals[idx].badge {
                    badge.hide();
                }
                if let Some(badge) = &self.slot_visuals[idx].group_overflow_badge {
                    badge.hide();
                }
            } else {
                let (width, height, sink) = (
                    dim * pose.scale_x * squish_x,
                    dim * pose.scale_y * squish_y,
                    dim * pose.sink,
                );
                // Effects scale with the dock; positive lift moves away from the
                // screen edge on every dock edge, shift runs along the dock.
                let lift_away = bounce_direction(edge) * pose.lift * small;
                let shift = pose.shift * small;
                let (bounce_dx, bounce_dy) = if vertical {
                    (lift_away, shift)
                } else {
                    (shift, lift_away)
                };
                // Adaptive group mosaic: the slot rect is unchanged, only the
                // artwork inside it subdivides (see `group_mosaic_cells`).
                let mosaic_count = if self.slots[idx].group_index.is_some() {
                    self.slots[idx].group_members.len().min(4)
                } else {
                    0
                };
                let in_mosaic = mosaic_count >= 2;
                let icon_main_center =
                    slot_center + slide_x + if vertical { bounce_dy } else { bounce_dx };
                let icon_cross_center = if vertical {
                    pill_cross_center + bounce_dx + bounce_direction(edge) * lift * layout_frac
                        - bounce_direction(edge) * (press_dip_dips + sink)
                } else {
                    icon_base_bottom - lift * layout_frac + bounce_dy + press_dip_dips + sink
                        - height * 0.5
                };
                let (pri_w, pri_h) = (width, height);
                let (base_cx, base_cy) = if vertical {
                    axis.point(icon_main_center, icon_cross_center)
                } else {
                    (
                        axis.phys_main_x(pill_span, slot_center + slide_x)
                            + if rtl_horiz { -bounce_dx } else { bounce_dx },
                        icon_cross_center,
                    )
                };
                let pri_cx = base_cx;
                let pri_cy = base_cy;
                let (ix, iy) = (pri_cx - pri_w * 0.5, pri_cy - pri_h * 0.5);

                let extra_count = if in_mosaic {
                    self.slots[idx].group_members.len().saturating_sub(4)
                } else {
                    0
                };
                if extra_count == 0 {
                    if let Some(badge) = &self.slot_visuals[idx].group_overflow_badge {
                        badge.hide();
                    }
                    self.slot_visuals[idx].group_overflow_badge_count = 0;
                } else {
                    if self.slot_visuals[idx].group_overflow_badge_count != extra_count
                        && let Ok(surface) = self.dcomp.create_group_overflow_badge_surface(
                            extra_count,
                            self.is_dark,
                            dpi,
                        )
                    {
                        if let Some(badge) = &self.slot_visuals[idx].group_overflow_badge {
                            badge.set_content(Some(&surface));
                        }
                        self.slot_visuals[idx].group_overflow_badge_count = extra_count;
                    }
                    let (badge_width, badge_height, _) =
                        crate::dock::dcomp::group_overflow_badge_layout(extra_count);
                    let badge_width = badge_width * small;
                    let badge_height = badge_height * small;
                    let center = if vertical {
                        axis.point(
                            icon_main_center - height * 0.28,
                            icon_cross_center + bounce_direction(edge) * width * 0.28,
                        )
                    } else if rtl_horiz {
                        (ix + width * 0.22, iy + height * 0.22)
                    } else {
                        (ix + width * 0.78, iy + height * 0.22)
                    };
                    if let Some(badge) = &self.slot_visuals[idx].group_overflow_badge {
                        badge.set_opacity(desired_opacity);
                        badge.set_transform(
                            small,
                            small,
                            (center.0 * dpi - badge_width * dpi * 0.5).round(),
                            (center.1 * dpi - badge_height * dpi * 0.5).round(),
                        );
                    }
                }

                let mosaic_cells = group_mosaic_cells(mosaic_count);
                let cell_rect = |cell: MosaicCell| {
                    let cw = pri_w * cell.size;
                    let ch = pri_h * cell.size;
                    (
                        ix + pri_w * cell.center_x - cw * 0.5,
                        iy + pri_h * cell.center_y - ch * 0.5,
                        cw,
                        ch,
                    )
                };
                let place_cell =
                    |node: &VisualNode, rect: (f32, f32, f32, f32), cell_icon_px: f32| {
                        let (cx0, cy0, cw, ch) = rect;
                        let w = cw * glyph_scale;
                        let h = ch * glyph_scale;
                        let x = cx0 + cw * (1.0 - glyph_scale) * 0.5;
                        let y = cy0 + ch * (1.0 - glyph_scale) * 0.5;
                        let ((x_px, y_px, w_px, h_px), _) = settle_icon_rect_px(
                            node,
                            (x * dpi, y * dpi, w * dpi, h * dpi),
                            icons_at_rest,
                            pose.angle_degrees,
                        );
                        node.set_opacity(desired_opacity);
                        node.set_rotated_transform(
                            w_px / cell_icon_px,
                            h_px / cell_icon_px,
                            x_px,
                            y_px,
                            pose.angle_degrees,
                            ((x + w * 0.5) * dpi, (y + h * 0.5) * dpi),
                        );
                    };

                if in_mosaic {
                    // Member 2 uses the secondary visual, members 3 and 4 use dedicated cells.
                    let mut member_icon_px = [icon_cache::ICON_PX as f32; 4];
                    for member_idx in 1..mosaic_count {
                        let member = &self.slots[idx].group_members[member_idx];
                        let key = group_member_icon_key(member).unwrap_or_default();
                        let loaded = self.icon_surfaces.get(key.as_ref());
                        let has_icon = loaded.is_some();
                        let generation = loaded.map_or(0, |entry| entry.generation);
                        member_icon_px[member_idx] = loaded
                            .map_or(icon_cache::ICON_PX as f32, |entry| entry.surface_px as f32);
                        let sv = &self.slot_visuals[idx];
                        let bound = if member_idx == 1 {
                            (
                                sv.bound_secondary_source.as_str(),
                                sv.bound_secondary_has_icon,
                                sv.bound_secondary_surface_gen,
                            )
                        } else if let Some(cell) = sv.mosaic_cells.get(member_idx - 2) {
                            (
                                cell.bound_source.as_str(),
                                cell.bound_has_icon,
                                cell.bound_surface_gen,
                            )
                        } else {
                            continue;
                        };
                        if !mosaic_binding_changed(bound, (&key, has_icon, generation)) {
                            continue;
                        }
                        let key = key.into_owned();
                        let (surface, backdrop) = if let Some(entry) = loaded {
                            (Some(entry.surface.clone()), entry.backdrop.clone())
                        } else {
                            let label = member.label.clone();
                            (self.fallback_surface_for(&label), None)
                        };
                        let sv = &mut self.slot_visuals[idx];
                        let (glyph, halo) = if member_idx == 1 {
                            sv.bound_secondary_source = key;
                            sv.bound_secondary_has_icon = has_icon;
                            sv.bound_secondary_surface_gen = generation;
                            (&sv.secondary_glyph, &sv.secondary_backdrop)
                        } else {
                            let cell = &mut sv.mosaic_cells[member_idx - 2];
                            cell.bound_source = key;
                            cell.bound_has_icon = has_icon;
                            cell.bound_surface_gen = generation;
                            (&cell.glyph, &cell.backdrop)
                        };
                        if let (Some(glyph), Some(halo)) = (glyph, halo) {
                            Self::bind_icon_group(glyph, halo, surface.as_ref(), backdrop.as_ref());
                        }
                    }
                    if let (Some(cell), Some(sec_node)) = (
                        mosaic_cells.get(1),
                        self.slot_visuals[idx].secondary_icon.as_ref(),
                    ) {
                        let rect = cell_rect(*cell);
                        place_cell(sec_node, rect, member_icon_px[1]);
                    }
                    for (cell_i, cell_vis) in self.slot_visuals[idx].mosaic_cells.iter().enumerate()
                    {
                        match mosaic_cells.get(cell_i + 2).zip(cell_vis.icon.as_ref()) {
                            Some((cell, node)) => {
                                let rect = cell_rect(*cell);
                                place_cell(node, rect, member_icon_px[cell_i + 2]);
                            }
                            None => {
                                if let Some(node) = &cell_vis.icon {
                                    node.hide();
                                }
                            }
                        }
                    }
                } else {
                    if let Some(sec_node) = &self.slot_visuals[idx].secondary_icon {
                        sec_node.hide();
                    }
                    for cell_vis in &self.slot_visuals[idx].mosaic_cells {
                        if let Some(node) = &cell_vis.icon {
                            node.hide();
                        }
                    }
                }

                // In a mosaic the primary icon shrinks into the first cell;
                // otherwise it keeps the full slot rect as before.
                let (icon_x0, icon_y0, icon_w0, icon_h0) = if in_mosaic {
                    cell_rect(mosaic_cells[0])
                } else {
                    (ix, iy, pri_w, pri_h)
                };
                let (icon_rect, icon_still) = settle_icon_rect_px(
                    &self.slot_visuals[idx].icon,
                    (
                        (icon_x0 + icon_w0 * (1.0 - glyph_scale) * 0.5) * dpi,
                        (icon_y0 + icon_h0 * (1.0 - glyph_scale) * 0.5) * dpi,
                        icon_w0 * glyph_scale * dpi,
                        icon_h0 * glyph_scale * dpi,
                    ),
                    icons_at_rest,
                    pose.angle_degrees,
                );
                let (icon_x_px, icon_y_px, icon_width_px, icon_height_px) = icon_rect;
                let icon_center_px = (
                    (icon_x0 + icon_w0 * 0.5) * dpi,
                    (icon_y0 + icon_h0 * 0.5) * dpi,
                );
                self.slot_visuals[idx].icon.set_rotated_transform(
                    icon_width_px / primary_icon_px,
                    icon_height_px / primary_icon_px,
                    icon_x_px,
                    icon_y_px,
                    pose.angle_degrees,
                    icon_center_px,
                );

                // Distortion-free active indicator morph (symmetric rounded clip on 16 DIP pill).
                let presence = self.slots[idx].indicator_presence;
                let active_t = self.slots[idx].indicator_active;
                // The active pill handed over from a sibling slot slides in.
                let indicator_shift = self.indicator_slide.offset_for(&self.slots[idx].key);
                let attention = self.slots[idx].attention_lit();
                if self.slot_visuals[idx].bg.is_some()
                    || self.slot_visuals[idx].active_tile.is_some()
                    || self.slot_visuals[idx].attention_tile.is_some()
                {
                    let bubble_scale = (pri_w / icon_size).max(0.01);
                    let drawn = bubble_px * bubble_scale;
                    let (mut x, mut y) = (
                        (ix + pri_w * 0.5) * dpi - drawn * 0.5,
                        (iy + pri_h * 0.5) * dpi - drawn * 0.5,
                    );
                    if icon_still {
                        (x, y) = (x.round(), y.round());
                    }
                    if let Some(bg) = &self.slot_visuals[idx].bg {
                        bg.set_rect_and_opacity(bubble_scale, bubble_scale, x, y, desired_opacity);
                    }
                    if let Some(tile) = &self.slot_visuals[idx].active_tile {
                        if active_t > 0.01 {
                            tile.set_rect_and_opacity(
                                bubble_scale,
                                bubble_scale,
                                x,
                                y,
                                active_t * desired_opacity,
                            );
                        } else {
                            tile.hide();
                        }
                    }
                    if let Some(tile) = &self.slot_visuals[idx].attention_tile {
                        if attention {
                            tile.set_rect_and_opacity(
                                bubble_scale,
                                bubble_scale,
                                x,
                                y,
                                desired_opacity,
                            );
                        } else {
                            tile.hide();
                        }
                    }
                }
                if presence <= 0.01 {
                    self.slot_visuals[idx].dot.hide();
                } else {
                    let desired_dot = if attention { 2 } else { 1 };
                    if self.slot_visuals[idx].bound_dot_state != desired_dot {
                        match desired_dot {
                            2 => self.slot_visuals[idx]
                                .dot
                                .set_content(Some(&self.dot_attention)),
                            _ => self.slot_visuals[idx]
                                .dot
                                .set_content(Some(&self.dot_active)),
                        }
                        self.slot_visuals[idx].bound_dot_state = desired_dot;
                    }
                    let vis_w_px =
                        (indicator_min + (indicator_max - indicator_min) * active_t) * dpi;
                    let clip_l = (dot_surf_w_px - vis_w_px) * 0.5;
                    let clip_r = clip_l + vis_w_px;
                    if let Some(ref clip) = self.slot_visuals[idx].dot_clip {
                        DcompEngine::update_rounded_clip_rect(
                            clip,
                            clip_l,
                            0.0,
                            clip_r,
                            dot_surf_h_px,
                            indicator_radius * dpi,
                            indicator_radius * dpi,
                        );
                    }
                    let dot_scale = (0.5 + 0.5 * presence) * small;
                    let dot_opacity = if attention {
                        if let Some(started) = self.slots[idx].attention_started {
                            let phase = (now.saturating_duration_since(started).as_secs_f32()
                                * std::f32::consts::TAU
                                / 1.5)
                                .cos();
                            (0.85 + 0.15 * phase) * presence
                        } else {
                            presence
                        }
                    } else {
                        (0.55 + 0.45 * active_t) * presence
                    };
                    if vertical {
                        let dot_center = axis.point(
                            icon_main_center + indicator_shift,
                            pill_cross_center - bounce_direction(edge) * (base * 0.5 - 7.5 * small),
                        );
                        let center_px = (dot_center.0 * dpi, dot_center.1 * dpi);
                        self.slot_visuals[idx].dot.set_opacity(dot_opacity);
                        self.slot_visuals[idx].dot.set_rotated_transform(
                            dot_scale,
                            dot_scale,
                            center_px.0 - dot_surf_w_px * 0.5 * dot_scale,
                            center_px.1 - dot_surf_h_px * 0.5 * dot_scale,
                            90.0,
                            center_px,
                        );
                    } else {
                        let dot_x =
                            axis.phys_main_x(pill_span, slot_center + slide_x + indicator_shift);
                        let dx_px = dot_x * dpi - dot_surf_w_px * 0.5 * dot_scale;
                        let dy_px = (dot_top + indicator_height * 0.5 * small) * dpi
                            - dot_surf_h_px * 0.5 * dot_scale;
                        self.slot_visuals[idx].dot.set_rect_and_opacity(
                            dot_scale,
                            dot_scale,
                            dx_px,
                            dy_px,
                            dot_opacity,
                        );
                    }
                }

                let badges_enabled = layout::notification_badges_enabled(&self.settings);
                // The app's own overlay (Windows taskbar badge) wins over derived counts.
                let overlay = badges_enabled
                    .then(|| {
                        let slot = &self.slots[idx];
                        crate::platform::taskbar_overlay::overlay_for_windows(
                            slot.windows
                                .iter()
                                .map(|w| w.hwnd)
                                .chain(slot.rep_hwnd.map(|hwnd| hwnd as usize)),
                        )
                    })
                    .flatten();
                if let Some(overlay) = overlay {
                    let visuals = &mut self.slot_visuals[idx];
                    if let Some(badge) = &visuals.badge {
                        let size_px = (OVERLAY_BADGE_DIPS * dpi).round().max(1.0) as u32;
                        let bound = Some((overlay.id, size_px));
                        if visuals.badge_overlay != bound
                            && let Ok(surface) = self.dcomp.create_scaled_icon_surface(
                                &overlay.icon,
                                size_px,
                                size_px,
                            )
                        {
                            badge.set_content(Some(&surface));
                            visuals.badge_overlay = bound;
                        }
                        // An interrupted count transition must not leave the overlay faded.
                        badge.set_opacity(1.0);
                        if visuals.badge_overlay == bound {
                            // Same corner as the numbered pill, which is also 18 DIPs tall.
                            let badge_px = OVERLAY_BADGE_DIPS * small;
                            if let Some((x, y, w, h)) = chrome_profile_overlay_rect(
                                &self.slots[idx],
                                (icon_x_px, icon_y_px, icon_width_px, icon_height_px),
                                crate::platform::win32_helpers::is_windows_11(),
                            ) {
                                badge.set_rotated_transform(
                                    w / size_px as f32,
                                    h / size_px as f32,
                                    x,
                                    y,
                                    pose.angle_degrees,
                                    icon_center_px,
                                );
                            } else if vertical {
                                let center = axis.point(
                                    icon_main_center + width * 0.5 - badge_px * 0.5,
                                    icon_cross_center
                                        + bounce_direction(edge) * (height * 0.5 - badge_px * 0.5),
                                );
                                badge.set_transform(
                                    small,
                                    small,
                                    (center.0 * dpi - badge_px * dpi * 0.5).round(),
                                    (center.1 * dpi - badge_px * dpi * 0.5).round(),
                                );
                            } else {
                                let bx = if rtl_horiz {
                                    ix + badge_px * 0.6 - badge_px
                                } else {
                                    pri_cx + width * 0.5 - badge_px * 0.6
                                };
                                let by = iy - 4.0 * small;
                                badge.set_transform(
                                    small,
                                    small,
                                    (bx * dpi).round(),
                                    (by * dpi).round(),
                                );
                            }
                        } else {
                            badge.hide();
                        }
                    }
                    // Forces the count/dot content to be rebound once the overlay clears.
                    visuals.badge_count = 0;
                    continue;
                }
                if self.slot_visuals[idx].badge_overlay.take().is_some() {
                    self.slot_visuals[idx].badge_count = 0;
                }
                let badge_count = if badges_enabled {
                    self.slots[idx].badge
                } else {
                    0
                };
                let (badge_count, badge_pose) = if badge_motion_on {
                    self.badge_motion
                        .observe(&self.slots[idx].key, badge_count, now, || {
                            crate::platform::win32_helpers::client_area_animations_enabled()
                        })
                } else {
                    (badge_count, BadgePose::REST)
                };
                let badge_surface = if badge_count > 0
                    && badge_count != UNREAD_DOT_BADGE
                    && self.slot_visuals[idx].badge_count != badge_count
                {
                    self.dcomp
                        .create_notification_badge_surface(badge_count, self.is_dark, dpi)
                        .ok()
                } else {
                    None
                };
                if let Some(badge) = &self.slot_visuals[idx].badge {
                    if badge_count == 0 {
                        badge.hide();
                    } else if badge_count == UNREAD_DOT_BADGE {
                        if self.slot_visuals[idx].badge_count != badge_count {
                            badge.set_content(Some(&self.badge_dot_surf));
                        }
                        if vertical {
                            let badge_px = 14.0 * small;
                            let center = axis.point(
                                icon_main_center + width * 0.5 - badge_px * 0.5,
                                icon_cross_center
                                    + bounce_direction(edge) * (height * 0.5 - badge_px * 0.5),
                            );
                            let corner = (
                                center.0 * dpi - badge_px * dpi * 0.5,
                                center.1 * dpi - badge_px * dpi * 0.5,
                            );
                            place_badge(badge, corner, badge_px * dpi, small, badge_pose);
                        } else {
                            let bx = if rtl_horiz {
                                ix - 7.0 * small
                            } else {
                                pri_cx + width * 0.5 - 7.0 * small
                            };
                            let by = iy - 2.0 * small;
                            let corner = (bx * dpi, by * dpi);
                            place_badge(badge, corner, 14.0 * small * dpi, small, badge_pose);
                        }
                    } else {
                        if let Some(ref surface) = badge_surface {
                            badge.set_content(Some(surface));
                        }
                        let badge_px = if badge_count > 99 { 22.0 } else { 18.0 } * small;
                        if vertical {
                            let center = axis.point(
                                icon_main_center + width * 0.5 - badge_px * 0.5,
                                icon_cross_center
                                    + bounce_direction(edge) * (height * 0.5 - badge_px * 0.5),
                            );
                            let corner = (
                                center.0 * dpi - badge_px * dpi * 0.5,
                                center.1 * dpi - badge_px * dpi * 0.5,
                            );
                            place_badge(badge, corner, badge_px * dpi, small, badge_pose);
                        } else {
                            let bx = if rtl_horiz {
                                ix + badge_px * 0.6 - badge_px
                            } else {
                                pri_cx + width * 0.5 - badge_px * 0.6
                            };
                            let by = iy - 4.0 * small;
                            let corner = (bx * dpi, by * dpi);
                            place_badge(badge, corner, badge_px * dpi, small, badge_pose);
                        }
                    }
                }
                self.slot_visuals[idx].badge_count = badge_count;
            }
        }
        if badge_motion_on {
            self.badge_motion
                .prune(self.slots.iter().map(|slot| slot.key.as_str()));
        }

        self.update_stack_visuals(stack_rects, pill_rect, pill_h, icon_size);
        // The folder stack whose ghost is up: dragged, or landing onto its
        // sliding cell after a drop.
        let stack_ghost = if let Some(sdrag) = self.stack_drag.filter(|d| d.active) {
            Some((
                sdrag.from_index,
                self.drag_pose(
                    layout::ContentItem::Stack(sdrag.from_index),
                    sdrag.current_x,
                    sdrag.grab_offset_x,
                ),
            ))
        } else if let Some((layout::ContentItem::Stack(index), pose)) = self.landing_item()
            && let Some(&rect) = stack_rects.get(index)
        {
            let (start, end) = axis.main_span(rect);
            let slide = self.content_item_slide_x(layout::ContentItem::Stack(index));
            Some((
                index,
                DragPose {
                    center: (start + end) * 0.5 + slide,
                    ..pose
                },
            ))
        } else {
            None
        };
        if let Some((index, _)) = stack_ghost
            && let Some(visual) = self.stack_visuals.get(index)
        {
            visual.bg.hide();
            visual.icon.hide();
        }

        let widget_h = base;
        let active_widget_drag = self.widget_drag.filter(|d| d.active);
        let glass_chips = dcomp::ChipChrome::for_dock(&self.settings) == dcomp::ChipChrome::Glass;
        let animate_widget_hover = self.animations_effective();
        let os_animations = crate::platform::win32::client_area_animations_enabled();
        let dock_visible = !self.is_suspended() && self.hide_motion.value < 0.98;
        let media_palette = if !vertical && self.widget_visuals.iter().any(|wv| wv.id == "media") {
            self.widget_runtime.media_ambient_palette()
        } else {
            None
        };
        let media_ambient_mode = (!vertical).then(|| {
            crate::widgets::media_ambient::resolve_ambient_mode(
                &self.settings,
                crate::widgets::media_ambient::AmbientModeInput {
                    has_palette: media_palette.is_some(),
                    playing: self.widget_runtime.is_media_playing(),
                    os_animations,
                    visible: dock_visible,
                },
            )
        });
        let media_chip_radius_px = dcomp::preview_chip_radius(widget_h) * dpi;
        // The lifted widget: dragged (its pose follows the pointer) or landing
        // (its pose is centered on its sliding cell).
        let lifted_pose = if let Some(wdrag) = active_widget_drag {
            Some((
                wdrag.from_index,
                self.drag_pose(
                    layout::ContentItem::Widget(wdrag.from_index),
                    wdrag.current_x,
                    wdrag.grab_offset_x,
                ),
                true,
            ))
        } else if let Some((layout::ContentItem::Widget(index), pose)) = self.landing_item() {
            Some((index, pose, false))
        } else {
            None
        };
        let mut lifted_widget = None;
        for (orig_idx, rect) in widget_rects.drain(..) {
            let wv = &mut self.widget_visuals[orig_idx];
            let (main_start, main_end) = axis.main_span(rect);
            let (cross_start, cross_end) = axis.cross_span(rect);
            let rect = axis.phys_rect(
                pill_span,
                axis.rect(
                    main_start + wv.slide_x,
                    cross_start,
                    main_end + wv.slide_x,
                    cross_end,
                ),
            );
            let (wx, widget_top, right, bottom) = rect;
            let widget_width = right - wx;
            let widget_height = bottom - widget_top;
            // Sub-pixel while the slide spring moves, pixel-snapped at rest.
            let (slide_vel_x, slide_vel_y) = if vertical {
                (0.0, wv.slide_vel_x)
            } else {
                (wv.slide_vel_x, 0.0)
            };
            let wx_px = snap_if_rest(wx * dpi, slide_vel_x);
            let widget_top_px = snap_if_rest(widget_top * dpi, slide_vel_y);
            if let Some((scale, opacity)) = self.edit.removal_pose(wv.id.as_str()) {
                wv.glass_hover = None;
                wv.bg.hide();
                if let Some(ambient) = wv.media_ambient.as_deref_mut() {
                    ambient.hide_and_pause();
                }
                if let Some(live) = wv.live_ambient.as_ref() {
                    live.anchor.set_opacity(opacity);
                }
                wv.pulsing = false;
                let x = wx + widget_width * (1.0 - scale) * 0.5;
                let y = widget_top + widget_height * (1.0 - scale) * 0.5;
                wv.node.set_rect_and_opacity(
                    scale,
                    scale,
                    (x * dpi).round(),
                    (y * dpi).round(),
                    opacity,
                );
            } else if let Some((_, pose, follows_pointer)) =
                lifted_pose.filter(|(index, _, _)| *index == orig_idx)
            {
                wv.glass_hover = None;
                wv.bg.hide();
                let pose = if follows_pointer {
                    pose
                } else {
                    DragPose {
                        center: (main_start + main_end) * 0.5 + wv.slide_x,
                        center_vel: wv.slide_vel_x,
                        ..pose
                    }
                };
                let drag_rect = edit_mode::dragged_widget_rect(
                    axis,
                    effective_edge(&self.settings),
                    rect,
                    axis.phys_main_x(pill_span, pose.center),
                    pose.lift,
                    &sm,
                );
                lifted_widget = Some((drag_rect, pose.lift));
                let (drag_x, drag_y, drag_right, drag_bottom) = drag_rect;
                // Sub-pixel while the follow and lift springs move.
                let (vel_x, vel_y) = if vertical {
                    (pose.lift_vel, pose.center_vel)
                } else {
                    (pose.center_vel, pose.lift_vel)
                };
                let drag_x_px = snap_if_rest(drag_x * dpi, vel_x);
                let drag_y_px = snap_if_rest(drag_y * dpi, vel_y);
                if let Some(ambient) = wv.media_ambient.as_deref_mut()
                    && let Some(mode) = media_ambient_mode
                {
                    ambient.sync_and_position(
                        &self.dcomp,
                        media_palette,
                        mode,
                        drag_x_px,
                        drag_y_px,
                        ((drag_right - drag_x) * dpi).round(),
                        ((drag_bottom - drag_y) * dpi).round(),
                        media_chip_radius_px,
                    );
                }
                wv.set_chip_opacity(1.0);
                wv.node.set_transform(1.0, 1.0, drag_x_px, drag_y_px);
            } else {
                if glass_chips {
                    let hovered = self.hovered_widget.as_deref() == Some(wv.id.as_str());
                    wv.position_glass_hover(
                        &self.dcomp,
                        GlassRect {
                            x_px: wx_px,
                            y_px: widget_top_px,
                            w_px: (widget_width * dpi).round(),
                            h_px: (widget_height * dpi).round(),
                            radius_px: dcomp::GLASS_CHIP_RADIUS_DIPS.min(widget_h * 0.5) * dpi,
                        },
                        hovered,
                        animate_widget_hover,
                        now,
                    );
                } else {
                    if wv.glass_hover.take().is_some() {
                        wv.bg.set_content(None);
                    }
                    wv.bg.hide();
                }
                if let Some(ambient) = wv.media_ambient.as_deref_mut()
                    && let Some(mode) = media_ambient_mode
                {
                    ambient.sync_and_position(
                        &self.dcomp,
                        media_palette,
                        mode,
                        wx_px,
                        widget_top_px,
                        (widget_width * dpi).round(),
                        (widget_height * dpi).round(),
                        media_chip_radius_px,
                    );
                }
                let pulse = self
                    .ai_reset_alerts
                    .contains(&widgets::canonical_widget_id(wv.id.as_str()));
                if wv.pulsing != pulse {
                    wv.pulsing = pulse;
                    if pulse {
                        self.dcomp.pulse_node_opacity(&wv.node, 0.25, 1.2);
                    } else {
                        wv.node.set_opacity(1.0);
                    }
                }
                wv.set_chip_opacity(1.0);
                wv.node.set_transform(1.0, 1.0, wx_px, widget_top_px);
            }
        }

        // 4a. Trailing shell group pinned to the right edge (`[Divider] [PinnedTray...] [Tray] [Bin]`).
        // The background-apps group (`[PinnedTray...] [Tray]`) is a movable
        // content cell: it leaves the trailing group when dragged among widgets.
        let trail_w = self.live_trail_section_width();
        if trail_w > 0.0 {
            if self.settings.show_recycle_bin {
                let bin_rect = axis.rect(
                    sm.right_anchor_x - base,
                    pill_cross_start + layout::cell_inset_dips(pill_cross_end - pill_cross_start),
                    sm.right_anchor_x,
                    pill_cross_end - layout::cell_inset_dips(pill_cross_end - pill_cross_start),
                );
                self.update_recycle_bin_visual(bin_rect, pill_rect, pill_thickness, now);
            } else {
                self.bin_bg.hide();
                self.bin_node.hide();
            }

            if let Some(tray_rect) = self.tray_button_rect_in(content, pill_rect) {
                let (tray_main_start, tray_main_end) = axis.main_span(tray_rect);
                let tray_main_center =
                    axis.phys_main_x(pill_span, (tray_main_start + tray_main_end) * 0.5);
                let tray_cross_center = if vertical {
                    pill_cross_center
                } else {
                    (tray_rect.1 + tray_rect.3) * 0.5
                };
                let (box_x, box_y) = axis.point(
                    tray_main_center - base * 0.5,
                    tray_cross_center - base * 0.5,
                );
                let (tray_main_vel, tray_cross_vel) =
                    if let Some(tdrag) = self.tray_drag.filter(|d| d.active) {
                        let pose = self.drag_pose(
                            layout::ContentItem::Tray,
                            tdrag.current_x,
                            tdrag.grab_offset_x,
                        );
                        (pose.center_vel, pose.lift_vel)
                    } else if let Some(pose) = self.landing_pose(layout::ContentItem::Tray) {
                        (self.edit.tray_velocity, pose.lift_vel)
                    } else {
                        (self.edit.tray_velocity, 0.0)
                    };
                let (tray_vel_x, tray_vel_y) = if vertical {
                    (tray_cross_vel, tray_main_vel)
                } else {
                    (tray_main_vel, tray_cross_vel)
                };
                let box_x_px = snap_if_rest(box_x * dpi, tray_vel_x);
                let box_y_px = snap_if_rest(box_y * dpi, tray_vel_y);
                let (tray_rem_scale, tray_rem_opacity) =
                    self.edit.tray_removal_pose().unwrap_or((1.0, 1.0));
                let scale = self.tray_hover_scale * self.tray_press_scale * tray_rem_scale;
                let tray_press_dip = (1.0 - self.tray_press_scale) * 10.0 * dpi;
                let tray_cross_shift_px = if vertical {
                    -bounce_direction(edge) * tray_press_dip
                } else {
                    tray_press_dip
                };
                if tray_rem_opacity < 1.0 {
                    self.tray_bg.hide();
                } else if let Some(bubble) = &self.icon_bubble {
                    position_shell_bubble(
                        &self.tray_bg,
                        bubble,
                        bubble_px,
                        (box_x_px, box_y_px, box_sz_px),
                        scale,
                        if vertical {
                            (tray_cross_shift_px, 0.0)
                        } else {
                            (0.0, tray_cross_shift_px)
                        },
                    );
                } else if self.pressed_tray {
                    self.tray_bg.set_content(Some(&self.shell_bg_press));
                    self.tray_bg.set_transform(
                        1.0,
                        1.0,
                        box_x_px + if vertical { tray_cross_shift_px } else { 0.0 },
                        box_y_px + if vertical { 0.0 } else { tray_cross_shift_px },
                    );
                } else if self.hovered_tray {
                    self.tray_bg.set_content(Some(&self.shell_bg_hover));
                    self.tray_bg.set_transform(
                        1.0,
                        1.0,
                        box_x_px + if vertical { tray_cross_shift_px } else { 0.0 },
                        box_y_px + if vertical { 0.0 } else { tray_cross_shift_px },
                    );
                } else {
                    self.tray_bg.hide();
                }
                let drawn_px = shell_glyph_surf_px * scale;
                let shift_x_px = if vertical { tray_cross_shift_px } else { 0.0 };
                let shift_y_px = if vertical { 0.0 } else { tray_cross_shift_px };
                let tx_px = shell_glyph_origin_px(box_x_px, box_sz_px, drawn_px, shift_x_px, scale);
                let ty_px = shell_glyph_origin_px(box_y_px, box_sz_px, drawn_px, shift_y_px, scale);
                self.tray_node
                    .set_rect_and_opacity(scale, scale, tx_px, ty_px, tray_rem_opacity);
                self.update_tray_pin_visuals(tray_rect, pill_rect);
            } else {
                self.tray_bg.hide();
                self.tray_node.hide();
            }

            let divider_x = self
                .trail_divider_x(content, &sm)
                .filter(|x| show_dividers && !tray_span.is_some_and(|(left, _)| *x < left));
            if let Some(wdiv_x) = divider_x {
                if vertical {
                    let surface_w = 1.5 * dpi;
                    let surface_h = layout::divider_height_dips(pill_thickness) * dpi;
                    let center = (pill_cross_center * dpi, wdiv_x * dpi);
                    self.widget_divider.set_rotated_transform(
                        1.0,
                        1.0,
                        center.0 - surface_w * 0.5,
                        center.1 - surface_h * 0.5,
                        90.0,
                        center,
                    );
                } else {
                    let div_y =
                        pill_top + (pill_h - layout::divider_height_dips(pill_thickness)) * 0.5;
                    self.widget_divider.set_transform(
                        1.0,
                        1.0,
                        (axis.phys_x_from_width(pill_span, wdiv_x, 1.5) * dpi).round(),
                        (div_y * dpi).round(),
                    );
                }
            } else {
                self.widget_divider.hide();
            }
        } else {
            self.widget_divider.hide();
            self.tray_bg.hide();
            self.tray_node.hide();
            self.bin_bg.hide();
            self.bin_node.hide();
        }

        if let Some(main) = transfer_marker {
            // Reuse the dock divider as an insertion marker, including when
            // the target has no widgets yet.
            let main = main.clamp(main_start, main_end);
            if vertical {
                let width = 1.5 * dpi;
                let height = layout::divider_height_dips(pill_thickness) * dpi;
                let center = (pill_cross_center * dpi, main * dpi);
                self.widget_divider.set_rotated_transform(
                    1.0,
                    1.0,
                    center.0 - width * 0.5,
                    center.1 - height * 0.5,
                    90.0,
                    center,
                );
            } else {
                let y = pill_top + (pill_h - layout::divider_height_dips(pill_thickness)) * 0.5;
                self.widget_divider.set_transform(
                    1.0,
                    1.0,
                    (axis.phys_x_from_width(pill_span, main, 1.5) * dpi).round(),
                    (y * dpi).round(),
                );
            }
        }
        self.sync_keyboard_focus_visual(content, pill_span, dpi);
        self.sync_edit_visuals(content, pill_rect, &sm);

        // 4b. Scroll edge scrim + chevron overlays (only visible when dock content overflows).
        if sm.can_scroll_left {
            self.scroll_prev_node
                .set_content(Some(if self.hovered_scroll == Some(false) {
                    if rtl_horiz {
                        &self.scroll_next_hover_surf
                    } else {
                        &self.scroll_prev_hover_surf
                    }
                } else if rtl_horiz {
                    &self.scroll_next_surf
                } else {
                    &self.scroll_prev_surf
                }));
            if vertical {
                let center = (
                    pill_cross_center * dpi,
                    (sm.vp_left + SCROLL_EDGE_W_DIPS * 0.5) * dpi,
                );
                self.scroll_prev_node.set_rotated_transform(
                    1.0,
                    1.0,
                    center.0 - (SCROLL_EDGE_W_DIPS * dpi) * 0.5,
                    center.1 - (pill_thickness * dpi) * 0.5,
                    90.0,
                    center,
                );
            } else {
                let x = if rtl_horiz {
                    axis.phys_x_from_width(pill_span, sm.vp_left, SCROLL_EDGE_W_DIPS)
                } else {
                    sm.vp_left
                };
                self.scroll_prev_node.set_transform(
                    1.0,
                    1.0,
                    (x * dpi).floor(),
                    (pill_top * dpi).round(),
                );
            }
        } else {
            self.scroll_prev_node.hide();
        }
        if sm.can_scroll_right {
            self.scroll_next_node
                .set_content(Some(if self.hovered_scroll == Some(true) {
                    if rtl_horiz {
                        &self.scroll_prev_hover_surf
                    } else {
                        &self.scroll_next_hover_surf
                    }
                } else if rtl_horiz {
                    &self.scroll_prev_surf
                } else {
                    &self.scroll_next_surf
                }));
            if vertical {
                let center = (
                    pill_cross_center * dpi,
                    (sm.vp_right - SCROLL_EDGE_W_DIPS * 0.5) * dpi,
                );
                self.scroll_next_node.set_rotated_transform(
                    1.0,
                    1.0,
                    center.0 - (SCROLL_EDGE_W_DIPS * dpi) * 0.5,
                    center.1 - (pill_thickness * dpi) * 0.5,
                    90.0,
                    center,
                );
            } else {
                let x = if rtl_horiz {
                    axis.phys_x_from_width(
                        pill_span,
                        sm.vp_right - SCROLL_EDGE_W_DIPS,
                        SCROLL_EDGE_W_DIPS,
                    )
                } else {
                    sm.vp_right - SCROLL_EDGE_W_DIPS
                };
                self.scroll_next_node.set_transform(
                    1.0,
                    1.0,
                    (x * dpi).round(),
                    (pill_top * dpi).round(),
                );
            }
        } else {
            self.scroll_next_node.hide();
        }

        // 5. Floating drag ghost. It follows the pointer while dragged, then
        // lowers onto its slot's sliding cell after a drop or a cancel; the
        // lift spring grows it from the resting icon to the raised size.
        let mut ghost_rect = None;
        // A dragged folder stack needs the native folder fallback; it is
        // created on first need instead of at every startup.
        if stack_ghost.is_some() {
            self.ensure_folder_fallback_surface();
        }
        let app_ghost = if let Some(drag) = active_drag {
            (!drag.ghost_external).then(|| {
                (
                    drag.idx,
                    self.drag_pose(
                        layout::ContentItem::App(drag.idx),
                        drag.current_x,
                        drag.grab_offset_x,
                    ),
                    ghost_anchor.filter(|(idx, ..)| *idx == drag.idx),
                )
            })
        } else if let Some((idx, main, ..)) = ghost_anchor
            && let Some(pose) = self.landing_pose(layout::ContentItem::App(idx))
        {
            Some((
                idx,
                DragPose {
                    center: main,
                    ..pose
                },
                ghost_anchor,
            ))
        } else {
            None
        };
        if let Some((ghost_idx, pose, anchor)) = app_ghost
            && let Some(slot) = self.slots.get(ghost_idx)
        {
            let source = slot_icon_key(slot).unwrap_or_default();
            let loaded_ghost = self.icon_surfaces.get(source.as_ref());
            let surface_gen = loaded_ghost.map_or(0, |entry| entry.generation);
            let ghost_icon_px =
                loaded_ghost.map_or(icon_cache::ICON_PX as f32, |entry| entry.surface_px as f32);
            if self
                .drag_ghost_source
                .as_ref()
                .is_none_or(|(bound, bound_gen)| {
                    bound != source.as_ref() || *bound_gen != surface_gen
                })
            {
                let source = source.into_owned();
                let label = slot.label.clone();
                let surf = self
                    .icon_surfaces
                    .get(&source)
                    .map(|entry| entry.surface.clone())
                    .or_else(|| self.fallback_surface_for(&label));
                self.drag_ghost.set_content(surf.as_ref());
                self.drag_ghost_source = Some((source, surface_gen));
            }
            let ghost_lift = pose.lift.clamp(0.0, 1.0);
            let raised_dim = base * 1.14;
            let raised_bottom = win_h - VERTICAL_EDGE_GAP - 20.0;
            // Without a resting slot to lower onto, the ghost stays raised.
            let (rest_bottom, rest_dim) = anchor
                .map_or((raised_bottom, raised_dim), |(_, _, bottom, dim)| {
                    (bottom, dim)
                });
            let ghost_dim = rest_dim + (raised_dim - rest_dim) * ghost_lift;
            let (gx, gy) = if vertical {
                let main = (pose.center - ghost_dim * 0.5)
                    .clamp(sm.vp_left, (sm.vp_right - ghost_dim).max(sm.vp_left));
                axis.point(main, pill_cross_center - ghost_dim * 0.5)
            } else {
                let phys_center = axis.phys_main_x(pill_span, pose.center);
                let x =
                    (phys_center - ghost_dim * 0.5).clamp(4.0, (win_w - ghost_dim - 4.0).max(4.0));
                let bottom = rest_bottom + (raised_bottom - rest_bottom) * ghost_lift;
                (x, bottom - ghost_dim)
            };
            let s = (ghost_dim * dpi) / ghost_icon_px;
            self.drag_ghost.set_transform(s, s, gx * dpi, gy * dpi);
            // The shadow keeps the raised footprint, so its surface is never
            // re-rasterized while the ghost grows; only its opacity follows the lift.
            let (cx, bottom) = (gx + ghost_dim * 0.5, gy + ghost_dim);
            ghost_rect = Some((
                (
                    cx - raised_dim * 0.5,
                    bottom - raised_dim,
                    cx + raised_dim * 0.5,
                    bottom,
                ),
                ghost_lift,
            ));
        } else if let Some((stack_idx, pose)) = stack_ghost
            && let Some(visual) = self.stack_visuals.get(stack_idx)
        {
            let source = visual.path.as_str();
            let loaded_stack_ghost = self.icon_surfaces.get(source);
            let surface_gen = loaded_stack_ghost.map_or(0, |entry| entry.generation);
            let stack_ghost_icon_px = loaded_stack_ghost
                .map_or(icon_cache::ICON_PX as f32, |entry| entry.surface_px as f32);
            if self
                .drag_ghost_source
                .as_ref()
                .is_none_or(|(bound, bound_gen)| bound != source || *bound_gen != surface_gen)
            {
                let source = source.to_owned();
                let label = visual.label.clone();
                let surf = self
                    .icon_surfaces
                    .get(&source)
                    .map(|entry| entry.surface.clone())
                    .or_else(|| self.folder_fallback_surf.clone())
                    .or_else(|| self.fallback_surface_for(&label));
                self.drag_ghost.set_content(surf.as_ref());
                self.drag_ghost_source = Some((source, surface_gen));
            }
            let ghost_lift = pose.lift.clamp(0.0, 1.0);
            let dim = icon_size * (1.0 + 0.12 * ghost_lift);
            let drag_cx = pose.ghost_center(sm.vp_left, sm.vp_right, dim);
            let s = (dim * glyph_scale * dpi) / stack_ghost_icon_px;
            if vertical {
                let (ghost_x, ghost_y) = axis.point(
                    drag_cx - dim * glyph_scale * 0.5,
                    pill_cross_center - dim * glyph_scale * 0.5,
                );
                self.drag_ghost
                    .set_transform(s, s, ghost_x * dpi, ghost_y * dpi);
            } else {
                let phys_cx = axis.phys_main_x(pill_span, drag_cx);
                self.drag_ghost.set_transform(
                    s,
                    s,
                    (phys_cx - dim * glyph_scale * 0.5) * dpi,
                    (icon_base_bottom - dim - 4.0 * ghost_lift + dim * (1.0 - glyph_scale) * 0.5)
                        * dpi,
                );
            }
        } else {
            self.drag_ghost.hide();
        }

        self.sync_drag_shadows(ghost_rect, lifted_widget);

        // 6. Auto-height tooltip rendered last (suppressed when live thumbnail preview is shown).
        // The stack tooltip may refresh its cached item count (`&mut self`), so it
        // is resolved before any borrowed tooltip text below.
        let stack_tip = self
            .hovered_stack
            .and_then(|index| self.stack_tooltip_text(index));
        let preview_showing_for = self
            .preview
            .as_deref()
            .and_then(|p| p.try_borrow().ok())
            .and_then(|p| {
                if p.is_visible() {
                    p.owner_key().map(str::to_owned)
                } else {
                    None
                }
            });
        // Resolved before the tooltip text borrows `self` mutably (widget labels).
        let (win_x, win_y, _, _) = self
            .last_window_rect
            .unwrap_or_else(|| self.window_rect_for_layout());
        let focus_tip = self.focused_tip();
        // Borrow text from existing state; allocate only when the surface actually changes.
        // Cow keeps borrowed label strings allocation-free; only localized strings whose source
        // is produced by `loc::t` need an owned buffer.
        let tooltip_info: Option<(Cow<'_, str>, f32, f32)> = if active_drag.is_some()
            || self.widget_drag.is_some_and(|d| d.active)
            || self.stack_drag.is_some_and(|d| d.active)
            || self.hover_flyout_open
            || dynamic_island::is_modal_flyout_active()
            // The popup is a separate window: it would outlive the dock's slide-out.
            || self.hide_motion.value > 0.0
        {
            None
        } else if let Some((text, center)) = self.edit.tooltip() {
            // `edit.tooltip()` reads mirrored physical hit rects; invert back
            // once so the shared `phys_main_x` below lands cleanly on it.
            Some((
                Cow::Owned(text),
                axis.phys_main_x(pill_span, center),
                pill_top - 8.0,
            ))
        } else if let Some((idx, text)) = self.app_volume.tip_in(&self.slots) {
            let slot = &self.slots[idx];
            let lift = self.slot_lift(slot.scale, pill_top, pill_h);
            let icon_top = icon_base_bottom - lift - icon_size * slot.scale;
            let center_x = app_centers.get(idx).copied().unwrap_or(sm.apps_start_x) + slot.slide_x;
            Some((Cow::Borrowed(text), center_x, icon_top.min(pill_top) - 8.0))
        } else if let Some(is_next) = self.hovered_scroll {
            let cx = if is_next {
                sm.vp_right - SCROLL_EDGE_W_DIPS * 0.5
            } else {
                sm.vp_left + SCROLL_EDGE_W_DIPS * 0.5
            };
            Some((
                Cow::Borrowed(loc::t(loc::Key::ScrollDockHelp)),
                cx,
                pill_top - 8.0,
            ))
        } else if self.hovered_bin {
            let bin_rc = self.settings.show_recycle_bin.then(|| {
                let inset = layout::cell_inset_dips(pill_cross_end - pill_cross_start);
                axis.rect(
                    sm.right_anchor_x - base,
                    pill_cross_start + inset,
                    sm.right_anchor_x,
                    pill_cross_end - inset,
                )
            });
            let cx = bin_rc.map_or(axis.main_span(pill_rect).1 - 60.0, |rc| {
                let (l, r) = axis.main_span(rc);
                (l + r) * 0.5
            });
            Some((
                Cow::Borrowed(loc::t(loc::Key::RecycleBin)),
                cx,
                pill_top - 8.0,
            ))
        } else if self.hovered_tray {
            let tray_rc = self.tray_button_rect_in(content, pill_rect);
            let cx = tray_rc.map_or(axis.main_span(pill_rect).1 - 110.0, |rc| {
                let (l, r) = axis.main_span(rc);
                (l + r) * 0.5
            });
            Some((Cow::Owned(tray::button_tooltip()), cx, pill_top - 8.0))
        } else if let Some(index) = self.hovered_tray_pin
            && self.active_tray_pins.get(index).is_some()
            && let Some(tray) = self.tray_button_rect_in(content, pill_rect)
        {
            let pin_rc = tray_pin_rect_for_axis(
                axis,
                tray,
                tray_pin_cell(base),
                self.widget_gap(),
                self.tray_pin_visuals.len(),
                index,
            );
            let label = self
                .tray_pin_visuals
                .get(index)
                .map_or("", |pin| pin.label.as_str());
            // Zero synchronous filesystem I/O in `update_visuals`: read only cached count if any.
            let cached_count = self
                .active_tray_pins
                .get(index)
                .and_then(|path| self.folder_snapshots.get(path))
                .and_then(|snap| snap.total_count);
            let tooltip = cached_count.map_or(Cow::Borrowed(label), |count| {
                Cow::Owned(format!("{label} ({count})"))
            });
            let (l, r) = axis.main_span(pin_rc);
            Some((tooltip, (l + r) * 0.5, pill_top - 8.0))
        } else if let Some(index) = self.hovered_stack
            && let Some(text) = stack_tip
        {
            let cx = stack_rects
                .get(index)
                .map_or(axis.main_span(pill_rect).1 - 60.0, |rc| {
                    let (l, r) = axis.main_span(*rc);
                    (l + r) * 0.5
                });
            let lift = self
                .stack_visuals
                .get(index)
                .map_or(0.0, |sv| icon_size * (sv.scale - 1.0).max(0.0));
            Some((Cow::Owned(text), cx, (pill_top - lift).min(pill_top) - 8.0))
        } else if let Some(wid) = self.hovered_widget.as_deref().or(focus_tip.as_deref())
            && let Some((span_start, span_end)) = content.iter().find_map(|cell| {
                let layout::ContentItem::Widget(index) = cell.item else {
                    return None;
                };
                let widget = &self.widget_visuals[index];
                (widget.id.as_str() == wid).then(|| {
                    let (main_start, main_end) = axis.main_span(cell.rect);
                    (main_start + widget.slide_x, main_end + widget.slide_x)
                })
            })
            // A fast sweep can leave the hovered chip behind the pointer (chips that
            // resize or slide under a still cursor are not hit-tested again): never
            // show one chip's label while the pointer is over another.
            && (focus_tip.is_some()
                || self
                    .cursor_main_dips(axis)
                    .is_none_or(|main| main >= span_start - 1.0 && main <= span_end + 1.0))
        {
            let cx = (span_start + span_end) * 0.5;
            let settings = &self.settings;
            let sub = if focus_tip.is_some() {
                self.focused_button(wid)
            } else {
                self.hovered_widget_sub
            };
            // Without room to expand, the details of the chip are in its tooltip.
            let opens_details = sub.is_none_or(|zone| zone == TailAction::Expand.zone());
            let label = if opens_details && self.personal.details_in_tooltip(wid) {
                self.widget_runtime
                    .detail_tooltip(wid, settings, self.is_dark)
            } else {
                self.widget_runtime.hover_tooltip(wid, sub, settings)
            };
            Some((Cow::Borrowed(label), cx, pill_top - 8.0))
        } else if let Some(shell) = self.hovered_shell {
            Some((
                Cow::Owned(shell.label()),
                self.shell_center_in_cells(shell, &sm, content),
                pill_top - 8.0,
            ))
        } else if let Some(idx) = self.hovered_idx
            && let Some(slot) = self.slots.get(idx)
            && preview_showing_for.as_deref() != Some(slot.key.as_str())
        {
            let lift = self.slot_lift(slot.scale, pill_top, pill_h);
            let icon_top = icon_base_bottom - lift - icon_size * slot.scale;
            let top_edge = icon_top.min(pill_top);
            let center_x = app_centers.get(idx).copied().unwrap_or(sm.apps_start_x) + slot.slide_x;
            Some((Cow::Borrowed(slot.label.as_str()), center_x, top_edge - 8.0))
        } else {
            None
        };

        if let Some((text, center_x, bottom_y)) = tooltip_info {
            let center_x = axis.phys_main_x(pill_span, center_x);
            let anchor = if vertical {
                // The main axis is vertical: `center_x` is the hovered item's Y center.
                TooltipAnchor::Vertical {
                    center_y_px: win_y + (center_x * dpi).round() as i32,
                    pill_left_px: win_x + (pill_left * dpi).round() as i32,
                    pill_right_px: win_x + ((pill_left + pill_w) * dpi).round() as i32,
                    to_right: edge == DockEdge::Left,
                }
            } else {
                TooltipAnchor::Horizontal {
                    center_x_px: win_x + (center_x * dpi).round() as i32,
                    bottom_px: win_y + (bottom_y * dpi).round() as i32,
                    pill_bottom_px: win_y + ((pill_top + pill_h) * dpi).round() as i32,
                }
            };
            let request = TooltipRequest {
                text: text.as_ref(),
                dpi,
                is_dark: self.is_dark,
                border_rgb: self
                    .settings
                    .menu_border_color
                    .as_deref()
                    .and_then(design::parse_hex_rgb)
                    .unwrap_or(design::active_palette(self.is_dark).border_rgb),
                border_width_dips: self.settings.menu_border_thickness.clamp(0.0, 8.0) as f32,
                anchor,
            };
            // The popup escapes the dock window, which on a side dock is only the
            // shelf width. The in-window surface stays as the fallback when the
            // popup window cannot be created or presented.
            if TooltipPopup::with(|popup| popup.show(self.hwnd, &self.dcomp, &request))
                .flatten()
                .is_some()
            {
                // The popup owns the visible label and the node is hidden, so the
                // fallback cache must not claim the node still shows this text.
                self.tooltip_cache = None;
                self.tooltip_node.hide();
            } else if vertical {
                // The in-window surface lays text out along the horizontal axis
                // only; a side dock gets its tooltip from the popup or not at all.
                self.tooltip_cache = None;
                self.tooltip_node.set_content(None);
                self.tooltip_node.hide();
            } else {
                let needs_redraw = self
                    .tooltip_cache
                    .as_ref()
                    .is_none_or(|c| c.text != text.as_ref());
                if needs_redraw {
                    match self.dcomp.create_tooltip_surface(
                        text.as_ref(),
                        dpi,
                        self.is_dark,
                        self.settings
                            .menu_border_color
                            .as_deref()
                            .and_then(design::parse_hex_rgb)
                            .unwrap_or(design::active_palette(self.is_dark).border_rgb),
                        self.settings.menu_border_thickness.clamp(0.0, 8.0) as f32,
                    ) {
                        Ok((surf, w_dips, h_dips)) => {
                            self.tooltip_node.set_content(Some(&surf));
                            self.tooltip_cache = Some(TooltipCache {
                                text: text.into_owned(),
                                width_dips: w_dips,
                                height_dips: h_dips,
                            });
                        }
                        Err(error) => {
                            // Never move the previous label over the newly hovered
                            // item: it would describe a different widget.
                            opentaskbar_core::log::warn(format!(
                                "Dock tooltip surface could not be drawn: {error}"
                            ));
                            self.tooltip_cache = None;
                            self.tooltip_node.set_content(None);
                            self.tooltip_node.hide();
                        }
                    }
                }
                if let Some(ref tc) = self.tooltip_cache {
                    let tx = (center_x - tc.width_dips * 0.5)
                        .clamp(6.0, (win_w - tc.width_dips - 6.0).max(6.0))
                        .round();
                    let ty = (bottom_y - tc.height_dips).max(2.0).round();
                    self.tooltip_node.set_transform(
                        1.0,
                        1.0,
                        (tx * dpi).round(),
                        (ty * dpi).round(),
                    );
                }
            }
        } else {
            TooltipPopup::hide_shared(self.hwnd);
            self.tooltip_node.hide();
        }

        self.frame_scratch = scratch;
        // A badge that changed during this frame needs the next ones.
        if badge_motion_on && self.badge_motion.active() {
            self.ensure_animation();
        }
        self.dcomp.commit_if_dirty();
        if let Some(glass) = self.spatial_glass.as_ref() {
            glass.commit_if_dirty();
        }
        self.sync_input_region_at(Some(pill_top))
    }

    pub(crate) fn cancel_preview_timers(&self) {
        unsafe {
            let _ = KillTimer(self.hwnd as HWND, TIMER_PREVIEW_SHOW);
            let _ = KillTimer(self.hwnd as HWND, TIMER_PREVIEW_HIDE);
            let _ = KillTimer(self.hwnd as HWND, TIMER_PREVIEW_WATCH);
        }
    }

    pub(crate) fn is_cursor_over_dock_or_preview(&self) -> bool {
        let mut pt = POINT { x: 0, y: 0 };
        unsafe {
            if GetCursorPos(&mut pt) == 0 {
                return false;
            }
        }
        if let Some(rc) = self
            .preview
            .as_deref()
            .and_then(|p| p.try_borrow().ok())
            .and_then(|p| p.window_rect())
            && pt.x >= rc.left
            && pt.x < rc.right
            && pt.y >= rc.top
            && pt.y < rc.bottom
        {
            return true;
        }
        let mut client = pt;
        unsafe {
            ScreenToClient(self.hwnd as HWND, &mut client);
        }
        let mx = client.x as f32 / self.dpi;
        let my = client.y as f32 / self.dpi;
        let (pill_left, pill_top, pill_w, pill_h) = self.live_pill_geometry();
        // Generous vertical bridge between magnified icons and preview popup so moving upward never flickers.
        mx >= pill_left
            && mx <= pill_left + pill_w
            && my >= pill_top - 36.0
            && my <= pill_top + pill_h
    }

    pub(crate) fn hide_preview_now(&mut self) {
        self.cancel_preview_timers();
        self.preview_pending_idx = None;
        preview::deactivate_live_preview();
        if let Some(mut preview) = self
            .preview
            .as_deref()
            .and_then(|p| p.try_borrow_mut().ok())
        {
            preview.hide();
        }
    }

    pub(crate) fn schedule_preview_hide(&mut self) {
        self.preview_pending_idx = None;
        unsafe {
            let _ = KillTimer(self.hwnd as HWND, TIMER_PREVIEW_SHOW);
            SetTimer(
                self.hwnd as HWND,
                TIMER_PREVIEW_HIDE,
                layout::PREVIEW_DELAY_MS as u32,
                None,
            );
        }
    }

    pub(crate) fn sync_preview_hover(&mut self) {
        if self.drag.is_some() || !self.settings.previews_enabled {
            self.hide_preview_now();
            return;
        }
        let running_idx = self
            .hovered_idx
            .filter(|&i| self.slots.get(i).is_some_and(|s| !s.windows.is_empty()));
        if let Some(idx) = running_idx {
            unsafe {
                let _ = KillTimer(self.hwnd as HWND, TIMER_PREVIEW_HIDE);
            }
            let already_showing_this = self
                .preview
                .as_deref()
                .and_then(|p| p.try_borrow().ok())
                .is_some_and(|p| {
                    // A window opened/closed behind this icon since the show
                    // must re-show (fresh thumbnails) instead of keeping the
                    // stale card set for the whole hover.
                    p.is_visible()
                        && p.owner_key() == Some(self.slots[idx].key.as_str())
                        && p.matches_items(&self.slots[idx].windows)
                });
            if already_showing_this {
                return;
            }
            let preview_open = self
                .preview
                .as_deref()
                .and_then(|p| p.try_borrow().ok())
                .is_some_and(|p| p.is_visible());
            self.preview_pending_idx = Some(idx);
            if preview_open {
                self.show_preview_for_slot(idx);
            } else {
                unsafe {
                    SetTimer(
                        self.hwnd as HWND,
                        TIMER_PREVIEW_SHOW,
                        layout::PREVIEW_GRACE_MS as u32,
                        None,
                    );
                }
            }
        } else if self
            .preview
            .as_deref()
            .and_then(|p| p.try_borrow().ok())
            .is_some_and(|p| p.is_visible())
        {
            self.schedule_preview_hide();
        } else {
            self.preview_pending_idx = None;
            unsafe {
                let _ = KillTimer(self.hwnd as HWND, TIMER_PREVIEW_SHOW);
            }
        }
    }

    fn preview_anchor_for_slot(&self, idx: usize) -> Option<preview::PreviewAnchor> {
        let slot = self.slots.get(idx)?;
        let (win_x, win_y, _, _) = self
            .last_window_rect
            .unwrap_or_else(|| self.window_rect_for_layout());
        let (pill_left, pill_top, pill_w, _) = self.live_pill_geometry();
        let effective_max =
            if fisheye_enabled(&self.settings) && !magnification_expands_dock(&self.settings) {
                slot.scale.max(1.0)
            } else {
                1.0
            };
        let clearance = compute_preview_clearance(self.size_profile().icon, effective_max);
        let center_px = (self.live_slot_center_x(idx) * self.dpi).round() as i32;
        let edge = effective_edge(&self.settings);
        Some(if layout::is_vertical(edge) {
            let to_right = edge == DockEdge::Left;
            let near = if to_right {
                pill_left + pill_w + clearance
            } else {
                pill_left - clearance
            };
            preview::PreviewAnchor::BesideIcon {
                center_y_px: win_y + center_px,
                near_x_px: win_x + (near * self.dpi).round() as i32,
                to_right,
            }
        } else {
            preview::PreviewAnchor::AboveCenter {
                center_x_px: win_x + center_px,
                bottom_y_px: win_y
                    + ((pill_top - clearance - layout::PREVIEW_BASE_GAP_DIPS) * self.dpi).round()
                        as i32,
            }
        })
    }

    pub(crate) fn update_preview_anchor(&self) {
        let Some(index) = self.hovered_idx else {
            return;
        };
        let Some(slot) = self.slots.get(index) else {
            return;
        };
        let Some(mut popup) = self
            .preview
            .as_deref()
            .and_then(|p| p.try_borrow_mut().ok())
        else {
            return;
        };
        if popup.is_visible()
            && popup.owner_key() == Some(slot.key.as_str())
            && let Some(anchor) = self.preview_anchor_for_slot(index)
        {
            popup.update_anchor(anchor);
        }
    }

    pub(crate) fn show_preview_for_slot(&mut self, idx: usize) {
        self.show_preview_for_slot_with_policy(idx, false);
    }

    /// Creates the preview popup on first real use. It owns a hidden HWND,
    /// its own DirectComposition foreground target and an OLE drop-target
    /// registration, so a session that never hovers a running app (or drags a
    /// group) should not pay for it at startup.
    fn ensure_preview_popup(&mut self) {
        if self.preview.is_some() {
            return;
        }
        let hwnd = self.hwnd;
        self.preview = preview::PreviewPopup::new(hwnd, move || unsafe {
            let _ = PostMessageW(hwnd as HWND, WM_APP_PREVIEW_LEAVE, 0, 0);
        });
    }

    pub(crate) fn show_preview_for_slot_with_policy(&mut self, idx: usize, drag: bool) {
        if !drag && !self.settings.previews_enabled {
            return;
        }
        let Some(slot) = self.slots.get(idx) else {
            return;
        };
        if slot.windows.is_empty() {
            return;
        }
        let key = slot.key.clone();
        let items = slot.windows.clone();
        let Some(anchor) = self.preview_anchor_for_slot(idx) else {
            return;
        };
        let profile = self.size_profile();
        self.ensure_preview_popup();

        if let Some(mut preview) = self
            .preview
            .as_deref()
            .and_then(|p| p.try_borrow_mut().ok())
        {
            // reference size-profile card dimensions (228x154 / 250x180 DIP).
            preview.set_card_size(profile.preview_card.0, profile.preview_card.1);
            // Clear Crystal optical glass config (strictly active in Glass mode).
            preview.set_glass_config(
                crate::design::spatial_glass::SpatialGlassConfig::from_settings(
                    &self.settings,
                    self.settings.dock_background,
                    self.settings.dock_opacity,
                    self.is_dark,
                    false,
                )
                .adaptive_when(self.system_colors.is_none()),
            );
            preview.show_anchored(&key, &items, anchor, self.is_dark);
            // DWM Aero Peek is user-controlled: HKCU\...\DWM\EnableAeroPeek = 0
            // means no live preview even though the thumbnails still render.
            // Resolved once per show; card hovers reuse it for peek activation.
            // Peek only starts once the pointer actually reaches a preview
            // card, never on the icon hover that opened the popup.
            let aero_peek = preview::aero_peek_enabled();
            preview.set_live_preview_enabled(aero_peek);
            unsafe {
                SetTimer(
                    self.hwnd as HWND,
                    TIMER_PREVIEW_WATCH,
                    layout::PREVIEW_FADE_MS as u32,
                    None,
                );
            }
        }
        self.update_visuals();
    }

    // ---------------------------------------------------------------------
    // WidgetHoverCoordinator wiring (message loop ↔ hover policy).
    // ---------------------------------------------------------------------

    /// Physical dock rect in pixels, used as the window-picker anchor. Both the
    /// primary dock and a secondary mirror resolve this from their own HWND.
    pub(crate) fn dock_screen_rect(&self) -> (i32, i32, i32, i32) {
        let mut rc = RECT::default();
        if unsafe { GetWindowRect(self.hwnd as HWND, &mut rc) } != 0
            && rc.right > rc.left
            && rc.bottom > rc.top
        {
            (rc.left, rc.top, rc.right, rc.bottom)
        } else {
            // `last_window_rect` is (x, y, width, height); consumers below
            // expect an LTRB rect, which matters on negative-origin monitors.
            self.last_window_rect
                .map(|(x, y, width, height)| (x, y, x + width, y + height))
                .unwrap_or((
                    self.monitor.left,
                    self.monitor.top,
                    self.monitor.right,
                    self.monitor.bottom,
                ))
        }
    }

    /// The pointer's main-axis position in dock client DIPs, read live from the OS.
    fn cursor_main_dips(&self, axis: layout::DockAxis) -> Option<f32> {
        let mut pt = POINT { x: 0, y: 0 };
        // SAFETY: plain Win32 calls on the dock's own window handle.
        unsafe {
            if GetCursorPos(&mut pt) == 0 || ScreenToClient(self.hwnd as HWND, &mut pt) == 0 {
                return None;
            }
        }
        Some(axis.phys_main_x(
            self.live_pill_main_span(),
            axis.main_coordinate(pt.x as f32 / self.dpi, pt.y as f32 / self.dpi),
        ))
    }

    pub(crate) fn hide_tooltip_for_flyout(&mut self) {
        self.tooltip_node.hide();
        self.tooltip_cache = None;
        TooltipPopup::hide_shared(self.hwnd);
        self.dcomp.commit_if_dirty();
    }

    /// Candidate icon specs for a group member path, in resolution order.
    pub(crate) fn group_member_icon_candidates(&self, member_path: &str) -> Vec<String> {
        let mut candidates: Vec<String> = Vec::new();
        if let Some(slot) = self.slots.iter().find(|slot| {
            group_member_matches_slot(member_path, slot, &self.pins, &self.running_windows)
        }) {
            for cand in &slot.icon_candidates {
                if !cand.trim().is_empty()
                    && !candidates.iter().any(|c| c.eq_ignore_ascii_case(cand))
                {
                    candidates.push(cand.clone());
                }
            }
            if !slot.icon_source.trim().is_empty()
                && !candidates
                    .iter()
                    .any(|c| c.eq_ignore_ascii_case(&slot.icon_source))
            {
                candidates.push(slot.icon_source.clone());
            }
        }
        let trimmed = member_path.trim();
        if !trimmed.is_empty() && !candidates.iter().any(|c| c.eq_ignore_ascii_case(trimmed)) {
            if let Some(aumid) = apps_folder_aumid_from_spec(trimmed) {
                for cand in pins::icon_candidates_for_app(Some(aumid), "", Some(trimmed)) {
                    if !candidates.iter().any(|c| c.eq_ignore_ascii_case(&cand)) {
                        candidates.push(cand);
                    }
                }
            }
            if !candidates.iter().any(|c| c.eq_ignore_ascii_case(trimmed)) {
                candidates.push(trimmed.to_owned());
            }
        }
        candidates
    }

    /// Resolves a crisp `FlyoutIcon` for a group member's candidate specs from
    /// cached raw icons (falling back to `icon_cache::resolve_first_valid`).
    /// Pure extraction/disk work; callers run it off the UI thread.
    pub(crate) fn resolve_group_member_flyout_icon(candidates: &[String]) -> Option<FlyoutIcon> {
        for cand in candidates {
            if let Some(raw) = icon_cache::read_cached_raw(cand) {
                return Some(FlyoutIcon {
                    width: raw.width,
                    height: raw.height,
                    bgra: raw.pixels.clone(),
                });
            }
        }
        icon_cache::resolve_first_valid(candidates, icon_cache::ICON_PX).map(flyout_icon_from_raw)
    }

    /// Group flyout: the group name and app count as the flyout header, a
    /// compact adaptive grid of the real app icons with short names, and an
    /// edit action that opens the group editor in edit mode.
    /// Right-clicking a member tile offers removing it from the group.
    pub(crate) fn open_group_flyout(&mut self, group_index: usize, slot_path: &str) {
        if self.hover_flyout_open {
            return;
        }
        let Some(group) = self.settings.app_groups.get(group_index).cloned() else {
            return;
        };
        if group.executable_paths.is_empty() {
            return;
        }
        // Per-member presentation data is resolved once up front; the live
        // closure only reshuffles path order (drag reorder), so a reorder
        // never re-resolves icons or touches settings mid-modal-loop.
        // Icons already in the memory cache paint immediately; the rest are
        // resolved on a worker thread and streamed into the open flyout, so
        // opening a group never blocks the UI thread on disk reads or the
        // 1.5 s extractor deadline per member.
        let mut icons: std::collections::HashMap<String, Option<crate::ui::flyout::FlyoutIcon>> =
            std::collections::HashMap::new();
        let mut pending_icons: Vec<(String, Vec<String>)> = Vec::new();
        let mut titles: std::collections::HashMap<String, String> =
            std::collections::HashMap::new();
        let mut running: std::collections::HashMap<String, bool> = std::collections::HashMap::new();
        for path in &group.executable_paths {
            let candidates = self.group_member_icon_candidates(path);
            let warm = candidates.iter().find_map(|cand| {
                icon_cache::lookup_memory_cached(cand, icon_cache::ICON_PX)
                    .map(flyout_icon_from_tuple)
            });
            if warm.is_none() {
                pending_icons.push((path.clone(), candidates));
            }
            icons.insert(path.clone(), warm);
            titles.insert(path.clone(), group_member_title(path, &self.slots));
            running.insert(
                path.clone(),
                self.running_windows
                    .iter()
                    .any(|window| group_member_matches_window(path, window)),
            );
        }
        let (icon_tx, icon_rx) = mpsc::channel::<(String, Option<crate::ui::flyout::FlyoutIcon>)>();
        let live_handle = LiveUpdateHandle::new();
        crate::ui::flyout::set_next_live_update_handle(Some(live_handle.clone()));
        if !pending_icons.is_empty() {
            let worker_handle = live_handle.clone();
            let spawn_result = std::thread::Builder::new()
                .name("dock-group-icons".to_owned())
                .spawn(move || {
                    for (path, candidates) in pending_icons {
                        if worker_handle.is_closed() {
                            break;
                        }
                        let icon = DockState::resolve_group_member_flyout_icon(&candidates);
                        if icon_tx.send((path, icon)).is_err() {
                            break;
                        }
                        worker_handle.notify();
                    }
                });
            if let Err(error) = spawn_result {
                opentaskbar_core::log::warn(format!(
                    "group flyout icon thread spawn failed: {error}"
                ));
            }
        }
        let cols = group_flyout_columns(group.executable_paths.len());
        let width_dips = (2.0 * crate::ui::flyout::FLYOUT_PAD_DIPS
            + cols as f32 * crate::ui::flyout::APP_TILE_W_DIPS
            + (cols.saturating_sub(1)) as f32 * 8.0)
            .max(236.0);
        let accent = design::active_palette(self.is_dark).accent;
        let build_spec = |order: &[String],
                          title: &str,
                          editing_title: bool,
                          icons: &std::collections::HashMap<
            String,
            Option<crate::ui::flyout::FlyoutIcon>,
        >| {
            let title_block = if editing_title {
                FlyoutBlock::TextInput {
                    id: GROUP_FLYOUT_TITLE_ID,
                    label: std::borrow::Cow::Borrowed(loc::t(loc::Key::AppGroupEditorNameLabel)),
                    value: title.to_owned(),
                    numeric: false,
                    password: false,
                    min: 0.0,
                    max: 0.0,
                }
            } else {
                FlyoutBlock::EditableTitle {
                    id: GROUP_FLYOUT_TITLE_ID,
                    edit_id: GROUP_FLYOUT_EDIT_ACTION_ID,
                    title: title.to_owned(),
                    glyph_color: accent,
                }
            };
            FlyoutSpec {
                atmosphere: None,
                title: std::borrow::Cow::Borrowed(""),
                subtitle: None,
                width_dips,
                blocks: vec![
                    title_block,
                    FlyoutBlock::AppTileGrid(
                        order
                            .iter()
                            .enumerate()
                            .map(|(offset, path)| crate::ui::flyout::AppTile {
                                id: GROUP_FLYOUT_ROW_ID_BASE + offset as u32,
                                title: titles.get(path).cloned().unwrap_or_default(),
                                icon: icons.get(path).cloned().flatten(),
                                running: running.get(path).copied().unwrap_or(false),
                            })
                            .collect(),
                    ),
                ],
            }
        };
        let order = std::rc::Rc::new(std::cell::RefCell::new(group.executable_paths.clone()));
        let spec = build_spec(&order.borrow(), &group.name, false, &icons);
        let group_tag = group.id.clone();
        let (anchor_x, anchor_y) = self
            .slots
            .iter()
            .position(|s| s.group_index == Some(group_index))
            .or_else(|| {
                self.slots
                    .iter()
                    .position(|s| s.launch_path.eq_ignore_ascii_case(slot_path))
            })
            .map(|idx| {
                let cx = self.rest_slot_center_x(idx);
                let cell = self.size_profile().cell;
                let (_, pill_top, _, pill_h) = self.live_pill_geometry();
                self.flyout_anchor_px((
                    cx - cell * 0.5,
                    pill_top,
                    cx + cell * 0.5,
                    pill_top + pill_h,
                ))
            })
            .unwrap_or_else(|| self.flyout_anchor_center_px());
        self.hide_tooltip_for_flyout();
        self.hover_flyout_open = true;
        let mut chosen: Option<String> = None;
        let mut remove_target: Option<String> = None;
        let mut edit_requested = false;
        let mut editing_title = false;
        let mut renamed_title: Option<String> = None;
        {
            let _modal_guard = dynamic_island::ModalFlyoutGuard::enter();
            let mut on_secondary = |id: u32| -> bool {
                if id < GROUP_FLYOUT_ROW_ID_BASE {
                    return false;
                }
                let Some(path) = order
                    .borrow()
                    .get((id - GROUP_FLYOUT_ROW_ID_BASE) as usize)
                    .cloned()
                else {
                    return false;
                };
                let remove = crate::platform::win32::show_group_member_context_menu(
                    self.hwnd,
                    self.is_dark,
                    &self.settings,
                    None,
                );
                if remove {
                    remove_target = Some(path);
                }
                remove
            };
            let mut on_live = |event: crate::ui::flyout::LiveEvent| {
                use crate::ui::flyout::{LiveEvent, LiveOutcome};
                match event {
                    LiveEvent::Click(GROUP_FLYOUT_EDIT_ACTION_ID) => {
                        edit_requested = true;
                        LiveOutcome::Close
                    }
                    LiveEvent::Click(GROUP_FLYOUT_TITLE_ID) => {
                        editing_title = true;
                        LiveOutcome::Update(build_spec(&order.borrow(), &group.name, true, &icons))
                    }
                    LiveEvent::TextCommit { id, text } if id == GROUP_FLYOUT_TITLE_ID => {
                        renamed_title = Some(text.clone());
                        editing_title = false;
                        LiveOutcome::Update(build_spec(&order.borrow(), &text, false, &icons))
                    }
                    LiveEvent::Click(id) if id >= GROUP_FLYOUT_ROW_ID_BASE => {
                        chosen = order
                            .borrow()
                            .get((id - GROUP_FLYOUT_ROW_ID_BASE) as usize)
                            .cloned();
                        LiveOutcome::Close
                    }
                    LiveEvent::Reorder { from, to, .. } => {
                        let mut current = order.borrow_mut();
                        *current = layout::group_reorder(&current, from, to);
                        LiveOutcome::Update(build_spec(
                            &current,
                            &group.name,
                            editing_title,
                            &icons,
                        ))
                    }
                    LiveEvent::Update => {
                        let mut changed = false;
                        while let Ok((path, icon)) = icon_rx.try_recv() {
                            icons.insert(path, icon);
                            changed = true;
                        }
                        // Never rebuild the title editor from a background icon
                        // arrival: the queued icons are picked up when the edit
                        // commits and the spec is rebuilt with its text.
                        if changed && !editing_title {
                            LiveOutcome::Update(build_spec(
                                &order.borrow(),
                                &group.name,
                                editing_title,
                                &icons,
                            ))
                        } else {
                            LiveOutcome::KeepOpen
                        }
                    }
                    _ => LiveOutcome::Update(build_spec(
                        &order.borrow(),
                        &group.name,
                        editing_title,
                        &icons,
                    )),
                }
            };
            let _ = crate::ui::flyout::show_flyout_interactive_live_with_options(
                &group_tag,
                self.hwnd,
                self.is_dark,
                anchor_x,
                anchor_y,
                spec,
                Some(&mut on_secondary),
                BorderStyle::from_menu_settings(self.is_dark, &self.settings),
                FlyoutOptions::stack().with_edge(self.dock_flyout_edge()),
                &mut on_live,
            );
        }
        live_handle.detach();
        self.hover_flyout_open = false;
        let order = order.borrow().clone();
        let mut renamed = false;
        if let Some(name) = renamed_title {
            let name = name.trim();
            let mut candidate = self.settings.clone();
            if let Some(candidate_group) = candidate
                .app_groups
                .iter_mut()
                .find(|candidate_group| candidate_group.id == group_tag)
            {
                name.clone_into(&mut candidate_group.name);
            }
            let valid_name = !name.is_empty()
                && name.chars().count() <= opentaskbar_core::settings::GROUP_NAME_MAX_CHARS
                && !candidate.validate().contains(&"AppGroupsInvalid");
            if valid_name {
                if let Some(current_group) = self
                    .settings
                    .app_groups
                    .iter_mut()
                    .find(|current_group| current_group.id == group_tag)
                {
                    renamed = current_group.name != name;
                    name.clone_into(&mut current_group.name);
                }
            } else {
                self.open_app_group_editor(Some(group_tag), Vec::new());
                return;
            }
        }
        // A drag reorder is persisted first so a member removal or the editor
        // (which reads the saved file) never starts from the stale order.
        let reordered = order != group.executable_paths;
        if reordered && let Some(member) = self.settings.app_groups.get_mut(group_index) {
            member.executable_paths.clone_from(&order);
        }
        let removed = remove_target.is_some_and(|path| {
            opentaskbar_core::settings::remove_member(&mut self.settings, &group_tag, &path)
        });
        if reordered || removed || renamed {
            if let Err(error) = self.save_settings_change(&settings::settings_path()) {
                opentaskbar_core::log::error(format!("Could not save app group change: {error}"));
                tray::show_action_error(self.hwnd, loc::t(loc::Key::ErrorSaveAppGroup));
            }
            self.reload_settings_live();
        }
        if removed {
            return;
        }
        if edit_requested {
            self.open_app_group_editor(Some(group_tag), Vec::new());
            return;
        }
        if let Some(path) = chosen {
            self.activate_group_member(&path);
        }
    }

    /// Tile activation: switch to the member's live window when it has one
    /// (verified like a dock click), otherwise launch the app.
    pub(crate) fn activate_group_member(&mut self, path: &str) {
        let live: Vec<(usize, u32)> = self
            .running_windows
            .iter()
            .filter(|window| group_member_matches_window(path, window))
            .map(|window| (window.hwnd, window.pid))
            .collect();
        if !live.is_empty() {
            let slot_idx = live
                .first()
                .and_then(|(hwnd, _)| self.find_slot_index_for_hwnd(*hwnd))
                .or_else(|| {
                    self.slots.iter().position(|slot| {
                        group_member_matches_slot(path, slot, &self.pins, &self.running_windows)
                    })
                });
            let handled = if let Some(idx) = slot_idx {
                self.activate_dock_windows(idx, &live)
            } else {
                let ok = tracker::activate_or_toggle_verified(&live, self.keyboard_target_hwnd);
                self.note_external_foreground();
                ok
            };
            if handled {
                return;
            }
        }
        self.launch_app_on_dock(path.to_owned(), live.first().map(|w| w.0), false);
    }

    /// Opens a widget flyout anchored on the dock item `rc`, opening away from
    /// the dock edge. Widgets marked `widget_opens_no_dock_popup` open nothing.
    pub(crate) fn open_widget_flyout_at(&mut self, id: &str, rc: DipRect) -> bool {
        if self.hover_flyout_open || dynamic_island::is_modal_flyout_active() {
            return false;
        }
        if crate::widgets::registry::widget_opens_no_dock_popup(id) {
            crate::ui::flyout::set_next_hover_anchor(None);
            return false;
        }
        self.open_dock_widget_flyout_at(id, rc)
    }

    /// Shared setup + modal pump for dock-anchored popups (the island card and
    /// the dock's own widget flyout): tooltip/foreground/keyboard-target
    /// propagation, anchor/edge, the single-chip and all-chips repainters, the
    /// background clock tick, and the modal guard. The dock's handlers wait
    /// while the popup runs, so value changes repaint through the given
    /// closures; `body` receives them (as the dyn signatures the popup APIs
    /// take) plus the runtime/settings split borrows.
    #[allow(clippy::too_many_arguments)]
    fn with_dock_popup_session<R>(
        &mut self,
        id: &str,
        rc: DipRect,
        body: impl FnOnce(
            &mut dyn FnMut(&dcomp::WidgetChipSpec),
            &mut dyn FnMut(&crate::widgets::ChipSpecSource<'_>),
            i32,
            i32,
            crate::ui::flyout::FlyoutEdge,
            &mut crate::widgets::WidgetRuntime,
            &mut DockSettings,
            usize,
            bool,
        ) -> R,
    ) -> R {
        self.hide_tooltip_for_flyout();
        self.note_external_foreground();
        if self.keyboard_target_hwnd != 0 {
            self.widget_runtime
                .set_keyboard_target_hwnd(self.keyboard_target_hwnd);
        }
        let (ax, ay) = self.flyout_anchor_px(rc);
        let edge = self.dock_flyout_edge();
        self.hover_flyout_open = true;
        let open_id: Option<String> = self
            .widget_visuals
            .iter()
            .find(|wv| wv.id == id)
            .map(|wv| wv.id.clone());
        let clock_settings = self.settings.clone();
        let paint = self.chip_paint(&clock_settings);
        let engine = &self.dcomp;
        let visuals = std::cell::RefCell::new(&mut self.widget_visuals);
        let scratch = std::cell::RefCell::new(String::new());
        let repaint = |chip_id: &str, spec: &dcomp::WidgetChipSpec| -> bool {
            let mut visuals = visuals.borrow_mut();
            visuals
                .iter_mut()
                .find(|wv| wv.id == chip_id)
                .is_some_and(|wv| {
                    paint.repaint(
                        engine,
                        wv,
                        spec,
                        WidgetInteraction::Idle,
                        &mut scratch.borrow_mut(),
                    )
                })
        };
        let mut refresh_chip = |spec: &dcomp::WidgetChipSpec| {
            if let Some(chip_id) = open_id.as_deref()
                && repaint(chip_id, spec)
            {
                engine.commit();
            }
        };
        let mut refresh_all = |spec_for: &crate::widgets::ChipSpecSource<'_>| {
            let mut changed = false;
            for wv in visuals.borrow_mut().iter_mut() {
                if !background_chip_repaints(wv.id.as_str(), open_id.as_deref()) {
                    continue;
                }
                let spec = spec_for(wv.id.as_str());
                changed |= paint.repaint(
                    engine,
                    wv,
                    &spec,
                    WidgetInteraction::Idle,
                    &mut scratch.borrow_mut(),
                );
            }
            if changed {
                engine.commit();
            }
        };
        let mut background_tick = || {
            if repaint("clock", &crate::widgets::clock_chip_spec(&clock_settings)) {
                engine.commit();
            }
        };
        let result = {
            let _modal_guard = dynamic_island::ModalFlyoutGuard::enter();
            let runtime = &mut self.widget_runtime;
            let settings = &mut self.settings;
            let (hwnd, is_dark) = (self.hwnd, self.is_dark);
            crate::ui::flyout::with_background_tick(&mut background_tick, || {
                body(
                    &mut refresh_chip,
                    &mut refresh_all,
                    ax,
                    ay,
                    edge,
                    runtime,
                    settings,
                    hwnd,
                    is_dark,
                )
            })
        };
        self.hover_flyout_open = false;
        result
    }

    /// Opens the dock's own widget flyout anchored on the dock item `rc`, opening
    /// away from the dock edge. The Keyboard flyout targets the last external
    /// foreground window, never the dock or one of our popups.
    pub(crate) fn open_dock_widget_flyout_at(&mut self, id: &str, rc: DipRect) -> bool {
        if self.hover_flyout_open || dynamic_island::is_modal_flyout_active() {
            return false;
        }
        if crate::widgets::registry::canonical_widget_id(id) == "bluetoothbattery" {
            self.trigger_wireless_charging_sheen();
        }
        self.with_dock_popup_session(
            id,
            rc,
            |refresh_chip, refresh_all, ax, ay, edge, runtime, settings, hwnd, is_dark| {
                runtime.open_widget_flyout_with_chip_refresh(
                    id,
                    hwnd,
                    is_dark,
                    ax,
                    ay,
                    edge,
                    settings,
                    refresh_chip,
                    refresh_all,
                )
            },
        )
    }

    /// Remembers the last foreground window that is not OpenTaskbar's own dock,
    /// island, menu or flyout (the Keyboard Layout widget switches *that* app).
    pub(crate) fn note_external_foreground(&mut self) {
        let foreground = unsafe { GetForegroundWindow() } as usize;
        if foreground == 0 || foreground == self.hwnd {
            return;
        }
        let mut pid = 0u32;
        unsafe {
            GetWindowThreadProcessId(foreground as HWND, &mut pid);
        }
        if pid == 0 || pid == std::process::id() {
            return;
        }
        self.keyboard_target_hwnd = foreground;
        if !dynamic_island::is_modal_flyout_active() {
            self.widget_runtime.set_keyboard_target_hwnd(foreground);
        }
    }

    /// Primary activation (left click / Enter) on a folder stack: open the
    /// folder in File Explorer. The contents flyout stays reachable from the
    /// stack's right-click menu.
    pub(crate) fn open_stack_in_explorer(&mut self, index: usize) {
        if let Some(path) = self.stack_visuals.get(index).map(|v| v.path.clone()) {
            open_folder_in_explorer(&path);
        }
    }

    /// Opens a live-hydrating contents flyout immediately (< 10 ms)
    /// without running `read_dir` or shell icon extraction on the dock UI thread.
    pub(crate) fn open_stack_flyout(&mut self, index: usize) {
        if self.hover_flyout_open {
            return;
        }
        let Some(visual) = self.stack_visuals.get(index) else {
            return;
        };
        let path = visual.path.clone();
        let label = visual.label.clone();
        let canonical = canonical_folder_key(&path);
        let flyout_tag = format!("stack:{canonical}");
        // Check reopen suppression BEFORE any directory/snapshot or icon work,
        // keyed by normalized folder path so identically named folders never collide.
        if crate::ui::flyout::should_suppress_reopen(&flyout_tag) {
            return;
        }

        let now = Instant::now();
        let cached_snap = self.folder_snapshots.get(&path).cloned();
        let needs_scan = cached_snap.as_ref().is_none_or(|snap| !snap.is_fresh(now));
        let scan_gen = if needs_scan {
            self.folder_snapshots
                .mark_in_flight(&path)
                .unwrap_or_else(|| self.folder_snapshots.generation(&path))
        } else {
            self.folder_snapshots.generation(&path)
        };
        let mut current_entries: Option<Vec<layout::StackEntry>> = match cached_snap.as_ref() {
            Some(snap) => snap
                .entries
                .clone()
                .or_else(|| (!needs_scan).then(Vec::new)),
            None => None,
        };
        let mut resolved_icons: HashMap<String, FlyoutIcon> = HashMap::new();
        if let Some(entries) = current_entries.as_deref() {
            for entry in entries {
                if let Some(icon) =
                    icon_cache::lookup_memory_cached(&entry.path, icon_cache::ICON_PX)
                {
                    resolved_icons.insert(entry.path.clone(), flyout_icon_from_tuple(icon));
                }
            }
        }
        let mut row_ids = StackRowIds::new();
        let mut unreadable = false;
        let initial_state = match current_entries.as_deref() {
            Some(list) => StackEntriesState::Ready(list),
            None => StackEntriesState::Loading,
        };
        let initial_spec =
            build_stack_flyout_spec(&label, &path, initial_state, &resolved_icons, &mut row_ids);

        let (anchor_x, anchor_y) = self.stack_rects_dips().get(index).copied().map_or_else(
            || self.flyout_anchor_center_px(),
            |rc| self.flyout_anchor_px(rc),
        );

        let (tx, rx) = mpsc::channel::<StackHydrationMsg>();
        let live_handle = LiveUpdateHandle::new();
        crate::ui::flyout::set_next_live_update_handle(Some(live_handle.clone()));

        let worker_path = path.clone();
        let worker_key = canonical;
        let worker_entries = current_entries.clone();
        let worker_handle = live_handle.clone();
        let pending_snaps = self.pending_folder_snapshots.clone();
        let dock_hwnd = self.hwnd;
        let spawn_failure_tx = tx.clone();
        let spawn_result = std::thread::Builder::new()
            .name("dock-stack-hydrate".to_owned())
            .spawn(move || {
                let entries = if needs_scan {
                    let scanned =
                        read_stack_entries_bounded(&worker_path, layout::STACK_FLYOUT_MAX_ITEMS);
                    let (ordered, snap_result, scanned_ok) = match scanned {
                        Some((ordered, total_count)) => {
                            let res = FolderSnapshotResult {
                                key: worker_key,
                                generation: scan_gen,
                                entries: Some(ordered.clone()),
                                total_count,
                                refreshed_at: Instant::now(),
                            };
                            (ordered, res, true)
                        }
                        None => (
                            Vec::new(),
                            FolderSnapshotResult {
                                key: worker_key,
                                generation: scan_gen,
                                entries: None,
                                total_count: 0,
                                refreshed_at: Instant::now(),
                            },
                            false,
                        ),
                    };
                    if let Ok(mut queue) = pending_snaps.lock() {
                        queue.push(snap_result);
                    }
                    unsafe {
                        let _ = PostMessageW(dock_hwnd as HWND, WM_APP_FOLDER_SNAPSHOT, 0, 0);
                    }
                    if !worker_handle.is_closed() {
                        let payload = scanned_ok.then(|| ordered.clone());
                        let _ = tx.send(StackHydrationMsg::Snapshot(payload));
                        worker_handle.notify();
                    }
                    ordered
                } else {
                    worker_entries.unwrap_or_default()
                };

                if worker_handle.is_closed() || entries.is_empty() {
                    return;
                }

                // Resolve uncached real icons off-thread: visible first 12 rows first,
                // then the remaining rows, streaming LiveEvent::Update patches as they finish.
                let uncached: Vec<String> = entries
                    .iter()
                    .map(|e| e.path.clone())
                    .filter(|spec| {
                        icon_cache::lookup_memory_cached(spec, icon_cache::ICON_PX).is_none()
                    })
                    .collect();
                if uncached.is_empty() {
                    return;
                }
                let split = uncached.len().min(12);
                let (first_batch, rest_batch) = uncached.split_at(split);
                for batch in [first_batch, rest_batch] {
                    if batch.is_empty() || worker_handle.is_closed() {
                        continue;
                    }
                    let icons = icon_cache::resolve_batch_with_fallback(batch, icon_cache::ICON_PX);
                    if !icons.is_empty() && !worker_handle.is_closed() {
                        let _ = tx.send(StackHydrationMsg::Icons(icons));
                        worker_handle.notify();
                    }
                }
            });
        if let Err(error) = spawn_result {
            // Without this the modal would sit on "Loading" forever: report
            // the same Unreadable state a failed folder scan produces.
            opentaskbar_core::log::warn(format!(
                "stack flyout hydration thread spawn failed: {error}"
            ));
            let _ = spawn_failure_tx.send(StackHydrationMsg::Snapshot(None));
            live_handle.notify();
        }

        self.hide_tooltip_for_flyout();
        self.hover_flyout_open = true;
        let mut pending_launch: Option<PathBuf> = None;
        let mut open_explorer = false;
        let mut last_spec = initial_spec.clone();
        {
            let _modal_guard = dynamic_island::ModalFlyoutGuard::enter();
            crate::ui::flyout::show_flyout_live_with_options(
                &flyout_tag,
                self.hwnd,
                self.is_dark,
                anchor_x,
                anchor_y,
                initial_spec,
                BorderStyle::from_menu_settings(self.is_dark, &self.settings),
                FlyoutOptions::stack().with_edge(self.dock_flyout_edge()),
                |event| match event {
                    LiveEvent::Update => {
                        let mut changed = false;
                        let mut disconnected = false;
                        loop {
                            let msg = match rx.try_recv() {
                                Ok(msg) => msg,
                                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                                    disconnected = true;
                                    break;
                                }
                                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                            };
                            match msg {
                                StackHydrationMsg::Snapshot(Some(entries)) => {
                                    current_entries = Some(entries);
                                    unreadable = false;
                                    changed = true;
                                }
                                StackHydrationMsg::Snapshot(None) => {
                                    current_entries = None;
                                    unreadable = true;
                                    changed = true;
                                }
                                StackHydrationMsg::Icons(batch) => {
                                    for (spec, icon) in batch {
                                        resolved_icons.insert(spec, flyout_icon_from_tuple(icon));
                                    }
                                    changed = true;
                                }
                            }
                        }
                        // Worker died (panic) before any snapshot arrived:
                        // surface Unreadable instead of eternal Loading. A
                        // finished worker also disconnects, but by then the
                        // snapshot is in, so Ready is preserved.
                        if disconnected && !unreadable && current_entries.is_none() {
                            unreadable = true;
                            changed = true;
                        }
                        if changed {
                            let state = if unreadable {
                                StackEntriesState::Unreadable
                            } else if let Some(list) = current_entries.as_deref() {
                                StackEntriesState::Ready(list)
                            } else {
                                StackEntriesState::Loading
                            };
                            last_spec = build_stack_flyout_spec(
                                &label,
                                &path,
                                state,
                                &resolved_icons,
                                &mut row_ids,
                            );
                        }
                        LiveOutcome::Update(last_spec.clone())
                    }
                    LiveEvent::Click(STACK_FLYOUT_OPEN_FOLDER_ID) => {
                        open_explorer = true;
                        LiveOutcome::Close
                    }
                    LiveEvent::Click(id) => {
                        if let Some(target_path) = row_ids.path_for(id) {
                            pending_launch = Some(target_path.to_path_buf());
                        }
                        LiveOutcome::Close
                    }
                    _ => LiveOutcome::Close,
                },
            );
        }
        live_handle.detach();
        self.hover_flyout_open = false;
        self.drain_folder_snapshots();
        if open_explorer {
            open_folder_in_explorer(&path);
        } else if let Some(target) = pending_launch {
            pins::launch(target.to_string_lossy().into_owned());
        }
        self.reconcile_pointer_after_interaction();
        self.update_visuals();
    }

    /// Right-click on a folder stack icon.
    pub(crate) fn show_stack_context_menu(&mut self, index: usize) {
        let Some(visual) = self.stack_visuals.get(index) else {
            return;
        };
        let path = visual.path.clone();
        let label = visual.label.clone();
        self.hover_flyout_open = true;
        let action = win32::show_folder_stack_context_menu(
            self.hwnd,
            self.is_dark,
            &label,
            &self.settings,
            self.dock_menu_anchor(),
        );
        self.hover_flyout_open = false;
        match action {
            win32::FolderStackAction::OpenInExplorer => open_folder_in_explorer(&path),
            win32::FolderStackAction::ShowContents => {
                if let Some(current_index) = self
                    .stack_visuals
                    .iter()
                    .position(|visual| visual.path.eq_ignore_ascii_case(&path))
                {
                    self.open_stack_flyout(current_index);
                }
            }
            win32::FolderStackAction::AddFolder => self.add_custom_folder_stack(),
            win32::FolderStackAction::ManageInSettings => settings_ui::spawn_settings_window(),
            win32::FolderStackAction::RemoveFromDock => {
                let before = self.settings.stack_folders.len();
                self.settings
                    .stack_folders
                    .retain(|folder| !folder.trim().eq_ignore_ascii_case(&path));
                if self.settings.stack_folders.len() != before {
                    self.save_and_reload_settings();
                }
            }
            win32::FolderStackAction::None => {}
        }
    }

    /// Native folder picker; appends a unique folder to `stack_folders`.
    pub(crate) fn add_custom_folder_stack(&mut self) {
        let Some(folder) = crate::ui::prompt::open_folder(loc::t(loc::Key::AddStack)) else {
            return;
        };
        let folder = folder.to_string_lossy().into_owned();
        if layout::add_stack_folder(&mut self.settings.stack_folders, &folder) {
            self.save_and_reload_settings();
        }
    }

    pub(crate) fn save_and_reload_settings(&mut self) {
        if let Err(error) = self.save_settings_change(&settings::settings_path()) {
            opentaskbar_core::log::error(format!("Could not save dock settings: {error}"));
            return;
        }
        self.reload_settings_live();
        if self.reload_msg != 0 {
            unsafe { PostMessageW(HWND_BROADCAST, self.reload_msg, self.hwnd, 0) };
        }
    }

    pub(crate) fn screen_cursor(&self) -> Option<POINT> {
        let mut pt = POINT { x: 0, y: 0 };
        (unsafe { GetCursorPos(&mut pt) } != 0).then_some(pt)
    }

    pub(crate) fn hover_cursor_point(&self, mx: f32, my: f32) -> POINT {
        self.screen_cursor().unwrap_or_else(|| {
            let (x, y, _, _) = self.last_window_rect.unwrap_or((0, 0, 0, 0));
            POINT {
                x: x + (mx * self.dpi).round() as i32,
                y: y + (my * self.dpi).round() as i32,
            }
        })
    }

    pub(crate) fn widget_phys_rect(&self, id: &str) -> Option<RECT> {
        let (_, _, rects) = self.right_widget_rects_dips();
        let (_, rc) = rects.into_iter().find(|(index, _)| {
            self.widget_visuals
                .get(*index)
                .is_some_and(|widget| widget.id == id)
        })?;
        let mut win: RECT = unsafe { std::mem::zeroed() };
        unsafe {
            GetWindowRect(self.hwnd as HWND, &mut win);
        }
        let d = self.dpi;
        Some(RECT {
            left: win.left + (rc.0 * d).round() as i32,
            top: win.top + (rc.1 * d).round() as i32,
            right: win.left + (rc.2 * d).round() as i32,
            bottom: win.top + (rc.3 * d).round() as i32,
        })
    }

    pub(crate) fn arm_hover_intent(&mut self, id: &str) {
        if self.hover_intent_armed_for.as_deref() == Some(id) {
            return;
        }
        unsafe {
            SetTimer(
                self.hwnd as HWND,
                TIMER_HOVER_INTENT,
                HOVER_INTENT_MS as u32,
                None,
            );
        }
        self.hover_intent_armed_for = Some(id.to_owned());
    }

    pub(crate) fn disarm_hover_intent(&mut self) {
        if self.hover_intent_armed_for.take().is_some() {
            unsafe {
                KillTimer(self.hwnd as HWND, TIMER_HOVER_INTENT);
            }
        }
    }

    /// `WM_MOUSEMOVE` → `Enter` / `VerifyCursor` / intent arming.
    pub(crate) fn sync_widget_hover(&mut self, mx: f32, my: f32) {
        if self.settings.widget_flyout_trigger
            != opentaskbar_core::settings::WidgetFlyoutTrigger::Hover
        {
            self.disarm_hover_intent();
            self.hover_flyout_pending = None;
            return;
        }
        let now = Instant::now();
        let cursor = self.hover_cursor_point(mx, my);
        self.widget_runtime.hover.set_cursor(cursor.x, cursor.y);
        if self.hover_flyout_open {
            return;
        }
        let Some(id) = self.hovered_widget.clone() else {
            self.cancel_widget_hover();
            return;
        };
        if !widget_has_hover_flyout_ci(&id) {
            self.cancel_widget_hover();
            return;
        }
        if let Some(rect) = self.widget_phys_rect(&id) {
            self.widget_runtime.hover.set_expanded_rect(rect);
        }
        if let Some(previous) = self.widget_runtime.hover.expanded_id().map(str::to_owned)
            && previous != id
        {
            let _ = self.widget_runtime.hover.on_leave(&previous, now);
        }
        self.widget_runtime.hover.on_enter(&id, now);
        if self.widget_runtime.hover.expanded_id().is_some()
            && !self.widget_runtime.hover.is_captured()
            && !self.widget_runtime.hover.verify_cursor_stored(cursor)
        {
            self.disarm_hover_intent();
        }
        if self.widget_runtime.hover.phase() == HoverPhase::Pending {
            self.arm_hover_intent(&id);
        } else {
            self.disarm_hover_intent();
        }
    }

    /// Cancels pending intent and collapses any expanded inline widget (drag/scroll/leave paths).
    pub(crate) fn cancel_widget_hover(&mut self) {
        let hovered = self
            .hovered_widget
            .clone()
            .or_else(|| self.hover_intent_armed_for.clone());
        let expanded = self.widget_runtime.hover.expanded_id().map(str::to_owned);
        self.disarm_hover_intent();
        let now = Instant::now();
        let mut changed = false;
        if let Some(id) = hovered.as_deref() {
            changed |= self.widget_runtime.hover.on_leave(id, now) == HoverChange::Collapse;
        }
        if let Some(expanded) = expanded
            && Some(expanded.as_str()) != hovered.as_deref()
        {
            changed |= self.widget_runtime.hover.on_leave(&expanded, now) == HoverChange::Collapse;
        }
        if changed {
            self.refresh_widgets_throttled();
            self.update_visuals();
        }
    }

    /// `WM_TIMER` for the 350 ms hover intent.
    pub(crate) fn tick_widget_hover(&mut self) {
        if self.hover_flyout_open
            || self.settings.widget_flyout_trigger
                != opentaskbar_core::settings::WidgetFlyoutTrigger::Hover
        {
            self.disarm_hover_intent();
            self.hover_flyout_pending = None;
            return;
        }
        let now = Instant::now();
        if self.widget_runtime.hover.tick(now) != HoverChange::Expand {
            if self.widget_runtime.hover.phase() != HoverPhase::Pending {
                self.disarm_hover_intent();
            }
            return;
        }
        self.disarm_hover_intent();
        let Some(id) = self.widget_runtime.hover.expanded_id().map(str::to_owned) else {
            return;
        };
        if !widget_has_hover_flyout_ci(&id) {
            return;
        }
        if let (Some(rect), Some(cursor)) = (self.widget_phys_rect(&id), self.screen_cursor())
            && !self.widget_runtime.hover.verify_cursor(rect, cursor)
        {
            return;
        }
        self.hover_flyout_pending = Some(id);
    }

    /// Opens the rich flyout after hover intent, then suppresses the immediate re-open that would
    /// otherwise be caused by the pointer landing back on the card when the flyout dismisses.
    pub(crate) fn open_pending_hover_flyout(&mut self) {
        if self.hover_flyout_open {
            return;
        }
        let Some(id) = self.hover_flyout_pending.take() else {
            return;
        };
        if self.widget_runtime.hover.is_suppressed(&id, Instant::now()) {
            self.widget_runtime.hover.clear_suppression();
            return;
        }
        let (_, _, rects) = self.right_widget_rects_dips();
        let Some((_, rc)) = rects.into_iter().find(|(index, _)| {
            self.widget_visuals
                .get(*index)
                .is_some_and(|widget| widget.id == id.as_str())
        }) else {
            return;
        };
        let anchor_rect = self
            .widget_phys_rect(&id)
            .map(|r| (r.left, r.top, r.right, r.bottom));
        crate::ui::flyout::set_next_hover_anchor(anchor_rect);
        let changed = self.open_widget_flyout_at(&id, rc);
        crate::ui::flyout::set_next_hover_anchor(None);
        if changed {
            // Disk I/O + full DComp rebuild move to the idle
            // `WM_APP_SETTINGS_RELOAD` message; the mouse/timer path only posts.
            self.defer_settings_reload();
        } else {
            self.refresh_widgets_throttled();
        }
        self.finish_widget_hover_flyout(&id);
    }

    pub(crate) fn finish_widget_hover_flyout(&mut self, id: &str) {
        let now = Instant::now();
        self.disarm_hover_intent();
        if self.widget_runtime.hover.expanded_id() == Some(id) {
            let _ = self.widget_runtime.hover.on_leave(id, now);
        }
        self.widget_runtime.hover.suppress(id, now);
        self.reconcile_pointer_after_interaction();
        self.refresh_widgets_throttled();
        self.update_visuals();
    }

    /// Releases the slider-style pointer capture held while a widget is pressed.
    pub(crate) fn finish_widget_pointer_capture(&mut self) {
        let Some(id) = self.hover_capture_id.take() else {
            return;
        };
        let now = Instant::now();
        let ended = self.widget_runtime.hover.end_slider_capture(now);
        let _ = self.widget_runtime.hover.on_leave(&id, now);
        self.widget_runtime.hover.suppress(&id, now);
        self.disarm_hover_intent();
        if ended == HoverChange::Collapse {
            self.refresh_widgets_throttled();
        }
        self.update_visuals();
    }

    /// Advances and repaints running Stopwatch/Countdown/Focus dock chips even while a
    /// modal flyout is open, so the dock timer never appears frozen behind its flyout.
    /// Net Speed and System Stats chips are repainted too: their open flyout keeps
    /// sampling, so the chip behind it shows the same live values.
    pub(crate) fn tick_and_repaint_live_chips(&mut self) -> bool {
        let has_running_timer = self.widget_visuals.iter().any(|wv| {
            matches!(
                (
                    wv.id.as_str(),
                    self.widget_runtime.stopwatch_running,
                    self.widget_runtime.countdown_running,
                    self.widget_runtime.focus_running,
                ),
                ("stopwatch", true, _, _) | ("countdown", _, true, _) | ("focus", _, _, true)
            )
        });
        let has_live_chip = self
            .widget_visuals
            .iter()
            .any(|wv| matches!(wv.id.as_str(), "netspeed" | "stats"));
        if !has_running_timer && !has_live_chip {
            return false;
        }
        if has_running_timer {
            let now = Instant::now();
            let elapsed = now
                .duration_since(self.widget_runtime.last_tick)
                .as_secs_f64();
            if elapsed > 0.0 {
                self.widget_runtime.last_tick = now;
                self.widget_runtime.advance_timers(&self.settings, elapsed);
            }
        }
        let paint = self.chip_paint(&self.settings);
        let mut changed = false;
        for wv in &mut self.widget_visuals {
            if !matches!(
                wv.id.as_str(),
                "stopwatch" | "countdown" | "focus" | "netspeed" | "stats"
            ) {
                continue;
            }
            let interaction = if self.pressed_widget.as_deref() == Some(wv.id.as_str()) {
                WidgetInteraction::Pressed(self.hovered_widget_sub)
            } else if self.hovered_widget.as_deref() == Some(wv.id.as_str()) {
                WidgetInteraction::Hovered(self.hovered_widget_sub)
            } else {
                WidgetInteraction::Idle
            };
            let spec = personalize::dock_spec_for(
                &self.widget_runtime,
                wv.id.as_str(),
                &self.settings,
                self.is_dark,
            );
            changed |= paint.repaint(
                &self.dcomp,
                wv,
                &spec,
                interaction,
                &mut self.widget_key_scratch,
            );
        }
        changed
    }

    /// The dock-wide inputs of a chip repaint, read before a flyout borrows the runtime.
    pub(crate) fn chip_paint<'a>(&self, settings: &'a DockSettings) -> ChipPaint<'a> {
        ChipPaint {
            settings,
            vertical_settings: layout::is_vertical(effective_edge(settings)).then_some(settings),
            widget_h: self.size_profile().cell,
            fit: self.widget_fit_scale(),
            dpi: self.dpi,
            is_dark: self.is_dark,
            border_rgb: self
                .settings
                .widget_border_color
                .as_deref()
                .and_then(design::parse_hex_rgb),
            border_width: self.settings.widget_border_thickness.clamp(0.0, 8.0) as f32,
            chrome: dcomp::ChipChrome::for_dock(&self.settings),
        }
    }
}

/// What repainting one dock chip needs besides its spec and interaction state.
pub(crate) struct ChipPaint<'a> {
    settings: &'a DockSettings,
    vertical_settings: Option<&'a DockSettings>,
    widget_h: f32,
    fit: f32,
    dpi: f32,
    is_dark: bool,
    border_rgb: Option<design::Rgb>,
    border_width: f32,
    chrome: dcomp::ChipChrome,
}

#[test]
fn vertical_chip_repaints_use_the_cell_width_and_widget_extent() {
    let settings = DockSettings::default();
    let mut paint = ChipPaint {
        settings: &settings,
        vertical_settings: Some(&settings),
        widget_h: 40.0,
        fit: 0.8,
        dpi: 1.5,
        is_dark: false,
        border_rgb: None,
        border_width: 0.0,
        chrome: dcomp::ChipChrome::for_dock(&settings),
    };
    assert_eq!(paint.surface_size(60.0), (40.0, 60.0));
    paint.vertical_settings = None;
    assert_eq!(paint.surface_size(60.0), (60.0, 40.0));
}

#[cfg(test)]
#[path = "widget_perf_tests.rs"]
mod widget_perf_tests;

impl ChipPaint<'_> {
    fn surface_size(&self, extent: f32) -> (f32, f32) {
        if self.vertical_settings.is_some() {
            (self.widget_h, extent)
        } else {
            (extent, self.widget_h)
        }
    }

    /// Repaints `wv` from `spec` when its surface key changed; true when it did.
    pub(crate) fn repaint(
        &self,
        engine: &DcompEngine,
        wv: &mut WidgetVisual,
        spec: &dcomp::WidgetChipSpec,
        interaction: WidgetInteraction,
        key: &mut String,
    ) -> bool {
        let (width, height) = self.surface_size(wv.width_dips);
        let vertical = self.vertical_settings.is_some();
        // A live stream draws its own moving backdrop instead of a card.
        let glass = personalize::chip_glass(wv.id.as_str(), self.settings)
            .filter(|_| spec.dock_live_ambient(vertical).is_none());
        let is_dark = glass.map_or(self.is_dark, |glass| glass.is_dark(self.is_dark));
        let skin = dcomp::ChipSkin {
            chrome: self.chrome,
            glass,
        };
        // Instance chips such as `currency:EUR-TRY` draw with their widget's icon.
        let cell_id = self
            .vertical_settings
            .map(|_| widgets::canonical_widget_id(wv.id.as_str()));
        if let Some(id) = cell_id {
            dcomp::write_vertical_surface_key(
                key,
                id,
                spec,
                (width, height),
                is_dark,
                (self.border_rgb, self.border_width),
                interaction,
                self.chrome,
            );
        } else {
            spec.write_dock_surface_key(
                key,
                (width, height),
                is_dark,
                (self.border_rgb, self.border_width),
                interaction,
                self.chrome,
            );
        }
        if let Some(glass) = glass {
            use std::fmt::Write as _;
            let _ = write!(key, "|gl={:?}@{}", glass.rgb, glass.opacity);
        }
        let awake_crossfade = wv.awake_anim.as_ref().map(AwakeChipTransition::crossfade);
        let wireless_motion = wv
            .wireless_anim
            .as_ref()
            .map(WirelessChipTransition::paint_state);
        if let Some(cf) = &awake_crossfade {
            use std::fmt::Write as _;
            let _ = write!(
                key,
                "|aw={:?}:{}>{:?}:{}@{}",
                cf.from.mood,
                cf.from.text,
                cf.to.mood,
                cf.to.text,
                (cf.progress.clamp(0.0, 1.0) * 100.0).round() as u32
            );
        }
        let power_mode_transition = wv
            .power_mode_anim
            .as_ref()
            .map(PowerModeChipAnim::transition);
        if let Some(tr) = &power_mode_transition {
            use std::fmt::Write as _;
            let _ = write!(
                key,
                "|pm={}>{}:n={}@{}",
                tr.from_label,
                tr.to_label,
                (tr.needle_ratio.clamp(0.0, 1.0) * 200.0).round() as u32,
                (tr.progress.clamp(0.0, 1.0) * 100.0).round() as u32
            );
        }
        if let Some(wm) = &wireless_motion {
            use std::fmt::Write as _;
            let _ = write!(
                key,
                "|wb=s{}|sh{:?}|r{}:{}:{}:{}:{}:{}",
                (wm.switch_alpha * 100.0).round() as u32,
                wm.charge_sheen.map(|v| (v * 100.0).round() as u32),
                (wm.ratios[0] * 100.0).round() as u32,
                (wm.ratios[1] * 100.0).round() as u32,
                (wm.ratios[2] * 100.0).round() as u32,
                (wm.ratios[3] * 100.0).round() as u32,
                (wm.ratios[4] * 100.0).round() as u32,
                (wm.ratios[5] * 100.0).round() as u32,
            );
        }
        let clock_hand_lag = if cell_id.is_none() && wv.clock_hand.active() {
            use std::fmt::Write as _;
            let _ = write!(key, "|ch={}", wv.clock_hand.step());
            Some(wv.clock_hand.lag_degrees())
        } else {
            None
        };
        if *key == wv.last_key {
            dcomp::counters::record(dcomp::counters::Counter::SurfaceReused);
            return false;
        }
        let slot = &mut wv.surface;
        let result = if let (Some(settings), Some(id)) = (self.vertical_settings, cell_id) {
            engine.paint_vertical_widget_chip_surface(
                id,
                spec,
                settings,
                width,
                height,
                self.dpi,
                is_dark,
                interaction,
                self.border_rgb,
                self.border_width,
                skin,
                |engine, w, h, paint| dcomp::OwnedSurface::draw_into(slot, engine, w, h, paint),
            )
        } else {
            let paint_data = match (
                awake_crossfade,
                power_mode_transition,
                wireless_motion,
                clock_hand_lag,
            ) {
                (Some(cf), _, _, _) => dcomp::ChipPaintData::AwakeTransition(cf),
                (_, Some(tr), _, _) => dcomp::ChipPaintData::PowerModeTransition(tr),
                (_, _, Some(wm), _) => dcomp::ChipPaintData::WirelessMotion(wm),
                (_, _, _, Some(lag_degrees)) => dcomp::ChipPaintData::ClockHand { lag_degrees },
                (None, None, None, None) => dcomp::ChipPaintData::Live,
            };
            engine.paint_widget_chip_surface(
                spec,
                width / self.fit,
                height / self.fit,
                self.dpi * self.fit,
                is_dark,
                interaction,
                self.border_rgb,
                self.border_width,
                skin,
                &paint_data,
                |engine, w, h, paint| dcomp::OwnedSurface::draw_into(slot, engine, w, h, paint),
            )
        };
        let replaced = match result {
            Ok(replaced) => replaced,
            Err(error) => {
                dcomp::log_graphics_error(
                    "Widget chip repaint failed",
                    format_args!("(id={}, {width:.1}x{height:.1}): {error}", wv.id),
                );
                return false;
            }
        };
        if replaced && let Some(owned) = wv.surface.as_ref() {
            wv.node.set_content(Some(owned.surface()));
        }
        wv.last_key.clone_from(key);
        true
    }
}

/// Computes a shell glyph's physical pixel origin inside its button box.
///
/// Snaps to whole device pixels whenever the glyph is unscaled and stationary
/// along that axis so the compositor's linear sampler stays 1:1 with no
/// half-pixel blur.
pub(crate) fn shell_glyph_origin_px(
    box_pos_px: f32,
    box_sz_px: f32,
    drawn_px: f32,
    shift_px: f32,
    scale: f32,
) -> f32 {
    let pos = box_pos_px + (box_sz_px - drawn_px) * 0.5 + shift_px;
    if (scale - 1.0).abs() < 1e-4 && shift_px.abs() < 1e-4 {
        pos.round()
    } else {
        pos
    }
}

/// Device-pixel rectangle `(x, y, width, height)` an icon is composed at.
///
/// A resting icon covers whole pixels: the compositor samples linearly, so a
/// fractional origin smears every edge over two pixels and a surface that
/// matches the drawn size would still not be shown 1:1. Moving icons keep their
/// sub-pixel path, and one that has vanished keeps its size.
///
/// "Resting" is decided per icon: `node` wanted the same rectangle in the previous
/// frame, or the whole dock is parked. One hovered icon therefore never nudges its
/// neighbours between snapped and sub-pixel positions. Returns the rectangle and
/// whether the icon rests.
pub(crate) fn settle_icon_rect_px(
    node: &VisualNode,
    rect: DipRect,
    dock_at_rest: bool,
    angle_degrees: f32,
) -> (DipRect, bool) {
    let held = node.state.holds_rect([rect.0, rect.1, rect.2, rect.3]);
    let still = (held || dock_at_rest) && angle_degrees == 0.0;
    (icon_rect_px(rect, still), still)
}

/// Whole-pixel form of `rect` while `still`; see [`settle_icon_rect_px`].
pub(crate) fn icon_rect_px(rect: DipRect, still: bool) -> DipRect {
    let (x, y, width, height) = rect;
    if !still || width < 1.0 || height < 1.0 {
        return rect;
    }
    let (whole_width, whole_height) = (width.round(), height.round());
    (
        (x + (width - whole_width) * 0.5).round(),
        (y + (height - whole_height) * 0.5).round(),
        whole_width,
        whole_height,
    )
}

// ---- Dock tooltip popup ----------------------------------------------------

/// Screen-space placement metrics for the tooltip popup; the pill's own
/// metrics live in `dcomp::glass` so both renderers stay identical.
const TOOLTIP_GAP_DIPS: f32 = 8.0;
const TOOLTIP_WORK_MARGIN_DIPS: f32 = 6.0;

/// Where a tooltip points, in screen pixels.
#[derive(Clone, Copy)]
enum TooltipAnchor {
    /// Horizontal dock: centered on the item above the pill (below it when the
    /// work area has no room above, e.g. a top dock).
    Horizontal {
        center_x_px: i32,
        /// Bottom edge of the tooltip: the lifted icon's top edge.
        bottom_px: i32,
        pill_bottom_px: i32,
    },
    /// Side dock: beside the pill, vertically centered on the item.
    Vertical {
        center_y_px: i32,
        pill_left_px: i32,
        pill_right_px: i32,
        to_right: bool,
    },
}

struct TooltipRequest<'a> {
    text: &'a str,
    dpi: f32,
    is_dark: bool,
    border_rgb: design::Rgb,
    border_width_dips: f32,
    anchor: TooltipAnchor,
}

/// Everything that changes the pill's pixels; equal keys skip the redraw.
#[derive(PartialEq)]
struct TooltipRenderKey {
    text: String,
    dpi_centi: u32,
    is_dark: bool,
    border_rgb: design::Rgb,
    border_width_centi: u32,
}

impl TooltipRenderKey {
    fn new(req: &TooltipRequest<'_>) -> Self {
        Self {
            text: req.text.to_owned(),
            dpi_centi: (req.dpi.max(0.5) * 100.0).round() as u32,
            is_dark: req.is_dark,
            border_rgb: req.border_rgb,
            border_width_centi: (req.border_width_dips * 100.0).round() as u32,
        }
    }
}

/// One non-activating layered tooltip window per UI thread.
///
/// The tooltip used to be a DirectComposition child of the dock window, so it
/// was clipped to the dock window's width: a side dock's window is only the
/// shelf width (~72 DIP) wide, which made long labels unreadable. The popup is
/// positioned against the monitor work area instead. It is cached in a
/// thread-local because `DockState` owns no tooltip-window field; only one
/// tooltip can be visible at a time, so every dock on the thread shares it.
struct TooltipPopup {
    hwnd: HWND,
    /// Dock window currently driving the tooltip; another dock's frame must
    /// not hide it (only the owner, or a destroyed owner, may).
    owner: usize,
    rendered: Option<TooltipRenderKey>,
    size_px: (i32, i32),
    origin_px: (i32, i32),
    visible: bool,
}

enum TooltipSlot {
    Uninitialized,
    /// Window creation failed once; never retried or logged again.
    Unavailable,
    Ready(TooltipPopup),
}

thread_local! {
    static TOOLTIP_POPUP: std::cell::RefCell<TooltipSlot> =
        const { std::cell::RefCell::new(TooltipSlot::Uninitialized) };
}

impl TooltipPopup {
    /// Runs `f` on this thread's tooltip popup, creating the window on first use.
    fn with<R>(f: impl FnOnce(&mut Self) -> R) -> Option<R> {
        TOOLTIP_POPUP.with(|slot| {
            let mut slot = slot.try_borrow_mut().ok()?;
            if let TooltipSlot::Uninitialized = &*slot {
                *slot = if let Some(popup) = Self::create() {
                    TooltipSlot::Ready(popup)
                } else {
                    opentaskbar_core::log::warn("Dock tooltip window could not be created");
                    TooltipSlot::Unavailable
                };
            }
            match &mut *slot {
                TooltipSlot::Ready(popup) => Some(f(popup)),
                _ => None,
            }
        })
    }

    /// Hides the popup without creating the window on a dock that never showed
    /// a tooltip. A frame from another dock leaves a live owner's tooltip alone;
    /// a destroyed owner (dock rebuild) always releases it.
    fn hide_shared(owner: usize) {
        TOOLTIP_POPUP.with(|slot| {
            if let Ok(mut slot) = slot.try_borrow_mut()
                && let TooltipSlot::Ready(popup) = &mut *slot
                // SAFETY: `IsWindow` accepts any HWND value, including a stale one.
                && (popup.owner == owner || unsafe { IsWindow(popup.owner as HWND) } == 0)
            {
                popup.hide();
            }
        });
    }

    fn create() -> Option<Self> {
        let hinstance = unsafe { GetModuleHandleW(std::ptr::null()) };
        opentaskbar_ui::host::register_popup_class(
            "OpenTaskBarDockTooltip",
            tooltip_wnd_proc,
            hinstance,
            0,
        );
        let class_name = opentaskbar_core::wide("OpenTaskBarDockTooltip");
        let title = opentaskbar_core::wide("");
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW
                    | WS_EX_TOPMOST
                    | WS_EX_NOACTIVATE
                    | WS_EX_LAYERED
                    | WS_EX_TRANSPARENT,
                class_name.as_ptr(),
                title.as_ptr(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                hinstance,
                std::ptr::null(),
            )
        };
        if hwnd.is_null() {
            return None;
        }
        Some(Self {
            hwnd,
            owner: 0,
            rendered: None,
            size_px: (0, 0),
            origin_px: (i32::MIN, i32::MIN),
            visible: false,
        })
    }

    /// Shows `req`; `None` when it cannot be rendered or presented this frame.
    fn show(&mut self, owner: usize, dcomp: &DcompEngine, req: &TooltipRequest<'_>) -> Option<()> {
        self.owner = owner;
        let key = TooltipRenderKey::new(req);
        if self.rendered.as_ref() != Some(&key) {
            if let Some(size_px) = self.render(dcomp, req) {
                self.size_px = size_px;
                self.rendered = Some(key);
                // The window was resized: reposition even when the anchor is unchanged.
                self.origin_px = (i32::MIN, i32::MIN);
            } else {
                self.hide();
                return None;
            }
        }
        let origin = self.origin(req);
        if !self.visible || origin != self.origin_px {
            unsafe {
                SetWindowPos(
                    self.hwnd,
                    HWND_TOPMOST,
                    origin.0,
                    origin.1,
                    self.size_px.0,
                    self.size_px.1,
                    SWP_NOACTIVATE,
                );
            }
            self.origin_px = origin;
        }
        if !self.visible {
            unsafe {
                ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            }
            self.visible = true;
        }
        Some(())
    }

    fn hide(&mut self) {
        if self.visible {
            unsafe {
                ShowWindow(self.hwnd, SW_HIDE);
            }
            self.visible = false;
        }
        // The next show must repaint: the theme may have changed while hidden.
        self.rendered = None;
    }

    /// Draws the pill into an offscreen BGRA buffer and uploads it to the
    /// layered window. The buffer is as wide as the widest possible pill; only
    /// the measured pill width is presented.
    fn render(&mut self, dcomp: &DcompEngine, req: &TooltipRequest<'_>) -> Option<(i32, i32)> {
        let dpi = req.dpi.max(0.5);
        let max_w_px = (dcomp::TOOLTIP_MAX_W_DIPS * dpi).ceil() as i32;
        // DirectWrite metrics from the dock's tooltip format keep the popup and
        // the in-window surface exactly the same height.
        let h_px = dcomp::surface_px(dcomp.tooltip_height_dips(req.text)?, dpi) as i32;
        let pad = dcomp::TOOLTIP_TEXT_PAD_DIPS * dpi;
        let pal = design::active_palette_with_border(req.is_dark, Some(req.border_rgb));
        let bg = color_rgba(pal.surface.0, pal.surface.1, pal.surface.2, 0.96);
        let border = color_rgba(pal.border_rgb.0, pal.border_rgb.1, pal.border_rgb.2, 0.90);
        let ink = color_rgba(
            pal.text_primary.0,
            pal.text_primary.1,
            pal.text_primary.2,
            1.0,
        );
        let border_w = (req.border_width_dips * dpi).max(0.0);
        let text = req.text;
        let mut width_px = 0;
        let pixels = design::d2d::render_offscreen_d2d(max_w_px, h_px, |dc, _, _| {
            dc.clear(color_rgba(0, 0, 0, 0.0));
            let text_w = dc.measure_text_width(text, 12.0 * dpi, DWRITE_FONT_WEIGHT_MEDIUM, false);
            let w = (text_w + pad * 2.0)
                .clamp(dcomp::TOOLTIP_MIN_W_DIPS * dpi, max_w_px as f32)
                .ceil();
            width_px = w as i32;
            let radius = dcomp::TOOLTIP_RADIUS_DIPS * dpi;
            dc.fill_rrect(0.0, 0.0, w, h_px as f32, radius, bg);
            if border_w > 0.0 {
                dc.stroke_rrect(0.0, 0.0, w, h_px as f32, radius, border, border_w);
            }
            dc.draw_text(
                text,
                design::d2d::d2d_rect(pad, 0.0, w - pad, h_px as f32),
                12.0 * dpi,
                DWRITE_FONT_WEIGHT_MEDIUM,
                design::d2d::TextAlign::Start,
                ink,
                false,
            );
        })?;
        self.present(&pixels, width_px, h_px, max_w_px)?;
        Some((width_px, h_px))
    }

    fn present(
        &self,
        pixels: &[u8],
        width_px: i32,
        height_px: i32,
        buffer_w_px: i32,
    ) -> Option<()> {
        let w = buffer_w_px.max(1);
        let h = height_px.max(1);
        let expected = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
        if width_px <= 0 || pixels.len() < expected {
            return None;
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..unsafe { std::mem::zeroed() }
            },
            ..unsafe { std::mem::zeroed() }
        };
        unsafe {
            let dc = CreateCompatibleDC(std::ptr::null_mut());
            if dc.is_null() {
                return None;
            }
            let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
            let bmp =
                CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
            if bmp.is_null() || bits.is_null() {
                if !bmp.is_null() {
                    DeleteObject(bmp as _);
                }
                DeleteDC(dc);
                return None;
            }
            let old = SelectObject(dc, bmp as _);
            // SAFETY: the DIB holds `expected` writable BGRA bytes and the
            // renderer returned at least that many.
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits.cast::<u8>(), expected);
            let size = SIZE {
                cx: width_px,
                cy: height_px,
            };
            let src = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let ok = UpdateLayeredWindow(
                self.hwnd,
                std::ptr::null_mut(),
                std::ptr::null(),
                &size,
                dc,
                &src,
                0,
                &blend,
                ULW_ALPHA,
            ) != 0;
            SelectObject(dc, old);
            DeleteObject(bmp as _);
            DeleteDC(dc);
            ok.then_some(())
        }
    }

    /// Clamps the pill to the monitor work area: above (or below) the dock for
    /// horizontal edges, beside it for side docks.
    fn origin(&self, req: &TooltipRequest<'_>) -> (i32, i32) {
        let dpi = req.dpi.max(0.5);
        let (w, h) = self.size_px;
        let margin = (TOOLTIP_WORK_MARGIN_DIPS * dpi).round() as i32;
        let gap = (TOOLTIP_GAP_DIPS * dpi).round() as i32;
        match req.anchor {
            TooltipAnchor::Horizontal {
                center_x_px,
                bottom_px,
                pill_bottom_px,
            } => {
                let (work, _) = crate::ui::flyout::monitor_work_area_at(center_x_px, bottom_px);
                let x = (center_x_px - w / 2).clamp(
                    work.left + margin,
                    (work.right - w - margin).max(work.left + margin),
                );
                let mut y = bottom_px - h;
                if y < work.top + margin {
                    y = pill_bottom_px + gap;
                }
                let y = y.clamp(
                    work.top + margin,
                    (work.bottom - h - margin).max(work.top + margin),
                );
                (x, y)
            }
            TooltipAnchor::Vertical {
                center_y_px,
                pill_left_px,
                pill_right_px,
                to_right,
            } => {
                let (work, _) = crate::ui::flyout::monitor_work_area_at(pill_left_px, center_y_px);
                let near = if to_right {
                    pill_right_px + gap
                } else {
                    pill_left_px - gap - w
                };
                let x = near.clamp(
                    work.left + margin,
                    (work.right - w - margin).max(work.left + margin),
                );
                let y = (center_y_px - h / 2).clamp(
                    work.top + margin,
                    (work.bottom - h - margin).max(work.top + margin),
                );
                (x, y)
            }
        }
    }
}

impl Drop for TooltipPopup {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.hwnd);
        }
    }
}

/// Hides the dock tooltip popup when its owning dock window is destroyed or
/// hidden natively. Frames from other docks leave a live owner's tooltip alone.
pub(crate) fn hide_dock_tooltip(owner: usize) {
    TooltipPopup::hide_shared(owner);
}

unsafe extern "system" fn tooltip_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        // The tooltip is a passive overlay: every click belongs to the dock below it.
        WM_NCHITTEST => HTTRANSPARENT as LRESULT,
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
