#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
#![allow(clippy::cast_lossless, clippy::map_unwrap_or)]
use crate::dock::dynamic_island::suspension::{TimedState, discard_suspended_overlays};
use crate::dock::dynamic_island::*;

fn compact_slide_needed(unified: bool, distance: usize, from: f32, to: f32) -> bool {
    !unified && distance <= 1 && from != to
}

fn clear_detail(detail: &mut Option<(Instant, i32)>) -> bool {
    detail.take().is_some()
}

#[test]
fn interrupted_detail_resets_once_and_only_visible_pages_slide() {
    let mut detail = Some((Instant::now(), 1));
    assert!(clear_detail(&mut detail));
    assert!(detail.is_none());
    assert!(!clear_detail(&mut detail));
    assert!(!compact_slide_needed(true, 1, 0.0, -320.0));
    assert!(compact_slide_needed(false, 1, 0.0, -320.0));
    assert!(compact_slide_needed(false, 0, -15.0, 0.0));
}

impl DynamicIslandWindow {
    /// `true` while the visible page needs a 1 s refresh.
    pub(crate) fn needs_fast_tick(&mut self) -> bool {
        if !self.is_visible || self.flyout_open || is_modal_flyout_active() {
            return false;
        }
        if self.current_presentation() != Presentation::Full {
            return false;
        }
        let Some(group) = self.groups.get(self.current_page) else {
            return false;
        };
        let mut runtime = self.runtime;
        group.iter().any(|idx| {
            let Some(id) = self.page_ids.get(*idx) else {
                return false;
            };
            let spec = self.island_chip_spec(id);
            (matches!(spec, WidgetChipSpec::Media { .. }) && runtime.get().is_media_playing())
                || chip_is_time_sensitive(&spec, &self.settings)
        }) || self.copied_clip.is_some()
    }

    pub(crate) fn update_fast_tick(&mut self) {
        if self.suspended {
            return;
        }
        self.update_waveform_timer();
        let wanted = self.needs_fast_tick();
        if wanted == self.fast_tick {
            return;
        }
        self.fast_tick = wanted;
        unsafe {
            if wanted {
                SetTimer(self.hwnd as HWND, TIMER_WIDGETS, 1000, None);
            } else {
                KillTimer(self.hwnd as HWND, TIMER_WIDGETS);
            }
        }
    }

    pub(crate) fn anim_interval_ms(&self) -> u32 {
        if !effective_animations_enabled(self.settings.animations_enabled, self.settings.focus_mode)
        {
            return 0;
        }
        let hz = self.refresh_hz.max(15);
        let capped = crate::dock::target_fps_for_hz(&self.settings, hz);
        let fps = if capped == 0 { hz } else { capped };
        (1000 / fps.max(15)).max(4)
    }

    pub(crate) fn apply_hide_offset(&mut self) {
        let dpi = self.dpi();
        let (ox, oy) = self.origin_dips();
        let offset_y = -(self.hide_progress * self.hide_slide_px()).round();
        self.dcomp.set_root_offset_x((ox * dpi).round());
        self.dcomp.set_root_offset_y((oy * dpi).round() + offset_y);
        if self.morph_anim.is_none() {
            let scale = 1.0 - 0.14 * self.hide_progress;
            let alpha = (1.0 - self.hide_progress * 1.15).clamp(0.0, 1.0);
            self.apply_capsule_transform(scale, scale, alpha, Instant::now());
        } else {
            let (sx, sy, alpha) = super::morph_pose_peek(self.morph_anim, Instant::now());
            self.sync_glass_morph(sx, sy, alpha);
        }
        // The accessible children are separate HWNDs and cannot follow the
        // DirectComposition slide, so they hide while the capsule animates.
        self.accessible.set_shown(self.hide_progress <= 0.001);
        self.dcomp.commit_if_dirty();
    }

    pub(crate) fn step_hide_animation(&mut self) {
        let now = Instant::now();
        let dt = self
            .hide_last_tick
            .map_or(1.0 / 60.0, |prev| now.duration_since(prev).as_secs_f32())
            .clamp(0.001, 0.05);
        let dt = if dt.is_finite() { dt } else { 1.0 / 60.0 };
        self.hide_last_tick = Some(now);
        let target = if self.target_hidden { 1.0 } else { 0.0 };
        let k = 1.0 - (-18.0 * dt).exp();
        let diff = target - self.hide_progress;
        if diff.abs() <= 0.005
            || !effective_animations_enabled(
                self.settings.animations_enabled,
                self.settings.focus_mode,
            )
        {
            self.hide_progress = target;
            self.hide_last_tick = None;
            self.apply_hide_offset();
            unsafe {
                KillTimer(self.hwnd as HWND, TIMER_HIDE_ANIM);
            }
            if self.target_hidden && self.is_visible {
                unsafe {
                    ShowWindow(self.hwnd as HWND, SW_HIDE);
                }
                self.is_visible = false;
                self.update_fast_tick();
                // Fully hidden: drop the cached page/chrome/detail surfaces until
                // the next reveal re-renders them (`show_window`).
                self.release_hidden_surfaces();
            }
        } else {
            self.hide_progress = (self.hide_progress + diff * k).clamp(0.0, 1.0);
            self.apply_hide_offset();
        }
    }

    pub(crate) fn set_current_page(&mut self, index: usize, animate: bool) {
        if self.groups.is_empty() {
            return;
        }
        let target = index.min(self.groups.len() - 1);
        // Capture the previous page and visual drag offset before relayout may
        // change the viewport width (Paged mode with differing adjacent widths).
        let prev_page = self.current_page;
        let prev_vp_px = self.viewport_width_px();
        let prev_slide_offset = self.slide_offset_px;
        self.current_page = target;
        self.focus_slot = 0;
        self.detail_scroll_offset = 0.0;
        self.island.page_index = self.current_page;
        self.hovered_chip = None;
        self.hovered_widget_sub = None;
        self.hovered_action = None;
        self.maximize_keyboard_focus = false;
        self.pressed_action = None;
        self.relayout();
        self.position_window();
        let new_vp_px = self.viewport_width_px();
        let from_px = rebase_slide_offset(prev_slide_offset, prev_page, prev_vp_px, new_vp_px);
        let target_offset = -(target as f32) * new_vp_px;
        if animate
            && compact_slide_needed(
                self.unified_detail_expanded(),
                prev_page.abs_diff(target),
                from_px,
                target_offset,
            )
            && effective_animations_enabled(
                self.settings.animations_enabled,
                self.settings.focus_mode,
            )
        {
            self.slide_offset_px = from_px;
            self.slide_anim = Some(SlideAnim {
                from_px,
                to_px: target_offset,
                start: Instant::now(),
            });
            let interval_ms = self.anim_interval_ms();
            if unsafe { SetTimer(self.hwnd as HWND, TIMER_ANIM, interval_ms, None) } == 0 {
                self.slide_anim = None;
                self.slide_offset_px = target_offset;
            }
        } else {
            self.slide_anim = None;
            unsafe {
                KillTimer(self.hwnd as HWND, TIMER_ANIM);
            }
            self.slide_offset_px = target_offset;
        }
        // Expanded paging swaps the detail surface instantly (the slide anim
        // only moves the hidden compact page nodes); give the detail card
        // its own directional slide/fade instead.
        if self.island.expanded && target != prev_page {
            self.start_detail_transition((target as i32 - prev_page as i32).signum());
        }
        self.render_all();
        self.update_fast_tick();
    }

    pub(crate) fn move_page(&mut self, delta: isize) {
        if self.groups.len() <= 1 {
            return;
        }
        let target = (self.current_page as isize + delta).clamp(0, (self.groups.len() - 1) as isize)
            as usize;
        if target != self.current_page {
            self.set_current_page(target, true);
        }
    }

    /// Horizontal wheel / `Shift`+wheel paging (one page per gesture burst).
    pub(crate) fn wheel_page(&mut self, direction: isize) {
        let now = Instant::now();
        if self
            .last_wheel_page
            .is_some_and(|last| now.duration_since(last) < WHEEL_PAGE_DEBOUNCE)
        {
            return;
        }
        self.last_wheel_page = Some(now);
        self.move_page(direction);
    }

    pub(crate) fn step_slide_animation(&mut self) {
        let Some(anim) = &self.slide_anim else {
            unsafe {
                KillTimer(self.hwnd as HWND, TIMER_ANIM);
            }
            return;
        };
        let t = if effective_animations_enabled(
            self.settings.animations_enabled,
            self.settings.focus_mode,
        ) {
            anim.start.elapsed().as_secs_f32() / SLIDE_DURATION_SECS
        } else {
            1.0
        };
        if t >= 1.0 {
            self.slide_offset_px = anim.to_px;
            self.slide_anim = None;
            unsafe {
                KillTimer(self.hwnd as HWND, TIMER_ANIM);
            }
            // Settled: restore the Strip dividers and redraw the now-current page.
            self.render_all();
        } else {
            let e = cubic_ease_out(t);
            self.slide_offset_px = anim.from_px + (anim.to_px - anim.from_px) * e;
            self.update_page_positions_only();
        }
    }

    /// In-place expand/collapse: the window grows from 50 to 246 DIP and shows the
    /// live detail card of the current widget.
    pub(crate) fn start_entrance(&mut self) {
        self.entrance_center = 0.5 * self.capsule_width() * self.dpi();
        let animate = self.is_visible
            && !self.suspended
            && effective_animations_enabled(
                self.settings.animations_enabled,
                self.settings.focus_mode,
            )
            && !is_modal_flyout_active();
        self.entrance = animate.then(Instant::now);
        if animate {
            self.arm_transition_timer();
        }
        self.step_transition();
    }
    pub(crate) fn step_entrance(&mut self, now: Instant) {
        let t = self.entrance.map_or(1.0, |start| {
            (now.saturating_duration_since(start).as_secs_f32() * 1000.0 / ISLAND_ANIM_MS as f32)
                .clamp(0.0, 1.0)
        });
        let t = if effective_animations_enabled(
            self.settings.animations_enabled,
            self.settings.focus_mode,
        ) {
            t
        } else {
            1.0
        };
        let a = cubic_ease_out(t);
        let scale = 0.94 + 0.06 * a;
        self.entrance_node
            .set_transform(scale, scale, (1.0 - scale) * self.entrance_center, 0.0);
        self.entrance_node.set_opacity(a);
        if t >= 1.0 {
            self.entrance = None;
        }
    }

    /// Returns the single mutually exclusive view mode of this host window.
    pub(crate) fn view_mode(&self) -> IslandViewMode {
        derive_view_mode(
            self.current_presentation(),
            self.island.expanded,
            self.maximized,
        )
    }

    /// Toggles the functional Maximized state inside the unified host using the
    /// core `opentaskbar_ui::motion` spring engine. Entering Maximized expands
    /// the host first when it is currently Compact.
    pub(crate) fn set_maximized(&mut self, maximized: bool) {
        if maximized && matches!(self.view_mode(), IslandViewMode::Minimized) {
            return;
        }
        if maximized && matches!(self.view_mode(), IslandViewMode::Compact) {
            self.set_expanded(true);
        }
        if self.maximized == maximized {
            return;
        }
        self.maximized = maximized;
        self.detail_scroll_offset = 0.0;
        let target = if maximized { 1.0 } else { 0.0 };
        let enabled = effective_animations_enabled(
            self.settings.animations_enabled,
            self.settings.focus_mode,
        );
        self.maximize_motion.aim(target, enabled);
        if self.maximize_motion.active {
            self.maximize_last_tick = Some(Instant::now());
            self.arm_transition_timer();
        } else {
            self.maximize_last_tick = None;
        }
        self.detail_key.clear();
        self.chrome_key.clear();
        self.relayout();
        self.position_window();
        self.render_all();
        self.update_fast_tick();
    }

    pub(crate) fn set_expanded(&mut self, expanded: bool) {
        if !self.island.set_expanded(expanded) {
            return;
        }
        if expanded {
            self.expanded_focus_id = self.current_widget_id().map(str::to_owned);
            self.detail_scroll_offset = 0.0;
        } else {
            self.maximized = false;
            self.maximize_motion.jump(0.0);
            self.maximize_last_tick = None;
            clear_detail(&mut self.detail_transition);
            self.close_clock_notes_drawer();
            self.restore_expanded_focus();
        }
        self.hovered_action = None;
        self.maximize_keyboard_focus = false;
        self.pressed_action = None;
        if let Some(tooltip) = self.chip_tooltip.as_mut() {
            tooltip.hide();
        }
        self.detail_key.clear();
        self.chrome_key.clear();
        self.apply_glass_config();
        self.relayout();
        self.position_window();
        self.render_all();
        self.start_morph_animation(expanded);
        self.update_fast_tick();
        self.retune_visibility_timer();
        self.start_entrance();
    }

    pub(crate) fn restore_expanded_focus(&mut self) {
        self.detail_scroll_offset = 0.0;
        self.hovered_chip = None;
        self.hovered_widget_sub = None;
        if let Some(widget_id) = self.expanded_focus_id.take()
            && let Some((page, slot)) =
                widget_focus_position(&self.page_ids, &self.groups, &widget_id)
        {
            self.current_page = page;
            self.focus_slot = slot;
            self.island.page_index = self.current_page;
        }
    }

    pub(crate) fn tick(&mut self) {
        if !self.settings.dynamic_island_enable || is_modal_flyout_active() {
            return;
        }
        if !self.is_visible || self.flyout_open {
            self.update_fast_tick();
            return;
        }
        if !self.is_dragging && self.slide_anim.is_none() && self.relayout() {
            self.position_window();
        }
        if self.idle_mode == DynamicIslandIdleMode::Minimal
            && self.refresh_minimal_text()
            && self.current_presentation() == Presentation::Minimal
        {
            self.position_window();
        }
        self.render_all();
        self.update_fast_tick();
    }

    /// Own 1 s timer for time-sensitive pages: advances the shared runtime (cheap:
    /// sensor polls are gated inside) and redraws only what changed.
    pub(crate) fn fast_tick(&mut self) {
        if is_modal_flyout_active() {
            return;
        }
        if !self.is_visible || self.flyout_open {
            self.update_fast_tick();
            return;
        }
        self.runtime.get().tick(&self.settings);
        self.tick();
    }

    pub(crate) fn fullscreen_on_monitor(&mut self) -> bool {
        let now = Instant::now();
        if self
            .last_fullscreen_scan
            .is_none_or(|last| now.duration_since(last) >= FULLSCREEN_SCAN_INTERVAL)
        {
            // Shares the docks' single-pass z-order walk instead of running its own.
            self.fullscreen_cached =
                win32::is_any_fullscreen_on_monitor_cached(&self.monitor, false);
            self.last_fullscreen_scan = Some(now);
        }
        self.fullscreen_cached
    }

    pub(crate) fn pause_modal_timers(&mut self) {
        if self.modal_paused {
            return;
        }
        self.modal_paused = true;
        self.paused_overlay_ms = self.overlay_deadline.take().map(|end| {
            end.saturating_duration_since(Instant::now())
                .as_millis()
                .clamp(1, u32::MAX as u128) as u32
        });
        self.settle_timed_state();
    }

    /// Stops the timer-driven work and brings it to its resting state: no timer flag claims
    /// a live timer and no animation is left half applied.
    fn settle_timed_state(&mut self) {
        for id in PAUSABLE_TIMERS {
            unsafe {
                KillTimer(self.hwnd as HWND, id);
            }
        }
        self.atmosphere.reset_clock();
        self.maximize_motion
            .jump(if self.maximized { 1.0 } else { 0.0 });
        self.maximize_last_tick = None;
        let reset_capsule = TimedState {
            fast_tick: &mut self.fast_tick,
            waveform_timer: &mut self.waveform_timer,
            atmosphere_timer: &mut self.atmosphere_timer,
            hide_last_tick: &mut self.hide_last_tick,
            slide_anim: &mut self.slide_anim,
            slide_offset_px: &mut self.slide_offset_px,
            entrance: &mut self.entrance,
            detail_transition: &mut self.detail_transition,
            morph_anim: &mut self.morph_anim,
        }
        .settle();
        if reset_capsule {
            self.apply_capsule_transform(1.0, 1.0, 1.0, Instant::now());
        }
        self.step_transition();
    }
    /// Session locked or display off: stops every island timer and the services that ride
    /// the visibility tick.
    pub(crate) fn suspend(&mut self) {
        if self.suspended {
            return;
        }
        self.pause_modal_timers();
        self.suspended = true;
        unsafe {
            KillTimer(self.hwnd as HWND, TIMER_VISIBILITY);
        }
        if let Some(services) = self.services.as_mut() {
            services.hud.reset();
            services.notifications.suspend();
            services.last_poll = None;
        }
    }

    /// Re-arms the island and refreshes it at once.
    pub(crate) fn resume(&mut self) {
        if !self.suspended {
            return;
        }
        self.suspended = false;
        // Messages handled while suspended may have armed timers that the guard then
        // killed, leaving their flags set or an animation on its first frame.
        self.settle_timed_state();
        if let Some(services) = self.services.as_mut() {
            services.notifications.resume();
        }
        // Ended here rather than through the overlay timer, which a pointer resting on the
        // pill would extend. A reminder that stays queued starts on the next tick.
        self.overlay_deadline = None;
        self.paused_overlay_ms = None;
        let now_unix = crate::widgets::telemetry::now_unix_sec().map(i64::unsigned_abs);
        if discard_suspended_overlays(&mut self.active_overlay, &mut self.overlay_queue, now_unix) {
            self.overlay_layout = None;
            self.hovered_overlay_btn = None;
            self.pressed_overlay_btn = None;
            self.on_geometry_changed();
        }
        unsafe {
            SetTimer(
                self.hwnd as HWND,
                TIMER_VISIBILITY,
                self.visibility_interval_ms,
                None,
            );
        }
        self.modal_paused = true;
        // With a flyout still open the timers come back when it closes.
        if self.flyout_open || is_modal_flyout_active() {
            return;
        }
        self.resume_modal_timers();
    }

    pub(crate) fn resume_modal_timers(&mut self) {
        if !self.modal_paused || self.suspended {
            return;
        }
        self.modal_paused = false;
        if let Some(ms) = self.paused_overlay_ms.take()
            && self.active_overlay.is_some()
        {
            self.overlay_deadline = Some(Instant::now() + Duration::from_millis(u64::from(ms)));
            unsafe {
                SetTimer(self.hwnd as HWND, TIMER_OVERLAY, ms, None);
            }
        }
        if self.is_visible
            && let Some(pt) = cursor_pos()
        {
            let rect = self.visible_island_rect();
            self.pointer_inside =
                pt.x >= rect.left && pt.x < rect.right && pt.y >= rect.top && pt.y < rect.bottom;
        }
        if self.pointer_inside {
            self.on_pointer_enter();
        } else {
            self.arm_auto_close();
        }
        self.update_fast_tick();
        self.render_all();
        self.refresh_visibility();
    }
    /// `TIMER_VISIBILITY` cadence for the island's current state.
    pub(crate) fn desired_visibility_interval_ms(&self) -> u32 {
        visibility_tick_interval_ms(
            self.settings.dynamic_island_auto_hide
                || self.settings.dynamic_island_follow_mouse()
                || self.idle_mode == DynamicIslandIdleMode::Closed
                || (self.idle_mode == DynamicIslandIdleMode::Minimal
                    && self.closed_display == DynamicIslandClosedDisplay::Hidden),
            self.pointer_inside
                || self.pointer_down
                || self.is_dragging
                || self.island.expanded
                || self.active_overlay.is_some()
                || self.flyout_open
                || self.modal_paused
                || is_modal_flyout_active(),
            self.hide_last_tick.is_some()
                || self.slide_anim.is_some()
                || self.morph_anim.is_some()
                || self.entrance.is_some()
                || self.detail_transition.is_some()
                || self.maximize_motion.active,
        )
    }

    /// Re-arms `TIMER_VISIBILITY` when the cadence its state needs changed, so an
    /// idle island drops to the slow cadence and a pointer, overlay or animation
    /// wakes it back up without waiting for the next tick.
    pub(crate) fn retune_visibility_timer(&mut self) {
        let wanted = self.desired_visibility_interval_ms();
        if wanted == self.visibility_interval_ms {
            return;
        }
        self.visibility_interval_ms = wanted;
        if self.suspended {
            return;
        }
        unsafe {
            SetTimer(self.hwnd as HWND, TIMER_VISIBILITY, wanted, None);
        }
    }

    pub(crate) fn refresh_visibility(&mut self) {
        self.refresh_visibility_now();
        self.retune_visibility_timer();
    }

    fn refresh_visibility_now(&mut self) {
        if self.settings.dynamic_island_follow_mouse()
            && self
                .settings
                .dynamic_island_custom_position(&self.position_key)
                .is_none()
        {
            self.follow_cursor_monitor();
        }
        // Owner island: HUD / notification / privacy / to-do polls (may start an
        // overlay, which re-enters this function once with the overlay already active).
        self.poll_services();
        if self.active_overlay.is_none()
            && !is_modal_flyout_active()
            && let Some(next) = self.next_overlay()
        {
            self.start_overlay(next);
        }
        self.sync_privacy_dots();
        if self.is_visible
            && self.idle_mode == DynamicIslandIdleMode::Minimal
            && !is_modal_flyout_active()
            && self.refresh_minimal_text()
        {
            if self.current_presentation() == Presentation::Minimal {
                self.position_window();
            }
            self.render_all();
        }

        if self.is_visible
            && self.pointer_inside
            && !self.is_dragging
            && !self.pointer_down
            && let Some(pt) = cursor_pos()
        {
            let rect = self.visible_island_rect();
            let inside =
                pt.x >= rect.left && pt.x < rect.right && pt.y >= rect.top && pt.y < rect.bottom;
            if !inside {
                self.handle_mouse_leave();
                if self.settings.dynamic_island_auto_hide {
                    return;
                }
            }
        }

        // Only DesktopOnly uses foreground state. The other modes can skip the
        // window, process and DWM queries on each visibility tick.
        let desktop_visible = matches!(
            self.settings.dynamic_island_visibility,
            opentaskbar_core::settings::DynamicIslandVisibilityMode::DesktopOnly
        ) && match win32::try_get_foreground_application_window() {
            ForegroundProbe::Window(hwnd) => {
                !win32::is_window_on_monitor(hwnd, self.monitor.handle)
            }
            ForegroundProbe::DesktopOrEmpty | ForegroundProbe::OwnProcess => true,
        };
        // Both opt-ins suppress the island while a full-screen app owns the display.
        let suppress_fullscreen = self.settings.dynamic_island_hide_in_fullscreen
            || self.settings.dynamic_island_auto_hide;
        let fullscreen = suppress_fullscreen && self.fullscreen_on_monitor();

        let auto_hide_allows = if self.settings.dynamic_island_auto_hide {
            if self.is_dragging || self.pressed_chip.is_some() || self.pressed_btn.is_some() {
                true
            } else {
                let mut pt = POINT { x: 0, y: 0 };
                if unsafe { GetCursorPos(&mut pt) } != 0 {
                    let dpi = self.dpi();
                    // Use the real HWND rect (resting, ignoring the hide slide)
                    // so a dragged island still reacts to top-edge hover.
                    let rect = self.resting_island_rect();
                    let pad_x = (24.0 * dpi).round() as i32;
                    let in_x = pt.x >= rect.left - pad_x && pt.x <= rect.right + pad_x;
                    let top_trigger = rect.top + (6.0 * dpi).round().max(4.0) as i32;
                    let keep_bottom = rect.bottom + (8.0 * dpi).round() as i32;
                    in_x && pt.y >= self.monitor.top
                        && if self.is_visible {
                            pt.y <= keep_bottom
                        } else {
                            pt.y <= top_trigger
                        }
                } else {
                    false
                }
            }
        } else {
            true
        };

        // Focus Mode hides the island unless Clock/Focus are allowed to stay.
        let focus_allows = !self.settings.focus_mode
            || (self.settings.dynamic_island_show_focus_widgets() && !self.page_ids.is_empty());
        // N4 idle modes: `Closed` (and a `Hidden` Minimal display) rest hidden until revealed.
        let mut idle_visible = match self.idle_mode {
            DynamicIslandIdleMode::Full => true,
            DynamicIslandIdleMode::Minimal => {
                self.closed_display != DynamicIslandClosedDisplay::Hidden
                    || self.revealed
                    || self.pinned
                    || self.privacy_dots != 0
            }
            DynamicIslandIdleMode::Closed => self.revealed || self.pinned,
        };
        if !idle_visible
            && !is_modal_flyout_active()
            && !crate::platform::launcher_compat::should_suppress_foreground_edge_reveal()
            && self.edge_reveal_requested()
        {
            self.set_revealed(true);
            idle_visible = true;
        }
        let base_visible = idle_visible
            && auto_hide_allows
            && policy::should_show(
                self.settings.dynamic_island_visibility,
                desktop_visible,
                suppress_fullscreen,
                fullscreen,
            );
        // Overlays and an explicit open (hotkey, pin) wake the island even when resting
        // hidden, desktop-only or auto-hidden; a full-screen app still wins.
        let woken = self.active_overlay.is_some() || self.revealed || self.pinned;
        let fullscreen_blocks = suppress_fullscreen && fullscreen;
        let should_show = self.settings.dynamic_island_enable
            && focus_allows
            && (base_visible || (woken && !fullscreen_blocks));

        let next_hidden = !should_show;
        let capture_active = should_show && win32::is_screen_capture_overlay_active(&self.monitor);
        self.set_input_passthrough(capture_active || next_hidden);
        let animate = effective_animations_enabled(
            self.settings.animations_enabled,
            self.settings.focus_mode,
        );
        self.target_hidden = next_hidden;

        if !animate {
            unsafe {
                KillTimer(self.hwnd as HWND, TIMER_HIDE_ANIM);
            }
            self.hide_last_tick = None;
            let progress = if next_hidden { 1.0 } else { 0.0 };
            // Only touch (and commit) the visual tree when something actually changed:
            // an idle island issues no DirectComposition commits on this poll.
            let mut changed = (self.hide_progress - progress).abs() > f32::EPSILON;
            self.hide_progress = progress;
            if should_show && !self.is_visible {
                self.show_window();
                changed = true;
            } else if !should_show && self.is_visible {
                unsafe {
                    ShowWindow(self.hwnd as HWND, SW_HIDE);
                }
                self.is_visible = false;
                self.update_fast_tick();
                self.release_hidden_surfaces();
                changed = true;
            }
            if changed {
                self.apply_hide_offset();
            }
            return;
        }

        if should_show && !self.is_visible {
            self.hide_progress = 1.0;
            self.show_window();
            self.apply_hide_offset();
        }

        let target = if next_hidden { 1.0 } else { 0.0 };
        if self.is_visible && (self.hide_progress - target).abs() > 0.005 {
            if self.hide_last_tick.is_none() {
                self.hide_last_tick = Some(Instant::now());
            }
            let interval_ms = self.anim_interval_ms();
            unsafe {
                if SetTimer(self.hwnd as HWND, TIMER_HIDE_ANIM, interval_ms, None) == 0 {
                    self.hide_progress = target;
                    self.step_hide_animation();
                }
            }
        }
    }

    /// Toggles pointer hit testing independently of the island's visibility and Z-order.
    pub(crate) fn set_input_passthrough(&mut self, temporary: bool) {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GWL_EXSTYLE, LWA_ALPHA, SWP_FRAMECHANGED, SWP_NOSIZE, SetLayeredWindowAttributes,
            WS_EX_LAYERED, WS_EX_TRANSPARENT,
        };

        let hwnd = self.hwnd as HWND;
        // SAFETY: `hwnd` is the island's live window on its owning UI thread.
        let previous = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
        if previous == 0 {
            return;
        }
        let click_through = self.settings.dynamic_island_click_through;
        let passthrough = temporary || click_through;
        // Cross-process mouse hit testing needs both styles on the visible HWND.
        let input_style = if click_through {
            WS_EX_LAYERED | WS_EX_TRANSPARENT
        } else if passthrough {
            WS_EX_TRANSPARENT
        } else {
            0
        };
        let next = (previous & !(WS_EX_LAYERED | WS_EX_TRANSPARENT)) | input_style;
        if previous == next && self.input_passthrough == passthrough {
            return;
        }

        // Settings reload can arrive through the dock, outside this island's window procedure.
        let _wnd_guard = super::super::geometry::IslandWndProcGuard::try_enter();
        if previous != next {
            if set_window_long_ptr(hwnd, GWL_EXSTYLE, next as isize) == 0 {
                return;
            }
            let became_layered = previous & WS_EX_LAYERED == 0 && next & WS_EX_LAYERED != 0;
            // Initialize the native layer at full alpha so DirectComposition owns the appearance.
            // SAFETY: the owned HWND now has WS_EX_LAYERED and accepts layered attributes.
            if became_layered && unsafe { SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA) } == 0
            {
                let error = std::io::Error::last_os_error();
                // An uninitialized layered window would stop displaying the island.
                set_window_long_ptr(hwnd, GWL_EXSTYLE, previous as isize);
                static LOG_LAYER_FAILURE: std::sync::Once = std::sync::Once::new();
                LOG_LAYER_FAILURE.call_once(|| {
                    opentaskbar_core::log::warn(format!(
                        "Dynamic Island: cannot enable layered mouse click-through: {error}"
                    ));
                });
                return;
            }
            // SAFETY: flush style changes on the owned HWND without repositioning it.
            unsafe {
                SetWindowPos(
                    hwnd,
                    std::ptr::null_mut(),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED,
                );
            }
        }

        let entered_passthrough = passthrough && !self.input_passthrough;
        self.input_passthrough = passthrough;
        if entered_passthrough {
            use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetCapture, ReleaseCapture};

            // The guard can suppress the synchronous WM_CAPTURECHANGED.
            self.touch.cancel();
            self.handle_capture_changed();
            // SAFETY: only release capture held by this island on the owning UI thread.
            unsafe {
                if GetCapture() == hwnd {
                    ReleaseCapture();
                }
            }
            if self.pointer_inside {
                self.handle_mouse_leave();
            }
        }
    }

    pub(crate) fn show_window(&mut self) {
        self.is_visible = true;
        // Render before revealing: the reveal frame lands with fully drawn content
        // even right after `release_hidden_surfaces` dropped the cached surfaces.
        if self.relayout() {
            self.position_window();
        }
        self.render_all();
        let capture_active = win32::is_screen_capture_overlay_active(&self.monitor);
        if capture_active {
            self.set_input_passthrough(true);
        }
        let yield_topmost = capture_active
            || crate::platform::launcher_compat::should_yield_to_foreground_launcher();
        unsafe {
            ShowWindow(self.hwnd as HWND, SW_SHOWNOACTIVATE);
            if !yield_topmost {
                SetWindowPos(
                    self.hwnd as HWND,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE
                        | SWP_NOMOVE
                        | windows_sys::Win32::UI::WindowsAndMessaging::SWP_NOSIZE,
                );
            }
        }
        self.update_fast_tick();
    }
}
