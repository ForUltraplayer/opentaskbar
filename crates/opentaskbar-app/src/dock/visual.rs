#![allow(clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(clippy::map_unwrap_or, clippy::redundant_closure_for_method_calls)]
use crate::dock::autohide::hide_slide_needs_frames;
use crate::dock::state::live_backdrop_available;
use crate::dock::*;
use opentaskbar_core::settings::{
    ActiveIndicatorStyle, DockCornerStyle, DockShellStyle, GlassRimStyle, IconContainerStyle,
};

impl DockState {
    pub(crate) fn compute_target_fps(settings: &DockSettings, device_name: &str) -> u32 {
        // 0 parks the VSync producer at its condvar (DwmFlush when awake).
        if !effective_animations_enabled(settings.animations_enabled, settings.focus_mode) {
            return 0;
        }
        let hz = win32::monitor_refresh_hz(device_name);
        target_fps_for_hz(settings, hz)
    }

    /// Whether any widget currently wants `TIMER_WIDGET_ANIM`: the battery
    /// charging wave, media progress or a visible live pill. The compositor
    /// drives the mesh between ticks without invalidating the text surface.
    pub(crate) fn widget_anim_wanted(&self) -> bool {
        (effective_animations_enabled(self.settings.animations_enabled, self.settings.focus_mode)
            && self.widget_runtime.needs_animation_tick(&self.settings))
            || self
                .widget_runtime
                .has_active_media_progress(&self.settings)
            || self.widget_visuals.iter().any(|wv| {
                wv.live_ambient
                    .as_ref()
                    .is_some_and(|layer| layer.mesh.bound_mode.is_animated())
            })
    }

    /// Delay until the next `TIMER_WIDGET_ANIM` tick. The battery charging wave only
    /// changes on its 67 ms phase steps, so its tick is aligned just past the next
    /// step instead of running at monitor Hz.
    pub(crate) fn widget_anim_delay_ms(&self) -> u32 {
        let battery_wave = effective_animations_enabled(
            self.settings.animations_enabled,
            self.settings.focus_mode,
        ) && self.widget_runtime.needs_animation_tick(&self.settings);
        if battery_wave {
            return widgets::battery_wave_next_tick_ms(self.widget_runtime.battery_wave_elapsed());
        }
        // Media progress bar & clock tick at 4 Hz (250 ms) while playing; `write_cache_key`
        // only repaints when the displayed second or 0.5% progress quantum actually changes,
        // and `KillTimer` parks this timer at 0 Hz the moment playback pauses.
        MEDIA_PROGRESS_TICK_MS
    }

    /// Whether widget animation may run: never while suspended, while the dock has
    /// finished hiding, or while a fullscreen app covers its monitor.
    pub(crate) fn widget_anim_gate_open(&self) -> bool {
        widget_anim_gate_open(
            self.is_suspended(),
            self.target_hidden,
            self.hide_motion.value,
            self.fullscreen_on_own_monitor,
        )
    }

    /// Arms `TIMER_WIDGET_ANIM` for the next widget animation step, or kills it when
    /// no widget animates or nothing of the dock is on screen. Re-armed on every
    /// tick so the battery wave stays phase-aligned.
    pub(crate) fn sync_widget_anim_timer(&mut self) {
        let hwnd = self.hwnd as HWND;
        let gate_open = self.widget_anim_gate_open();
        if !gate_open && !self.widget_anim_parked {
            for widget in &mut self.widget_visuals {
                if let Some(layer) = &mut widget.live_ambient
                    && layer.mesh.bound_mode.is_active()
                {
                    layer.mesh.hide_and_pause();
                }
            }
            self.dcomp.commit_if_dirty();
        }
        self.widget_anim_parked = !gate_open;
        if gate_open && self.widget_anim_wanted() {
            let delay = self.widget_anim_delay_ms();
            // SAFETY: re-arming (replacing) a timer of this window.
            unsafe { SetTimer(hwnd, TIMER_WIDGET_ANIM, delay, None) };
        } else {
            // SAFETY: killing a timer of this window; a missing timer is a no-op.
            let _ = unsafe { KillTimer(hwnd, TIMER_WIDGET_ANIM) };
        }
    }

    /// Called once the dock is back on screen (revealed, or a fullscreen app left
    /// its monitor): the first visible frame gets fresh widget content and the
    /// animation timer resumes, instead of waiting for the 2 s widget tick.
    pub(crate) fn resume_widgets_if_unparked(&mut self) {
        if self.widgets_timer_slow && self.widget_anim_gate_open() {
            self.arm_widgets_timer(false);
            self.sync_clock_second_timer();
            self.sync_rotation_timer();
        }
        if !self.widget_anim_parked
            || !self.widget_anim_gate_open()
            || self.any_drag_active()
            || dynamic_island::is_modal_flyout_active()
        {
            return;
        }
        self.widget_anim_parked = false;
        let _ = self.refresh_widgets();
        self.sync_widget_anim_timer();
    }

    /// (Re-)arms `TIMER_WIDGETS` for the current visibility. Visible deadlines are absolute,
    /// so re-arming on a posted data-ready tick does not move them.
    ///
    /// `deadlines_fresh` is true only when the widget runtime was ticked in this pass; its
    /// per-source deadlines may then pull the timer earlier than the base cadence. The base
    /// cadence stays a cap because housekeeping (snapshot eviction, quota resets, display
    /// care, seconds-clock sync) rides on this timer, and a hidden dock never consults poll
    /// deadlines: its telemetry cadence is the hidden period.
    pub(crate) fn arm_widgets_timer(&mut self, deadlines_fresh: bool) {
        let on_screen = self.widget_anim_gate_open();
        let mut now = windows_sys::Win32::Foundation::SYSTEMTIME::default();
        // SAFETY: GetLocalTime fills the SYSTEMTIME on the stack.
        unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&raw mut now) };
        let now_instant = Instant::now();
        let poll_deadline_ms = if deadlines_fresh && on_screen && self.polls_widget_telemetry() {
            self.widget_runtime
                .next_poll_delay(now_instant)
                .map(|delay| u32::try_from(delay.as_millis()).unwrap_or(u32::MAX))
        } else {
            None
        };
        let delay = widgets_timer_next_delay_ms(
            on_screen,
            u32::from(now.wSecond),
            u32::from(now.wMilliseconds),
            poll_deadline_ms,
        );
        let runtime_settings = self
            .overflow_runtime_settings
            .as_ref()
            .map_or(&self.settings, |(_, settings)| settings);
        // When an active Japanese IME sample is the earliest poll deadline, arm
        // exactly: background tolerance would add up to 50 ms on top of the
        // 150 ms poll and read as indicator lag.
        let keyboard_exact = poll_deadline_ms.is_some()
            && self
                .widget_runtime
                .next_poll_is_keyboard(now_instant, runtime_settings);
        self.wakes.set_at_exact(
            super::wake_scheduler::WakeSource::Widgets,
            now_instant + Duration::from_millis(u64::from(delay)),
            keyboard_exact,
        );
        self.arm_wake_timer();
        self.widgets_timer_slow = !on_screen;
    }

    /// Arms the single coalesced UI timer at the earliest scheduled deadline.
    pub(crate) fn arm_wake_timer(&mut self) {
        self.arm_wake_timer_allowing(super::wake_scheduler::WakeBatch::all());
    }

    /// Arms the coalesced timer for `allowed` sources. When the USER timer API
    /// fails, the same deadline is delivered through the threadpool fallback as
    /// a posted `WM_TIMER`, so the scheduler keeps running instead of stopping
    /// after one failure. The fallback is one reused timer per dock and is only
    /// scheduled for a real deadline, never in a retry loop.
    pub(crate) fn arm_wake_timer_allowing(&mut self, allowed: super::wake_scheduler::WakeBatch) {
        if self.is_suspended() {
            return;
        }
        if self
            .wakes
            .arm_allowing(self.hwnd as HWND, TIMER_SCHEDULER, allowed)
        {
            return;
        }
        let Some(plan) = self.wakes.arm_plan(Instant::now(), allowed) else {
            return;
        };
        if self.wake_fallback.is_none() {
            self.wake_fallback = super::wake_scheduler::WakeFallback::new();
            if self.wake_fallback.is_none() {
                static REPORTED: std::sync::atomic::AtomicBool =
                    std::sync::atomic::AtomicBool::new(false);
                if !REPORTED.swap(true, std::sync::atomic::Ordering::Relaxed) {
                    opentaskbar_core::log::error(
                        "WakeScheduler: USER timer failed and no threadpool fallback is available.",
                    );
                }
                return;
            }
        }
        if let Some(fallback) = &self.wake_fallback {
            fallback.schedule(
                self.hwnd as HWND,
                Duration::from_millis(u64::from(plan.delay_ms)),
            );
        }
    }

    /// Registers this dock with the process-wide VSync producer, which serves
    /// every dock window from one frame clock and one 256 KiB thread.
    pub(crate) fn register_vsync_target(&mut self) {
        self.vsync_registration = Some(super::vsync::register(
            self.hwnd,
            Arc::clone(&self.anim_signal),
            Arc::clone(&self.tick_pending),
            Arc::clone(&self.target_fps),
            Arc::clone(&self.shutdown),
        ));
    }

    pub(crate) fn is_animating(&self) -> bool {
        self.anim_signal.active()
    }

    pub(crate) fn set_animating(&self, active: bool) {
        self.anim_signal.set_active(active);
        if active && let Some(registration) = &self.vsync_registration {
            // The shared producer parks on its own condvar when no dock is
            // animating; the per-dock signal cannot unpark it.
            registration.wake();
        }
    }

    /// Whether no further frame follows the one being drawn, so every icon can sit on
    /// whole pixels. The last frame of a motion is drawn after the VSync loop parks,
    /// exactly like the snapped glass surfaces.
    pub(crate) fn icons_at_rest(&self) -> bool {
        !self.is_animating() && self.resize_drag.is_none()
    }

    /// True while the Windows session is locked or the display is powered off.
    pub(crate) fn is_suspended(&self) -> bool {
        self.session_locked || self.display_off
    }

    /// Arms the close watcher at 50 ms while a close animation or rapid window
    /// transition is active, backs off to 1 s in steady state, and kills it
    /// when suspended or when no slot tracks live windows.
    pub(crate) fn sync_window_close_timer(&mut self) {
        let now = Instant::now();
        if self
            .window_close_fast_until
            .is_some_and(|deadline| now >= deadline)
        {
            self.window_close_fast_until = None;
        }
        let has_live_windows = self.slots.iter().any(|slot| !slot.windows.is_empty());
        let has_active_transition = self
            .slots
            .iter()
            .any(|slot| slot.close_started.is_some() || slot.open_started.is_some());
        let want = desired_window_close_timer_ms(
            self.is_suspended(),
            self.target_hidden && self.hide_motion.value >= 0.98,
            has_live_windows,
            has_active_transition,
            self.window_close_fast_until,
            now,
        );
        if want == self.window_close_timer_ms
            && want.is_none_or(|_| {
                self.wakes
                    .contains(super::wake_scheduler::WakeSource::WindowClose)
            })
        {
            return;
        }
        match want {
            Some(interval_ms) => self.wakes.set_at(
                super::wake_scheduler::WakeSource::WindowClose,
                now + Duration::from_millis(u64::from(interval_ms)),
            ),
            None => self
                .wakes
                .cancel(super::wake_scheduler::WakeSource::WindowClose),
        }
        self.arm_wake_timer();
        self.window_close_timer_ms = want;
    }

    pub(crate) fn update_suspension_state(&mut self, session_locked: bool, display_off: bool) {
        let was_suspended = self.is_suspended();
        self.session_locked = session_locked;
        self.display_off = display_off;
        // Keep the state across rebuilds: a dock recreated while the session is
        // locked must start suspended instead of drawing on a lost device.
        super::state::set_session_suspension(session_locked, display_off);
        if !self.is_secondary {
            // Locked or display-off time is never counted; the tracker also flushes here.
            self.widget_runtime
                .on_screen_time_suspension(session_locked, display_off);
        }
        let now_suspended = self.is_suspended();
        // Process-wide signal for background workers (radio monitor, update watcher);
        // the watchdog heartbeat ignores it by design.
        if opentaskbar_platform::session_state::set_suspended(now_suspended) {
            opentaskbar_platform::radio::wake_state_monitor();
        }
        if was_suspended == now_suspended {
            return;
        }
        if now_suspended {
            self.pause_for_suspension();
        } else {
            self.resume_from_suspension();
        }
    }

    pub(crate) fn pause_for_suspension(&mut self) {
        self.cancel_edit_press();
        self.cancel_pending_show_desktop_snapshot();
        self.cancel_genie(false);
        // Cached snapshots and pooled overlays live in GPU memory and may not
        // survive a display loss.
        super::genie::clear_shared_cache();
        self.genie_overlay = None;
        self.set_animating(false);
        self.dock_frame_due = false;
        self.last_frame = None;
        self.last_animation_request = None;
        self.hide_preview_now();
        self.disarm_hover_intent();
        for wv in &mut self.widget_visuals {
            if let Some(ambient) = wv.media_ambient.as_deref_mut() {
                ambient.hide_and_pause();
            }
            if let Some(live) = &mut wv.live_ambient {
                live.mesh.hide_and_pause();
            }
            wv.clock_hand.finish();
        }
        self.dcomp.commit_if_dirty();
        unsafe {
            let hwnd = self.hwnd as HWND;
            let _ = KillTimer(hwnd, TIMER_WIDGET_ANIM);
            let _ = KillTimer(hwnd, TIMER_REVEALED_GUARD);
            let _ = KillTimer(hwnd, TIMER_DRAG_MERGE);
            let _ = KillTimer(hwnd, TIMER_HIDE_DELAY);
            let _ = KillTimer(hwnd, TIMER_WINDOW_CREATION);
        }
        self.wakes.cancel_all();
        self.wakes.disarm(self.hwnd as HWND, TIMER_SCHEDULER);
        self.window_close_timer_ms = None;
        self.window_close_fast_until = None;
        self.stop_window_creation_follow_up();
        if let Some(island) = &mut self.dynamic_island {
            island.set_suspended(true);
        }
    }

    pub(crate) fn resume_from_suspension(&mut self) {
        // A display-off transition can invalidate the D3D device silently;
        // rebuild the Genie renderer so it does not stay half-dead.
        super::genie::reset_renderer(&self.settings);
        self.wakes.begin_arm_batch();
        self.wakes.set_at(
            super::wake_scheduler::WakeSource::Poll,
            Instant::now() + super::poll_interval(self.target_hidden),
        );
        self.arm_widgets_timer(false);
        if let Some(island) = &mut self.dynamic_island {
            island.set_suspended(false);
        }
        self.overlap_dirty = true;
        self.invalidate_native_visibility();
        // A GPU fault parked while suspended resumes its bounded retry now.
        if crate::dock::dcomp::recovery::suppressed() {
            // SAFETY: arming this dock's own one-shot timer on its UI thread.
            unsafe { SetTimer(self.hwnd as HWND, TIMER_GRAPHICS_RECOVERY, 1, None) };
        }
        // Drives and shares may be back after a lock or sleep; missing icons start over.
        self.icon_retries.clear();
        self.sync_slots(false);
        self.sync_window_close_timer();
        self.sync_clock_second_timer();
        self.wakes.end_arm_batch();
        self.arm_wake_timer();
        let _ = self.refresh_widgets();
        self.display_care_tick();
        self.evaluate_auto_hide();
        self.update_visuals();
        if self.has_pending_motion(Instant::now()) {
            self.ensure_animation();
        }
    }

    /// One gate for all motion decisions: the app toggle plus Focus Mode.
    pub(crate) fn animations_effective(&self) -> bool {
        effective_animations_enabled(self.settings.animations_enabled, self.settings.focus_mode)
    }

    /// True ONLY when at least one visual channel genuinely still needs to step
    /// toward its target. Stationary drags and settled states return `false` so
    /// the VSync thread stays parked at strict 0 FPS.
    /// Everything the click, attention and mouse-over effects add to slot `idx`.
    pub(crate) fn slot_event_pose(
        &self,
        idx: usize,
        animations: &IconAnimationSettings,
        now: Instant,
    ) -> IconPose {
        let Some(slot) = self.slots.get(idx) else {
            return IconPose::REST;
        };
        let click = slot_click_pose(animations, slot.bounce_started, slot.bounce_kind, now);
        let attention = slot_attention_pose(animations, slot.attention_started, now);
        let hover = self
            .hover_effects
            .iter()
            .find(|hover| hover.key == slot.key)
            .and_then(|hover| hover.pose(&animations.mouseover, now));
        [click, attention, hover]
            .into_iter()
            .flatten()
            .fold(IconPose::REST, IconPose::combine)
    }

    /// Follows the pointer onto and off icons. Returns `true` when a mouse-over
    /// effect starts, so the caller can wake the animation loop.
    pub(crate) fn sync_hover_effect(&mut self, now: Instant) -> bool {
        let animations = self.icon_animations;
        if animations.mouseover.effect == IconEffect::None || !self.animations_effective() {
            self.hover_effects.clear();
            return false;
        }
        let hovered_slot = self
            .hovered_idx
            .and_then(|idx| self.slots.get(idx))
            .filter(|slot| !slot.is_exiting())
            .map(|slot| slot.key.as_str());
        let hovered = if self.hovered_bin {
            Some(RECYCLE_BIN_EFFECT_KEY)
        } else {
            hovered_slot
        };
        advance_hover_effects(
            &mut self.hover_effects,
            hovered,
            &animations.mouseover,
            animations.mouseover_loops,
            now,
        )
    }

    pub(crate) fn has_pending_hover_effect(&self, now: Instant) -> bool {
        let animations = self.icon_animations;
        self.hover_effects
            .iter()
            .any(|hover| hover.pose(&animations.mouseover, now).is_some())
    }

    pub(crate) fn has_pending_motion(&self, now: Instant) -> bool {
        self.genie.is_some() || self.has_dock_motion(now)
    }

    fn has_dock_motion(&self, now: Instant) -> bool {
        self.has_cheap_motion(now) || self.has_fisheye_motion(now)
    }

    /// Theme status for the current VSync frame, or a fresh single locked
    /// read outside a frame. Theme mutations only happen on this thread, so a
    /// frame-wide sample answers every query the frame makes identically.
    pub(crate) fn theme_status(&self) -> design::theme::ThemeStatus {
        self.frame_theme_status
            .unwrap_or_else(design::theme::ThemeManager::status)
    }

    /// Paints the final theme snapshot once the dock is visible again.
    ///
    /// A theme change while the dock was hidden defers its final repaint (see
    /// `step_animations`), and some reveal paths - the native hide settle and
    /// the auto-hide evaluation - do not request a producer frame themselves.
    /// Calling this from those paths makes the deferred repaint deterministic:
    /// it wakes the VSync loop, whose next frame paints the fade (or the final
    /// snapshot) and records the painted generation.
    pub(crate) fn sync_deferred_theme_repaint(&mut self) {
        if !self.widget_anim_gate_open() {
            return;
        }
        if theme_frame_wanted(true, self.theme_status(), self.theme_painted_generation) {
            self.ensure_animation();
        }
    }

    /// Motion decided without a layout pass: springs, slides, timers and
    /// effects already carry their own settled state.
    fn has_cheap_motion(&self, now: Instant) -> bool {
        // A running theme transition needs frames only while this dock can show
        // them; an expired one needs exactly one final repaint (deferred while
        // the dock is hidden).
        if theme_frame_wanted(
            self.widget_anim_gate_open(),
            self.theme_status(),
            self.theme_painted_generation,
        ) {
            return true;
        }
        if self.edit.moving() || self.edit.tray_slide != 0.0 || self.edit.tray_velocity != 0.0 {
            return true;
        }
        if self.drag_physics_in_motion() || self.reflow_in_motion() {
            return true;
        }
        if self.has_pending_hover_effect(now) || self.badge_motion.active() {
            return true;
        }
        if self.stack_visuals.iter().any(|stack| {
            stack.slide_x.abs() > SPRING_SLIDE.pos_eps
                || stack.slide_vel_x.abs() > SPRING_SLIDE.vel_eps
        }) || self.widget_visuals.iter().any(|widget| {
            widget.slide_x.abs() > SPRING_SLIDE.pos_eps
                || widget.slide_vel_x.abs() > SPRING_SLIDE.vel_eps
                || widget.awake_anim.is_some()
                || widget.power_mode_anim.is_some()
        }) {
            return true;
        }
        if self.scroll_pan.is_none() && (self.scroll_target - self.scroll_offset).abs() > 0.3 {
            return true;
        }
        // The auto-hide slide only needs frames on the stepped fallback: a
        // native flight plays on the compositor clock and a settled channel
        // is idle, so neither may keep the producer awake.
        if hide_slide_needs_frames(self.hide_native, self.hide_motion.active) {
            return true;
        }
        // The glass hover light glides and fades on stepped channels while it
        // is enabled; a dark parked light requests nothing.
        if self.glass_light_available() && self.glass_light.in_motion() {
            return true;
        }
        let active_drag = self.drag.filter(|d| d.active);

        for (idx, slot) in self.slots.iter().enumerate() {
            if slot.exit_finished(now) {
                if self.drag.is_none() && self.stack_drag.is_none() && self.widget_drag.is_none() {
                    return true;
                }
                continue;
            }
            if slot.open_started.is_some()
                || slot.close_started.is_some()
                || slot.bounce_started.is_some()
                || slot.attention_started.is_some()
            {
                return true;
            }
            if slot.slide_x.abs() > SPRING_SLIDE.pos_eps
                || slot.slide_vel_x.abs() > SPRING_SLIDE.vel_eps
            {
                return true;
            }
            let dragging_this = active_drag.is_some_and(|d| d.idx == idx);
            let press_target = if self.pressed_idx == Some(idx) && !dragging_this {
                press_scale_for(self.icon_animations.press_depth)
            } else {
                1.0
            };
            if (slot.press_scale - press_target).abs() > SPRING_PRESS_DOWN.pos_eps
                || slot.press_vel.abs() > SPRING_PRESS_DOWN.vel_eps
            {
                return true;
            }
            let pres_t = if !slot.windows.is_empty() && !slot.is_exiting() {
                1.0
            } else {
                0.0
            };
            let act_t = if (slot.is_foreground || slot.attention_lit())
                && !slot.windows.is_empty()
                && !slot.is_exiting()
            {
                1.0
            } else {
                0.0
            };
            if (slot.indicator_presence - pres_t).abs() > SPRING_INDICATOR_PRESENCE.pos_eps
                || slot.indicator_presence_vel.abs() > SPRING_INDICATOR_PRESENCE.vel_eps
                || (slot.indicator_active - act_t).abs() > SPRING_INDICATOR_ACTIVE.pos_eps
                || slot.indicator_active_vel.abs() > SPRING_INDICATOR_ACTIVE.vel_eps
            {
                return true;
            }
        }

        for kind in ShellButton::ALL {
            let i = kind.index();
            let scale_target = if self.pressed_shell == Some(kind) {
                0.92
            } else if self.hovered_shell == Some(kind) {
                1.07
            } else {
                1.0
            };
            if (self.shell_scales[i] - scale_target).abs() >= 0.004
                || self.shell_velocities[i].abs() >= 0.02
            {
                return true;
            }
            let press_t = if self.pressed_shell == Some(kind) {
                0.86
            } else {
                1.0
            };
            if (self.shell_press_scales[i] - press_t).abs() > SPRING_PRESS_DOWN.pos_eps
                || self.shell_press_vels[i].abs() > SPRING_PRESS_DOWN.vel_eps
            {
                return true;
            }
        }
        if !self.stack_visuals.is_empty() {
            for (idx, sv) in self.stack_visuals.iter().enumerate() {
                let press_t = if self.pressed_stack == Some(idx) {
                    0.86
                } else {
                    1.0
                };
                if (sv.press_scale - press_t).abs() > SPRING_PRESS_DOWN.pos_eps
                    || sv.press_vel.abs() > SPRING_PRESS_DOWN.vel_eps
                {
                    return true;
                }
            }
        }

        let tray_ht = if self.hovered_tray { 1.08 } else { 1.0 };
        let tray_pt = if self.pressed_tray { 0.86 } else { 1.0 };
        let bin_ht = bin_hover_target(self.hovered_bin);
        let bin_pt = if self.pressed_bin {
            press_scale_for(self.icon_animations.press_depth)
        } else {
            1.0
        };
        if self.bin_bounce_started.is_some()
            || (self.bin_hover_scale - bin_ht).abs() >= 0.004
            || self.bin_hover_vel.abs() >= 0.02
        {
            return true;
        }
        if (self.tray_hover_scale - tray_ht).abs() > SPRING_TRAILING_HOVER.pos_eps
            || self.tray_hover_vel.abs() > SPRING_TRAILING_HOVER.vel_eps
            || (self.tray_press_scale - tray_pt).abs() > SPRING_PRESS_DOWN.pos_eps
            || self.tray_press_vel.abs() > SPRING_PRESS_DOWN.vel_eps
            || (self.bin_press_scale - bin_pt).abs() > SPRING_PRESS_DOWN.pos_eps
            || self.bin_press_vel.abs() > SPRING_PRESS_DOWN.vel_eps
        {
            return true;
        }
        for (idx, pin) in self.tray_pin_visuals.iter().enumerate() {
            let ht = if self.hovered_tray_pin == Some(idx) {
                1.08
            } else {
                1.0
            };
            let pt = if self
                .active_tray_pins
                .get(idx)
                .is_some_and(|p| self.pressed_tray_pin.as_deref() == Some(p.as_str()))
            {
                0.86
            } else {
                1.0
            };
            if (pin.hover_scale - ht).abs() > SPRING_TRAILING_HOVER.pos_eps
                || pin.hover_vel.abs() > SPRING_TRAILING_HOVER.vel_eps
                || (pin.press_scale - pt).abs() > SPRING_PRESS_DOWN.pos_eps
                || pin.press_vel.abs() > SPRING_PRESS_DOWN.vel_eps
            {
                return true;
            }
        }
        false
    }

    /// The fisheye arch is the only target that needs a layout pass. Runs only
    /// after the cheap channels are settled, so a burst of pointer events
    /// cannot repeat it (see `ensure_animation`).
    fn has_fisheye_motion(&self, now: Instant) -> bool {
        let mut hover = self.hover_scratch.borrow_mut();
        self.fisheye_targets(now, &mut hover, &mut None);
        let (scale_targets, stack_targets) = (&hover.apps, &hover.stacks);
        let active_drag = self.drag.filter(|d| d.active);
        let merge_target = active_drag.and_then(|d| d.merge_target);
        for (idx, slot) in self.slots.iter().enumerate() {
            if slot.exit_finished(now) {
                continue;
            }
            let scale_target = if merge_target == Some(idx) {
                MERGE_TARGET_SCALE
            } else {
                scale_targets.get(idx).copied().unwrap_or(1.0)
            };
            if (slot.scale - scale_target).abs() >= 0.004 || slot.scale_velocity.abs() >= 0.02 {
                return true;
            }
        }
        for (idx, sv) in self.stack_visuals.iter().enumerate() {
            let target = stack_targets.get(idx).copied().unwrap_or(1.0);
            if (sv.scale - target).abs() >= 0.004 || sv.scale_velocity.abs() >= 0.02 {
                return true;
            }
        }
        false
    }

    pub(crate) fn ensure_animation(&mut self) {
        if self.is_suspended() {
            self.set_animating(false);
            self.dock_frame_due = false;
            self.last_frame = None;
            self.last_animation_request = None;
            return;
        }
        // `EffectiveAnimationsEnabled` gate. With the toggle off (or in Focus
        // Mode) the VSync producer must stay parked at its condvar, and every
        // animated channel must snap instantly in one pass.
        if !self.animations_effective() {
            self.set_animating(false);
            self.dock_frame_due = false;
            self.last_frame = None;
            self.last_animation_request = None;
            let _ = self.step_animations(Instant::now());
            self.update_visuals();
            return;
        }

        let now = Instant::now();
        if !self.dock_frame_due {
            if self.genie.is_none() {
                // Cheap channels always win: they need no layout pass and
                // must wake the producer even when the rate limit would drop
                // this request. Only the fisheye target pass is worth
                // skipping: a pending VSync tick recomputes it before drawing.
                self.dock_frame_due = self.has_cheap_motion(now);
                if !self.dock_frame_due
                    && self.is_animating()
                    && !layout::animation_request_due(self.last_animation_request, now)
                {
                    return;
                }
                self.dock_frame_due |= self.has_fisheye_motion(now);
                if !self.dock_frame_due {
                    return;
                }
            } else {
                self.dock_frame_due = self.has_dock_motion(now);
            }
        }
        // Rate-limit repeated wake-ups only while the VSync loop is already running;
        // if VSync is idle, never drop a wake-up (e.g. a window close right after hover).
        if self.is_animating() && !layout::animation_request_due(self.last_animation_request, now) {
            return;
        }
        self.last_animation_request = Some(now);
        if self.last_frame.is_none() {
            self.last_frame = Some(now);
        }
        // `tick_pending` belongs to the VSync producer and is cleared ONLY by the
        // `WM_APP_VSYNC` handler. Clearing it here would make the VSync thread post
        // a fresh message for every animation request on the mouse hot path.
        self.set_animating(true);
    }

    /// Schedules the next visual frame without painting synchronously.
    /// Wheel handlers use this so a burst of notches coalesces into one
    /// VSync frame instead of paying a full `update_visuals` per notch.
    /// With animations off, `ensure_animation` snaps and paints inline.
    pub(crate) fn wake_visuals(&mut self) {
        if self.is_suspended() {
            self.set_animating(false);
            self.dock_frame_due = false;
            self.last_frame = None;
            self.last_animation_request = None;
            return;
        }
        if !self.animations_effective() {
            self.ensure_animation();
            return;
        }
        crate::dock::dcomp::counters::record(crate::dock::dcomp::counters::Counter::FrameRequested);
        self.dock_frame_due = true;
        if self.last_frame.is_none() {
            self.last_frame = Some(Instant::now());
        }
        self.set_animating(true);
    }

    pub(crate) fn rebuild_visual_tree(&mut self) {
        self.invalidate_structure();
        crate::dock::dcomp::counters::record(
            crate::dock::dcomp::counters::Counter::VisualTreeRebuild,
        );
        // Reconcile the folder stacks first: the desired child lists below
        // read the post-sync set.
        self.sync_stack_visuals();

        while self.slot_visuals.len() < self.slots.len() {
            if let (
                Ok(secondary_icon),
                Ok(secondary_glyph),
                Ok(secondary_backdrop),
                Ok(icon),
                Ok(icon_glyph),
                Ok(icon_backdrop),
                Ok(dot),
                Ok(badge),
                Ok(group_overflow_badge),
                Ok(mc0_icon),
                Ok(mc0_glyph),
                Ok(mc0_backdrop),
                Ok(mc1_icon),
                Ok(mc1_glyph),
                Ok(mc1_backdrop),
            ) = (
                self.dcomp.create_node(),
                self.dcomp.create_node(),
                self.dcomp.create_node(),
                self.dcomp.create_node(),
                self.dcomp.create_node(),
                self.dcomp.create_node(),
                self.dcomp.create_node(),
                self.dcomp.create_node(),
                self.dcomp.create_node(),
                self.dcomp.create_node(),
                self.dcomp.create_node(),
                self.dcomp.create_node(),
                self.dcomp.create_node(),
                self.dcomp.create_node(),
                self.dcomp.create_node(),
            ) {
                secondary_icon.hide();
                secondary_icon.add_child(&secondary_backdrop);
                secondary_icon.add_child(&secondary_glyph);
                mc0_icon.hide();
                mc0_icon.add_child(&mc0_backdrop);
                mc0_icon.add_child(&mc0_glyph);
                mc1_icon.hide();
                mc1_icon.add_child(&mc1_backdrop);
                mc1_icon.add_child(&mc1_glyph);
                let mosaic_cells = vec![
                    MosaicCellVisual {
                        icon: Some(mc0_icon),
                        glyph: Some(mc0_glyph),
                        backdrop: Some(mc0_backdrop),
                        ..Default::default()
                    },
                    MosaicCellVisual {
                        icon: Some(mc1_icon),
                        glyph: Some(mc1_glyph),
                        backdrop: Some(mc1_backdrop),
                        ..Default::default()
                    },
                ];
                let dot_clip = match self.dcomp.create_rect_clip() {
                    Ok(clip) => Some(clip),
                    Err(error) => {
                        dcomp::log_graphics_error("Slot dot clip creation failed", &error);
                        None
                    }
                };
                if let Some(ref clip) = dot_clip {
                    dot.set_clip(clip);
                }
                icon.hide();
                icon.add_child(&icon_backdrop);
                icon.add_child(&icon_glyph);
                dot.hide();
                badge.hide();
                group_overflow_badge.hide();
                self.slot_visuals.push(SlotVisuals {
                    bg: None,
                    active_tile: None,
                    attention_tile: None,
                    secondary_icon: Some(secondary_icon),
                    secondary_glyph: Some(secondary_glyph),
                    secondary_backdrop: Some(secondary_backdrop),
                    mosaic_cells,
                    icon,
                    icon_glyph,
                    icon_backdrop,
                    dot,
                    dot_clip,
                    badge: Some(badge),
                    badge_count: 0,
                    group_overflow_badge: Some(group_overflow_badge),
                    group_overflow_badge_count: 0,
                    badge_overlay: None,
                    bound_source: String::new(),
                    bound_has_icon: false,
                    bound_surface_gen: 0,
                    bound_secondary_source: String::new(),
                    bound_secondary_has_icon: false,
                    bound_secondary_surface_gen: 0,
                    bound_dot_state: 0,
                    fading: false,
                });
            } else {
                break;
            }
        }
        self.slot_visuals.truncate(self.slots.len());

        for sv in &mut self.slot_visuals {
            for (node, surface) in [
                (&mut sv.bg, &self.icon_bubble),
                (&mut sv.active_tile, &self.active_tile),
                (&mut sv.attention_tile, &self.attention_tile),
            ] {
                if let Some(surface) = surface {
                    if node.is_none() {
                        match self.dcomp.create_node() {
                            Ok(created) => *node = Some(created),
                            Err(error) => {
                                dcomp::log_graphics_error(
                                    "Slot overlay node creation failed",
                                    &error,
                                );
                            }
                        }
                    }
                    if let Some(node) = node {
                        node.set_content(Some(surface));
                    }
                } else {
                    *node = None;
                }
            }
        }
        let count = visible_tray_pin_count_with(
            &self.settings,
            self.slots.len(),
            self.mon_w_dips(),
            self.size_profile(),
        )
        .min(self.active_tray_pins.len());
        self.tray_pin_visuals.truncate(count);
        if self.hovered_tray_pin.is_some_and(|index| index >= count) {
            self.hovered_tray_pin = None;
        }
        while self.tray_pin_visuals.len() < count {
            let (Ok(bg), Ok(icon), Ok(glyph), Ok(backdrop)) = (
                self.dcomp.create_node(),
                self.dcomp.create_node(),
                self.dcomp.create_node(),
                self.dcomp.create_node(),
            ) else {
                break;
            };
            bg.hide();
            icon.hide();
            icon.add_child(&backdrop);
            icon.add_child(&glyph);
            self.tray_pin_visuals.push(TrayPinVisual {
                bg,
                icon,
                glyph,
                backdrop,
                source: String::new(),
                live_key: String::new(),
                has_icon: false,
                bound_surface_gen: 0,
                label: String::new(),
                hover_scale: 1.0,
                hover_vel: 0.0,
                press_scale: 1.0,
                press_vel: 0.0,
            });
        }
        // Desired child lists, bottom to top. Identical to the old attach order,
        // but reconciled: unchanged entries are never detached or re-added.
        let mut root: Vec<&VisualNode> = Vec::with_capacity(15);
        root.push(&self.pill.left);
        root.push(&self.pill.center);
        root.push(&self.pill.right);
        if let Some(pill) = &self.pill_tray {
            root.push(&pill.left);
            root.push(&pill.center);
            root.push(&pill.right);
        }
        root.push(&self.edit_under);
        root.push(&self.pill_scroll_container);
        root.push(&self.scroll_container);
        root.push(&self.scroll_prev_node);
        root.push(&self.scroll_next_node);
        root.push(&self.edit_shadow);
        root.push(&self.drag_ghost);
        root.push(&self.tooltip_node);
        root.push(&self.edit_root);

        let mut pill: Vec<&VisualNode> = Vec::with_capacity(24);
        for i in 0..ShellButton::ALL.len() {
            pill.push(&self.shell_bgs[i]);
            pill.push(&self.shell_icons[i]);
        }
        pill.push(&self.divider);
        for wv in &self.widget_visuals {
            pill.push(&wv.bg);
            if let Some(ambient) = &wv.media_ambient {
                pill.push(&ambient.clip_node);
            }
            if let Some(live) = &wv.live_ambient {
                pill.push(&live.anchor);
            }
            pill.push(&wv.node);
        }
        for sv in &self.stack_visuals {
            // Backdrop stays inside the rounded pill clip; the folder icon lives in
            // the headroom-capable container so magnification can lift it.
            pill.push(&sv.bg);
        }
        pill.push(&self.widget_divider);
        for pin in &self.tray_pin_visuals {
            pill.push(&pin.bg);
            pill.push(&pin.icon);
        }
        pill.push(&self.tray_bg);
        pill.push(&self.tray_node);
        pill.push(&self.keyboard_focus_pill_node);

        let mut scroll: Vec<&VisualNode> = Vec::with_capacity(self.slot_visuals.len() * 8 + 8);
        for sv in &self.slot_visuals {
            for node in [&sv.bg, &sv.active_tile, &sv.attention_tile]
                .into_iter()
                .flatten()
            {
                scroll.push(node);
            }
            // Secondary group-member icon sits behind the primary icon in z-order.
            if let Some(sec) = &sv.secondary_icon {
                scroll.push(sec);
            }
            for cell in &sv.mosaic_cells {
                if let Some(node) = &cell.icon {
                    scroll.push(node);
                }
            }
            scroll.push(&sv.icon);
            scroll.push(&sv.dot);
            if let Some(badge) = &sv.badge {
                scroll.push(badge);
            }
        }
        // After the slots and above every mosaic icon in z-order.
        for sv in &self.slot_visuals {
            if let Some(badge) = &sv.group_overflow_badge {
                scroll.push(badge);
            }
        }
        for sv in &self.stack_visuals {
            scroll.push(&sv.icon);
        }
        // With the app icons, so magnification can rise above the pill.
        scroll.push(&self.bin_bg);
        scroll.push(&self.bin_node);
        scroll.push(&self.keyboard_focus_scroll_node);

        self.root_children
            .reconcile(&self.dcomp, &self.dcomp.root, &root);
        self.pill_scroll_children
            .reconcile(&self.dcomp, &self.pill_scroll_container.visual, &pill);
        self.scroll_children
            .reconcile(&self.dcomp, &self.scroll_container.visual, &scroll);
        // Any structural rebuild invalidates the frozen resting layout.
        self.hover_rest_sm = None;
    }

    /// Reconciles `stack_visuals` with `settings.stack_folders`, reusing the
    /// DComp nodes of folders that stay. Independent docks retain their folder stacks.
    pub(crate) fn sync_stack_visuals(&mut self) {
        let desired: Vec<String> = if self.light_strip && self.settings.mirror_main_dock {
            Vec::new()
        } else {
            self.settings
                .stack_folders
                .iter()
                .map(|path| path.trim())
                .filter(|path| !path.is_empty())
                .map(str::to_owned)
                .collect()
        };
        let same = self.stack_visuals.len() == desired.len()
            && self
                .stack_visuals
                .iter()
                .zip(desired.iter())
                .all(|(sv, path)| sv.path == *path);
        if same {
            return;
        }
        let mut previous = std::mem::take(&mut self.stack_visuals);
        for path in desired {
            if let Some(pos) = previous.iter().position(|sv| sv.path == path) {
                self.stack_visuals.push(previous.remove(pos));
                continue;
            }
            let (Ok(bg), Ok(icon), Ok(glyph), Ok(backdrop)) = (
                self.dcomp.create_node(),
                self.dcomp.create_node(),
                self.dcomp.create_node(),
                self.dcomp.create_node(),
            ) else {
                break;
            };
            bg.hide();
            icon.hide();
            icon.add_child(&backdrop);
            icon.add_child(&glyph);
            self.stack_visuals.push(StackVisual {
                order_token: format!("stack:{path}"),
                slide_x: 0.0,
                slide_vel_x: 0.0,
                label: layout::stack_label(&path),
                path,
                bg,
                icon,
                glyph,
                backdrop,
                bound_source: String::new(),
                bound_has_icon: false,
                bound_surface_gen: 0,
                scale: 1.0,
                scale_velocity: 0.0,
                press_scale: 1.0,
                press_vel: 0.0,
            });
        }
        self.folder_snapshots.prune(&self.settings.stack_folders);
        let count = self.stack_visuals.len();
        if self.hovered_stack.is_some_and(|index| index >= count) {
            self.hovered_stack = None;
        }
        if self.pressed_stack.is_some_and(|index| index >= count) {
            self.pressed_stack = None;
        }
    }

    /// The chips this dock shows: [`Self::expanded_dock_widgets`] after the visibility
    /// rules and with one chip per rotating group.
    pub(crate) fn configured_dock_widgets(&self) -> Vec<widgets::WidgetDescriptorHandle> {
        self.personalized_widgets(self.expanded_dock_widgets())
    }

    /// Visible dock widgets in `settings.widget_order` (canonical, case-insensitive),
    /// unlisted widgets keeping their catalog order.
    pub(super) fn expanded_dock_widgets(&self) -> Vec<widgets::WidgetDescriptorHandle> {
        let active: Vec<widgets::WidgetDescriptorHandle> = self
            .effective
            .active_widgets
            .as_deref()
            .unwrap_or_default()
            .iter()
            .filter(|wd| {
                // A secondary light strip reserves shelf space but carries no
                // widget cards; `secondary_widgets = false` suppresses them on
                // any secondary dock. Island-only placement can also suppress them.
                // `active_widgets` already applies the Settings toggles (Media
                // included), so there is no second `show_media` gate here.
                (!self.light_strip
                    || dynamic_island::is_widget_explicitly_placed_on_dock(
                        &self.settings,
                        wd.id.as_ref(),
                        &self.all_monitors,
                        &self.monitor.device_name,
                    ))
                    && (!self.is_secondary
                        || self.settings.secondary_widgets
                        || dynamic_island::is_widget_explicitly_placed_on_dock(
                            &self.settings,
                            wd.id.as_ref(),
                            &self.all_monitors,
                            &self.monitor.device_name,
                        ))
                    && (wd.id != "media"
                        || !widgets::media_hide_when_idle(&self.settings)
                        || self.widget_runtime.media_recently_present())
                    && dynamic_island::is_widget_visible_on_dock(
                        &self.settings,
                        wd.id.as_ref(),
                        &self.all_monitors,
                        &self.monitor.device_name,
                    )
            })
            .cloned()
            .collect();
        let ids: Vec<&str> = active.iter().map(|wd| wd.id.as_ref()).collect();
        let ordered = layout::apply_widget_order(&ids, &self.settings.widget_order)
            .into_iter()
            .filter_map(|id| active.iter().find(|wd| wd.id == id).cloned())
            .collect();
        // One chip per configured instance (currency pair, World Clock city, …),
        // right after the primary chip.
        let mut instance_cache = self.widget_instance_cache.borrow_mut();
        let expanded = widgets::registry::expand_widget_instances_with_cache(
            ordered,
            &self.settings,
            &mut instance_cache,
        );
        // One chip per connected email account when more than one is connected.
        let mut chips = widgets::registry::expand_email_dock_instances_with_cache(
            expanded,
            widgets::email_display_account_count(&self.widget_runtime.email_activity),
            &mut instance_cache,
        );
        let hidden = self.settings.hidden_email_accounts();
        if !hidden.is_empty() {
            let accounts =
                widgets::email_activity_display_from_shared(&self.widget_runtime.email_activity)
                    .accounts;
            widgets::retain_shown_email_chips(&mut chips, &accounts, &hidden);
        }
        chips
    }

    pub(crate) fn ordered_dock_widgets(&self) -> Vec<widgets::WidgetDescriptorHandle> {
        let configured = self.configured_dock_widgets();
        super::widget_overflow::route_widgets(self, configured)
    }

    /// Chip width when fully expanded.
    pub(crate) fn widget_open_width_for(&self, id: &str) -> f32 {
        self.widget_open_width_for_spec(id, None)
    }

    /// [`Self::widget_open_width_for`] reusing an already-built chip spec.
    fn widget_open_width_for_spec(&self, id: &str, spec: Option<&dcomp::WidgetChipSpec>) -> f32 {
        if layout::is_vertical(effective_edge(&self.settings)) {
            return 60.0;
        }
        self.widget_full_width_for_spec(id, spec)
            * self.widget_shrink.get(id).copied().unwrap_or(1.0)
    }

    /// Pointer changes do not invalidate measurements or the runtime snapshot.
    /// A pressed chip also reads the hovered sub-control.
    pub(crate) fn repaint_widget_interaction(
        &mut self,
        previous: Option<&str>,
        pressed: Option<&str>,
    ) {
        if dynamic_island::is_modal_flyout_active() {
            return;
        }
        for index in 0..self.widget_visuals.len() {
            let id = self.widget_visuals[index].id.as_str();
            if Some(id) == previous
                || self.hovered_widget.as_deref() == Some(id)
                || Some(id) == pressed
            {
                self.paint_dock_widget_chip(index);
            }
        }
        self.sync_chip_expand();
    }

    /// Draws widget `index` if its content, size or interaction changed since
    /// its last surface. Returns `true` when it was redrawn.
    pub(crate) fn paint_dock_widget_chip(&mut self, index: usize) -> bool {
        let Some(spec) = self
            .widget_visuals
            .get(index)
            .map(|wv| self.dock_spec(wv.id.as_str()))
        else {
            return false;
        };
        self.paint_dock_widget_chip_with_spec(index, &spec)
    }

    /// [`Self::paint_dock_widget_chip`] with the chip spec already built by the
    /// refresh pass, so measurement and painting share one spec per widget.
    fn paint_dock_widget_chip_with_spec(
        &mut self,
        index: usize,
        spec: &dcomp::WidgetChipSpec,
    ) -> bool {
        let widget_h = self.size_profile().cell;
        let vertical = layout::is_vertical(effective_edge(&self.settings));
        let fit = self.widget_fit_scale();
        let chrome = dcomp::ChipChrome::for_dock(&self.settings);
        let Some(wv) = self.widget_visuals.get(index) else {
            return false;
        };
        let id = wv.id.as_str();
        let interaction = if self.pressed_widget.as_deref() == Some(id) {
            WidgetInteraction::Pressed(self.hovered_widget_sub)
        } else if self.hovered_widget.as_deref() == Some(id) {
            WidgetInteraction::Hovered(self.hovered_widget_sub)
        } else if let Some(button) = self.focused_button(id) {
            WidgetInteraction::Hovered(Some(button))
        } else {
            WidgetInteraction::Idle
        };
        let mut mesh_changed = false;
        let width_dips = wv.width_dips;
        let visible = self.widget_anim_gate_open();
        if let Some(live) = &mut self.widget_visuals[index].live_ambient {
            let source = spec.dock_live_ambient(vertical);
            let palette = source.map(|s| s.palette);
            let mode = dynamic_island::live_ambient_mode(
                source,
                &self.settings,
                visible && !win32::forced_colors_enabled(),
                win32::client_area_animations_enabled(),
            );
            let (w, h) = if vertical {
                (widget_h, width_dips)
            } else {
                (width_dips, widget_h)
            };
            let mesh = &mut live.mesh;
            mesh_changed =
                mesh.bound_mode != mode || (mode.is_active() && mesh.bound_palette != palette);
            if mode.is_active() {
                let radius = dcomp::live_chip_radius(chrome, vertical, h / fit) * fit;
                mesh.sync_and_position(
                    &self.dcomp,
                    palette,
                    mode,
                    0.0,
                    0.0,
                    (w * self.dpi).round(),
                    (h * self.dpi).round(),
                    radius * self.dpi,
                );
            } else if mesh_changed {
                mesh.hide_and_pause();
            }
        }
        if let dcomp::WidgetChipSpec::Clock { second, .. } = spec {
            let animate = self.widget_visuals[index]
                .clock_hand
                .needs_motion_check(*second)
                && self.clock_hand_motion_enabled();
            if self.widget_visuals[index]
                .clock_hand
                .observe(*second, animate)
            {
                self.wakes.set_at(
                    super::wake_scheduler::WakeSource::ClockHand,
                    Instant::now() + ClockHandMotion::STEP_INTERVAL,
                );
                self.arm_wake_timer();
            }
        }
        let paint = self.chip_paint(&self.settings);
        let redrawn = paint.repaint(
            &self.dcomp,
            &mut self.widget_visuals[index],
            spec,
            interaction,
            &mut self.widget_key_scratch,
        );
        if redrawn
            && self.animations_effective()
            && crate::widgets::registry::canonical_widget_id(self.widget_visuals[index].id.as_str())
                == "worldclock"
            && dcomp::flip_clock_anim_active(Instant::now())
        {
            self.ensure_animation();
        }
        redrawn || mesh_changed
    }

    /// Snapshot of widget `index` for the cross-surface drag ghost: the same
    /// spec, size, chrome and theme inputs its live chip is painted with.
    pub(crate) fn widget_ghost_frame(
        &self,
        index: usize,
    ) -> Option<crate::dock::widget_drag_ghost::WidgetGhostFrame> {
        use crate::dock::widget_drag_ghost::{WidgetGhostContent, WidgetGhostFrame};

        let widget = self.widget_visuals.get(index)?;
        let vertical = layout::is_vertical(effective_edge(&self.settings));
        let cell = self.size_profile().cell;
        let fit = if vertical {
            1.0
        } else {
            self.widget_fit_scale()
        };
        // `monitor.dpi_scale` already includes the per-display Dock scale.
        let dock_scale =
            (self.settings.display_dock_scale(self.monitor.settings_id()) as f32).max(0.1);
        let grab = self.widget_drag.map_or(0.0, |drag| drag.grab_offset_x);
        let grab_offset_dips = if vertical {
            (0.0, grab)
        } else if layout::rtl_horizontal(layout::DockAxis::Horizontal) {
            (-grab, 0.0)
        } else {
            (grab, 0.0)
        };
        Some(WidgetGhostFrame {
            grab_offset_dips,
            widget_id: crate::widgets::registry::canonical_widget_id(widget.id.as_str()).to_owned(),
            content: WidgetGhostContent::Chip {
                spec: self.dock_spec(widget.id.as_str()),
                vertical,
            },
            size_dips: if vertical {
                (cell, widget.width_dips)
            } else {
                (widget.width_dips, cell)
            },
            dpi: self.dpi,
            raw_dpi: (self.monitor.dpi_scale / dock_scale).max(0.1),
            fit,
            is_dark: personalize::chip_is_dark(&widget.id, &self.settings, self.is_dark),
            skin: dcomp::ChipSkin {
                chrome: dcomp::ChipChrome::for_dock(&self.settings),
                glass: personalize::chip_glass(&widget.id, &self.settings),
            },
            border_rgb: self
                .settings
                .widget_border_color
                .as_deref()
                .and_then(design::parse_hex_rgb),
            border_width_dips: self.settings.widget_border_thickness.clamp(0.0, 8.0) as f32,
            settings: self.settings.clone(),
        })
    }

    /// Snapshot of the loaded app icon for the global cross-monitor drag
    /// popup. The source icon bytes are already retained by the icon surface,
    /// so starting the popup never performs extraction or disk I/O.
    pub(crate) fn app_ghost_frame(
        &self,
        index: usize,
        grab_offset_x: f32,
    ) -> Option<crate::dock::widget_drag_ghost::AppGhostFrame> {
        use crate::dock::widget_drag_ghost::AppGhostFrame;

        let slot = self.slots.get(index)?;
        let key = slot_icon_key(slot)?;
        let icon = self.displayed_icon_art(key.as_ref())?;
        let vertical = layout::is_vertical(effective_edge(&self.settings));
        let dock_scale =
            (self.settings.display_dock_scale(self.monitor.settings_id()) as f32).max(0.1);
        Some(AppGhostFrame {
            icon,
            size_dips: (self.size_profile().cell * 1.14).max(1.0),
            dpi: self.dpi,
            raw_dpi: (self.monitor.dpi_scale / dock_scale).max(0.1),
            grab_offset_dips: if vertical {
                (0.0, grab_offset_x)
            } else if layout::rtl_horizontal(layout::DockAxis::Horizontal) {
                (-grab_offset_x, 0.0)
            } else {
                (grab_offset_x, 0.0)
            },
            source_hwnd: self.hwnd,
        })
    }

    /// Live chip width before any ShrinkPriority overflow compaction.
    pub(crate) fn widget_full_width_for(&self, id: &str) -> f32 {
        self.widget_full_width_for_spec(id, None)
    }

    /// [`Self::widget_full_width_for`] reusing an already-built chip spec. The
    /// refresh pass measures and paints from one spec per widget; callers
    /// without a spec (overflow routing, a widget-set rebuild) fall back to
    /// building it here, only for the widgets whose width actually reads it.
    fn widget_full_width_for_spec(&self, id: &str, spec: Option<&dcomp::WidgetChipSpec>) -> f32 {
        let expanded = (spec.is_none() && self.chip_has_tail(id)).then(|| self.dock_spec(id));
        let spec = spec.or(expanded.as_ref());
        let tail = spec.map_or(0.0, |spec| self.chip_tail_dips(spec));
        self.chip_body_full_width(id, spec.map(dcomp::WidgetChipSpec::body)) + tail
    }

    /// Room the details of an expanded chip take on this dock.
    fn chip_tail_dips(&self, spec: &dcomp::WidgetChipSpec) -> f32 {
        self.dcomp.chip_extension_width(spec) * self.widget_fit_scale()
    }

    /// Whether anything follows chip `id`: its details while it is expanded, or the button
    /// that opens them.
    fn chip_has_tail(&self, id: &str) -> bool {
        self.widget_runtime.expanded_chip.as_deref() == Some(id)
            || widgets::personalize::has_closed_tail(&self.settings, id)
    }

    /// [`Self::chip_tail_dips`] of chip `id`, without building the spec of a chip that has
    /// no tail.
    pub(crate) fn expanded_tail_dips(&self, id: &str) -> f32 {
        if self.chip_has_tail(id) {
            self.chip_tail_dips(&self.dock_spec(id))
        } else {
            0.0
        }
    }

    /// Width of the chip without expanded details.
    fn chip_body_full_width(&self, id: &str, spec: Option<&dcomp::WidgetChipSpec>) -> f32 {
        if let Some(width) = self.composed_chip_width(id, spec) {
            return width * self.widget_fit_scale();
        }
        let width = self.widget_runtime.widget_width_dips_for_density(
            id,
            &self.settings,
            self.effective.widget_density(id),
        );
        let measured_with_spec = |measure: &dyn Fn(&dcomp::WidgetChipSpec) -> f32| -> f32 {
            match spec {
                Some(spec) => measure(spec),
                None => measure(&self.dock_spec(id)),
            }
        };
        let width = if widgets::LivePlatform::from_widget_id(id).is_some() {
            measured_with_spec(&|spec| {
                self.dcomp
                    .live_pill_width(spec)
                    .map(|measured| (measured * self.effective.widget_density(id)).max(160.0))
                    .or_else(|| self.dcomp.dock_count_chip_width(spec))
                    .unwrap_or(width)
            })
        } else if id == "clock" {
            measured_with_spec(&|spec| self.dcomp.dock_clock_min_width(spec).unwrap_or(width))
        } else if id == "weather" {
            measured_with_spec(&|spec| self.dcomp.dock_weather_width(spec, width))
        } else if self.settings.chip_look(id).is_original()
            && matches!(
                widgets::registry::canonical_widget_id(id),
                "currency" | "crypto" | "stockmarket"
            )
        {
            measured_with_spec(&|spec| self.dcomp.dock_finance_width(spec, width))
        } else if self.animates_awake_chip(id) {
            // Size the chip to its measured label so the switch trails the
            // text at the standard gap instead of the descriptor width,
            // which reserved room for the longest translation.
            measured_with_spec(&|spec| {
                self.dcomp
                    .dock_awake_width(spec, width, self.size_profile().cell)
            })
        } else if opentaskbar_ui::chip_spec::is_content_sized_count_widget(
            widgets::registry::canonical_widget_id(id),
        ) || !self.settings.ai_widget_style(id).appearance.is_original()
            || !self.settings.chip_look(id).is_original()
        {
            measured_with_spec(&|spec| self.dcomp.dock_count_chip_width(spec).unwrap_or(width))
        } else {
            width
        };
        width * self.widget_fit_scale()
    }

    /// Width of a chip whose parts the user arranged or that is expanded right now.
    fn composed_chip_width(&self, id: &str, spec: Option<&dcomp::WidgetChipSpec>) -> Option<f32> {
        use opentaskbar_ui::chip_look::ChipLookData;

        let personal = self.settings.widget_personal(id)?;
        let expanded = self.widget_runtime.expanded_chip.as_deref() == Some(id);
        if personal.layout.is_none() && !(personal.expand && expanded) {
            return None;
        }
        let measure = |spec: &dcomp::WidgetChipSpec| {
            // A chip without parts to arrange, such as a signed-out inbox, stays as it is.
            matches!(
                spec,
                dcomp::WidgetChipSpec::Styled {
                    data: ChipLookData::Composed(_),
                    ..
                }
            )
            .then(|| self.dcomp.dock_count_chip_width(spec))
            .flatten()
        };
        match spec {
            Some(spec) => measure(spec),
            None => measure(&self.dock_spec(id)),
        }
    }

    /// Whether `id` is a Keep Awake chip that eases its own width and content. The opt-in
    /// looks resize like every other widget.
    pub(crate) fn animates_awake_chip(&self, id: &str) -> bool {
        widgets::registry::canonical_widget_id(id) == "awake"
            && (self.settings.chip_look(id).is_original() || self.chip_is_arranged(id))
    }

    /// Whether `id` is a Power Mode chip that moves its own needle and width.
    pub(crate) fn animates_power_mode_chip(&self, id: &str) -> bool {
        widgets::registry::canonical_widget_id(id) == "powermode"
    }

    /// Whether the chip at `index` eases to the width of `spec` by itself instead of
    /// resizing together with its neighbours. An arranged chip does so only while what it
    /// shows changes; arranging it is a resize like any other.
    pub(crate) fn eases_own_width(&self, index: usize, spec: &dcomp::WidgetChipSpec) -> bool {
        use opentaskbar_ui::chip_spec::{AwakeVisualState, PowerModeVisualState};

        let Some(wv) = self.widget_visuals.get(index) else {
            return false;
        };
        let always = !self.chip_is_arranged(&wv.id);
        if self.animates_awake_chip(&wv.id) {
            self.awake_motion_enabled()
                && (always
                    || wv.awake_anim.is_some()
                    || wv.awake_state.is_some()
                        && wv.awake_state != AwakeVisualState::from_spec(spec.unstyled()))
        } else {
            self.animates_power_mode_chip(&wv.id)
                && self.power_mode_motion_enabled()
                && (always
                    || wv.power_mode_anim.is_some()
                    || wv.power_mode_state.is_some()
                        && wv.power_mode_state != PowerModeVisualState::from_spec(spec.unstyled()))
        }
    }

    fn clock_min_width_dips(&self) -> Option<f32> {
        self.dcomp.dock_clock_min_width(&self.dock_spec("clock"))
    }

    fn clock_min_width_from(&self, specs: &[dcomp::WidgetChipSpec]) -> Option<f32> {
        let index = self.widget_visuals.iter().position(|wv| wv.id == "clock")?;
        self.dcomp.dock_clock_min_width(specs.get(index)?)
    }

    /// Visible pill thickness for this monitor.
    pub(crate) fn effective_pill_height(&self) -> f32 {
        effective_pill_height_for(&self.settings, &self.effective)
    }

    /// See [`design::widget_fit_scale`].
    pub(crate) fn widget_fit_scale(&self) -> f32 {
        if layout::is_vertical(effective_edge(&self.settings)) {
            return 1.0;
        }
        design::widget_fit_scale(self.effective_pill_height())
    }

    /// Recomputes ShrinkPriority compaction from the resting overflow. Widgets that do
    /// not fit the available pill width compact lowest-priority first (`ShrinkPriority`
    /// bias), before the dock falls back to scroll chevrons. Reuse the same
    /// text measurements to size the surfaces and detect reflow.
    pub(crate) fn measured_widget_widths(&mut self) -> Vec<f32> {
        self.measured_widget_widths_with(None)
    }

    /// One chip spec per widget for the current refresh pass. The width, paint
    /// and awake passes all read from this instead of rebuilding the same spec
    /// from unchanged runtime state.
    fn chip_spec_pass(&self) -> Vec<dcomp::WidgetChipSpec> {
        chip_specs_for_pass(self.widget_visuals.iter().map(|wv| wv.id.as_str()), |id| {
            self.dock_spec(id)
        })
    }

    fn measured_widget_widths_with(&mut self, specs: Option<&[dcomp::WidgetChipSpec]>) -> Vec<f32> {
        let vertical = layout::is_vertical(effective_edge(&self.settings));
        // Keep the hot-path measurement vector indexed by the existing visual
        // tree. IDs are only borrowed when shrink priorities must be resolved,
        // so an animation refresh does not clone every dynamic widget ID.
        let mut full: Vec<_> = self
            .widget_visuals
            .iter()
            .enumerate()
            .map(|(index, wv)| {
                if vertical {
                    60.0
                } else if let Some(spec) = specs.and_then(|specs| specs.get(index)) {
                    self.widget_full_width_for_spec(wv.id.as_str(), Some(spec))
                } else {
                    self.widget_full_width_for(wv.id.as_str())
                }
            })
            .collect();
        self.hold_group_widths(&mut full);
        let next = if vertical
            || self.widget_visuals.is_empty()
            || layout::themed_full_width_active(&self.settings)
            || layout::split_island_capsule(&self.settings)
        {
            // The capsule widget island keeps its natural widths. If the
            // padded strip exceeds the viewport, scroll the strip instead.
            HashMap::new()
        } else {
            let full_sum: f32 = full.iter().sum();
            let current_sum: f32 = self.widget_visuals.iter().map(|wv| wv.width_dips).sum();
            let fit = self.widget_fit_scale();
            let natural = self.rest_content_width_at(Instant::now()) - current_sum + full_sum;
            let overflow = natural - self.content_span_limit();
            if !widget_needs_shrink(overflow) {
                self.widget_shrink.clear();
                return full;
            }
            let indexed_widths: Vec<_> = self
                .widget_visuals
                .iter()
                .map(|wv| wv.id.as_str())
                .zip(full.iter().copied())
                .collect();
            let shrinkable = widget_shrink_candidates(&self.settings, &indexed_widths);
            let clock_min_width = if shrinkable.iter().any(|(id, _)| *id == "clock") {
                match specs {
                    Some(specs) => self.clock_min_width_from(specs).unwrap_or(0.0),
                    None => self.clock_min_width_dips().unwrap_or(0.0),
                }
            } else {
                0.0
            };
            widget_shrink_factors(
                &shrinkable,
                overflow,
                self.settings.shrink_priority_bias(),
                fit,
                clock_min_width,
            )
        };
        // Preserve owned keys across refreshes. The calculation borrows visual IDs
        // and only a newly compacted widget needs an owned key.
        self.widget_shrink
            .retain(|id, _| next.contains_key(id.as_str()));
        for (id, factor) in next {
            if let Some(current) = self.widget_shrink.get_mut(id) {
                *current = factor;
            } else {
                self.widget_shrink.insert(id.to_owned(), factor);
            }
        }
        for (widget, width) in self.widget_visuals.iter().zip(&mut full) {
            *width *= self
                .widget_shrink
                .get(widget.id.as_str())
                .copied()
                .unwrap_or(1.0);
        }
        full
    }

    /// Widest content the pill takes before its widgets shrink.
    pub(super) fn content_span_limit(&self) -> f32 {
        let mon_w = self.mon_w_dips();
        self.effective
            .width_dips
            .map_or(mon_w - 16.0, |w| w.min(mon_w - 16.0))
            .max(200.0)
    }

    /// Reconciles `widget_visuals` with the enabled widgets. Returns `true` when
    /// the set changed (the visual tree was rebuilt), so callers re-size the window.
    pub(crate) fn sync_widget_visuals(&mut self) -> bool {
        let active = self.ordered_dock_widgets();
        let places = self.rotation_places(&active);
        let same = self.widget_visuals.len() == active.len()
            && self
                .widget_visuals
                .iter()
                .zip(active.iter())
                .all(|(v, d)| v.id == d.id.as_ref());
        if same || self.swap_rotated_chips(&active, &places) {
            self.adopt_rotation_places(&places);
            return false;
        }
        // Chips that stay keep their nodes, painted surface and motion: a reload
        // under an open menu cannot repaint, so a rebuilt chip would show blank.
        let ids: Vec<&str> = active.iter().map(|wd| wd.id.as_ref()).collect();
        let kept = reuse_by_id(std::mem::take(&mut self.widget_visuals), &ids, |visual| {
            visual.id.as_str()
        });
        *self.tray_order_cache.get_mut() = None;
        self.effective.window.set(None);
        let places = places.into_iter().chain(std::iter::repeat(None));
        for ((wd, kept), place) in active.iter().zip(kept).zip(places) {
            let (rotation_group, order_token) = place.map_or_else(
                || (None, personalize::widget_order_token(wd.id.as_ref())),
                |(group, token)| (Some(group), token),
            );
            if let Some(mut visual) = kept {
                visual.rotation_group = rotation_group;
                visual.order_token = order_token;
                self.widget_visuals.push(visual);
                continue;
            }
            let (bg, node) = match (self.dcomp.create_node(), self.dcomp.create_node()) {
                (Ok(bg), Ok(node)) => (bg, node),
                (Err(error), _) | (_, Err(error)) => {
                    dcomp::log_graphics_error(
                        "Widget visual node creation failed",
                        format_args!("(id={}): {error}", wd.id),
                    );
                    continue;
                }
            };
            {
                bg.hide();
                let open = self.widget_open_width_for(wd.id.as_ref());
                let width_dips = open;
                let media_ambient = if wd.id == "media" {
                    MediaAmbientVisuals::new(&self.dcomp).map(Box::new)
                } else {
                    None
                };
                let awake_state = if widgets::registry::canonical_widget_id(wd.id.as_ref())
                    == "awake"
                {
                    let spec =
                        self.widget_runtime
                            .chip_spec(wd.id.as_ref(), &self.settings, self.is_dark);
                    opentaskbar_ui::chip_spec::AwakeVisualState::from_spec(&spec)
                } else {
                    None
                };
                let power_mode_state = if widgets::registry::canonical_widget_id(wd.id.as_ref())
                    == "powermode"
                {
                    let spec =
                        self.widget_runtime
                            .chip_spec(wd.id.as_ref(), &self.settings, self.is_dark);
                    opentaskbar_ui::chip_spec::PowerModeVisualState::from_spec(&spec)
                } else {
                    None
                };
                let wireless_state = if widgets::registry::canonical_widget_id(wd.id.as_ref())
                    == "bluetoothbattery"
                {
                    WirelessChipSnapshot::from_spec(&self.dock_spec(wd.id.as_ref()))
                } else {
                    None
                };
                let tail_dips = self.expanded_tail_dips(wd.id.as_ref());
                self.widget_visuals.push(WidgetVisual {
                    order_token,
                    slide_x: 0.0,
                    slide_vel_x: 0.0,
                    id: wd.id.to_string(),
                    width_dips,
                    tail_dips,
                    awake_state,
                    awake_anim: None,
                    power_mode_state,
                    power_mode_anim: None,
                    wireless_state,
                    wireless_anim: None,
                    clock_hand: ClockHandMotion::default(),
                    bg,
                    media_ambient,
                    live_ambient: widgets::LivePlatform::from_widget_id(wd.id.as_ref())
                        .and_then(|_| DockLiveAmbient::new(&self.dcomp, &node)),
                    node,
                    surface: None,
                    last_key: String::new(),
                    glass_hover: None,
                    pulsing: false,
                    rotation_group,
                });
            }
        }
        self.rebuild_visual_tree();
        self.sync_power_mode_watcher();
        true
    }

    /// `true` when `stack_visuals` no longer mirrors `settings.stack_folders`.
    /// Stacks are only re-synced inside `rebuild_visual_tree`, so a settings
    /// reload that adds/removes a folder must rebuild before sizing the window.
    pub(crate) fn stack_visuals_stale(&self) -> bool {
        let desired = if self.light_strip && self.settings.mirror_main_dock {
            Vec::new()
        } else {
            self.settings
                .stack_folders
                .iter()
                .map(|path| path.trim())
                .filter(|path| !path.is_empty())
                .collect::<Vec<_>>()
        };
        desired.len() != self.stack_visuals.len()
            || desired
                .iter()
                .zip(self.stack_visuals.iter())
                .any(|(path, sv)| sv.path != *path)
    }

    /// `true` when `tray_pin_visuals` no longer matches the visible tray-pin
    /// count for the current settings. Like stacks, tray pins are only resized
    /// inside `rebuild_visual_tree`, so a reload that adds/removes a pin (or
    /// hides the tray button) must rebuild before `update_tray_pin_visuals`
    /// walks the visuals against the pinned-apps list.
    pub(crate) fn tray_pin_visuals_stale(&self) -> bool {
        tray_pin_visual_count_stale_with(
            self.tray_pin_visuals.len(),
            &self.settings,
            self.slots.len(),
            self.mon_w_dips(),
            self.size_profile(),
        )
    }

    /// Index of the dock clock chip while it shows seconds (digital seconds or analog second hand).
    pub(crate) fn seconds_clock_index(&self) -> Option<usize> {
        let analog_second_hand = self
            .settings
            .insight_enabled(opentaskbar_core::settings::WidgetInsight::ClockSecondHand)
            && self.settings.clock_appearance.resolved()
                == opentaskbar_core::settings::ClockAppearance::AnalogDial;
        if !self.settings.clock_show_seconds && !analog_second_hand {
            return None;
        }
        self.widget_visuals.iter().position(|wv| wv.id == "clock")
    }

    /// Arms the seconds clock for just after the next wall-clock second, so
    /// a seconds clock ticks in step with the system clock; disarms it when no
    /// seconds clock is shown or the dock is not visible.
    pub(crate) fn sync_clock_second_timer(&mut self) {
        let source = super::wake_scheduler::WakeSource::ClockSecond;
        if self.is_suspended()
            || self.target_hidden
            || self.fullscreen_on_own_monitor
            || self.seconds_clock_index().is_none()
        {
            self.wakes.cancel(source);
            self.wakes
                .cancel(super::wake_scheduler::WakeSource::ClockHand);
            for wv in &mut self.widget_visuals {
                if wv.id == "clock" {
                    wv.clock_hand.finish();
                }
            }
            self.arm_wake_timer();
            return;
        }
        // Measured on the clock the chip reads (`GetLocalTime`, which only moves
        // with the ~15.6 ms system tick). The precise clock used before could be
        // a few ms into the next second while `GetLocalTime` still showed the old
        // one: the repaint drew the old second again and the timer then waited a
        // whole second, so one second was shown twice and the next one skipped.
        let mut now = windows_sys::Win32::Foundation::SYSTEMTIME::default();
        // SAFETY: GetLocalTime fills the SYSTEMTIME on the stack.
        unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&raw mut now) };
        let delay = clock_second_delay_ms(u32::from(now.wMilliseconds));
        self.wakes.set_at(
            source,
            Instant::now() + Duration::from_millis(u64::from(delay)),
        );
        self.arm_wake_timer();
    }

    /// Fires the opted-in toast and chip blink once when a watched 5-hour AI
    /// quota window resets. Returns `true` when the blinking set changed.
    pub(crate) fn check_ai_quota_resets(&mut self) -> bool {
        use crate::widgets::telemetry::{
            AI_SESSION_PROVIDERS, ai_provider_meta, ai_reset_blink_enabled,
            ai_reset_notify_enabled, unix_now_ms,
        };
        let alerts_before = self.ai_reset_alerts.len();
        // Per-widget overrides: a disabled provider neither fires nor keeps a
        // stale blink, while the others keep working.
        let mut providers = Vec::with_capacity(AI_SESSION_PROVIDERS.len());
        let mut any_enabled = false;
        for provider in AI_SESSION_PROVIDERS {
            let enabled = self.settings.is_widget_enabled(provider);
            let notify = enabled && ai_reset_notify_enabled(&self.settings, provider);
            let blink = enabled && ai_reset_blink_enabled(&self.settings, provider);
            if !blink {
                self.ai_reset_alerts.retain(|id| *id != provider);
            }
            // A disabled provider (or one with both alerts off) must not keep a
            // pending watch, or re-enabling it would fire a stale reset alert.
            if !enabled || (!notify && !blink) {
                self.ai_reset_watches.retain(|(id, _)| *id != provider);
            }
            any_enabled |= notify || blink;
            providers.push((provider, notify, blink));
        }
        if !any_enabled {
            self.ai_reset_watches.clear();
            return self.ai_reset_alerts.len() != alerts_before;
        }
        let now_ms = unix_now_ms();
        for (provider, notify, blink) in providers {
            if !notify && !blink {
                continue;
            }
            let reset_ms = self.widget_runtime.ai_session_reset_ms(provider);
            let index = if let Some(index) = self
                .ai_reset_watches
                .iter()
                .position(|(id, _)| *id == provider)
            {
                index
            } else {
                self.ai_reset_watches
                    .push((provider, crate::widgets::telemetry::AiResetWatch::default()));
                self.ai_reset_watches.len() - 1
            };
            if !self.ai_reset_watches[index].1.observe(reset_ms, now_ms) {
                continue;
            }
            if notify {
                let name = ai_provider_meta(provider).map_or(provider, |meta| meta.name);
                let _ = crate::platform::toast::show_info_toast(&loc::t(
                    loc::Key::AiUsageResetToast.args(&[name]),
                ));
            }
            if blink && !self.ai_reset_alerts.contains(&provider) {
                self.ai_reset_alerts.push(provider);
            }
        }
        self.ai_reset_alerts.len() != alerts_before
    }

    /// Stops the reset blink of the AI usage chip `widget_id`. Returns `true`
    /// when the chip was blinking.
    pub(crate) fn clear_ai_reset_alert(&mut self, widget_id: &str) -> bool {
        let canonical = widgets::canonical_widget_id(widget_id);
        let before = self.ai_reset_alerts.len();
        self.ai_reset_alerts.retain(|id| *id != canonical);
        self.ai_reset_alerts.len() != before
    }

    /// True for a dock that renders no widget at all (see `dock_renders_no_widgets`).
    pub(crate) fn renders_no_widgets(&self) -> bool {
        dock_renders_no_widgets_for_monitor(
            self.light_strip,
            self.is_secondary,
            self.settings.secondary_widgets,
            &self.settings,
            &self.all_monitors,
            &self.monitor.device_name,
        )
    }

    /// Whether this dock drives widget telemetry: it renders widgets, or an overflow
    /// flyout handed it runtime settings. Mirrors the condition in `refresh_widgets`.
    pub(crate) fn polls_widget_telemetry(&self) -> bool {
        !self.renders_no_widgets() || self.overflow_runtime_settings.is_some()
    }

    /// Whether the Keep Awake chip may animate its width and content.
    /// Respects in-app animation toggle, Focus Mode, and OS reduced-motion settings.
    pub(crate) fn awake_motion_enabled(&self) -> bool {
        !layout::is_vertical(effective_edge(&self.settings))
            && layout::resolve_motion_policy(
                self.settings.animations_enabled,
                self.settings.focus_mode,
                win32::client_area_animations_enabled(),
            ) == layout::MotionPolicy::Full
    }

    /// Whether the Power Mode pill may animate its needle and label on external updates.
    /// Strictly gated on visibility (not hidden/suspended) and motion preferences.
    pub(crate) fn power_mode_motion_enabled(&self) -> bool {
        self.awake_motion_enabled()
            && !self.is_suspended()
            && !self.target_hidden
            && self.hide_motion.value < 0.95
    }

    /// Whether the analog clock second hand may glide between seconds.
    /// Gated on horizontal layout, motion settings, visibility and fullscreen cover.
    pub(crate) fn clock_hand_motion_enabled(&self) -> bool {
        self.awake_motion_enabled()
            && !self.is_suspended()
            && !self.target_hidden
            && !self.fullscreen_on_own_monitor
    }

    /// Lazily registers or tears down OS power-setting notifications strictly while
    /// the Power Mode widget is enabled on this dock (or the main Dynamic Island).
    pub(crate) fn sync_power_mode_watcher(&mut self) {
        let on_dock = self
            .widget_visuals
            .iter()
            .any(|wv| widgets::registry::canonical_widget_id(wv.id.as_str()) == "powermode");
        let on_island = !self.is_secondary
            && self.dynamic_island.is_some()
            && self.settings.is_widget_enabled("powermode");
        let needed = (on_dock || on_island) && self.hwnd != 0;
        if needed && self.power_mode_watcher.is_none() {
            let notify_cb = self.widget_runtime.power_mode_live_notify_cb();
            if !self.is_secondary {
                crate::dock::messages::set_power_mode_live_wakeup(Some(Arc::clone(&notify_cb)));
            }
            self.power_mode_watcher = crate::platform::power_mode::PowerModeWatcher::start(
                self.hwnd,
                WM_APP_POWER_MODE_CHANGED,
                Some(notify_cb),
            );
        } else if !needed && self.power_mode_watcher.is_some() {
            self.power_mode_watcher = None;
            if !self.is_secondary {
                crate::dock::messages::set_power_mode_live_wakeup(None);
            }
        }
    }

    /// Extra HWND width reserved while an animating widget chip is growing toward
    /// a wider target, preventing per-frame `SetWindowPos` calls mid-animation.
    pub(crate) fn widget_width_anim_reserve(&self) -> f32 {
        if layout::is_vertical(effective_edge(&self.settings)) {
            return 0.0;
        }
        self.widget_visuals
            .iter()
            .map(|wv| {
                wv.awake_anim
                    .as_ref()
                    .map_or(0.0, |anim| anim.window_reserve(wv.width_dips))
                    + wv.power_mode_anim
                        .as_ref()
                        .map_or(0.0, |anim| anim.window_reserve(wv.width_dips))
            })
            .sum()
    }

    /// Details open and close at once. Only the chip itself eases its width, so a running
    /// transition moves along by the same amount. Returns whether the details changed.
    fn adopt_chip_tail(&mut self, index: usize, spec: &dcomp::WidgetChipSpec) -> bool {
        let tail = self.chip_tail_dips(spec);
        let wv = &mut self.widget_visuals[index];
        let growth = tail - wv.tail_dips;
        if growth == 0.0 {
            return false;
        }
        wv.tail_dips = tail;
        wv.width_dips += growth;
        if let Some(anim) = wv.awake_anim.as_mut() {
            anim.target_width += growth;
        }
        if let Some(anim) = wv.power_mode_anim.as_mut() {
            anim.target_width += growth;
        }
        wv.last_key.clear();
        true
    }

    /// Synchronises the Power Mode pill's smooth needle spring + label crossfade transition.
    pub(crate) fn sync_power_mode_transition(&mut self, index: usize, live_w: f32) -> (bool, bool) {
        let Some(spec) = self
            .widget_visuals
            .get(index)
            .map(|wv| self.dock_spec(wv.id.as_str()))
        else {
            return (false, false);
        };
        self.sync_power_mode_transition_with_spec(index, live_w, &spec)
    }

    /// [`Self::sync_power_mode_transition`] with the chip spec already built.
    fn sync_power_mode_transition_with_spec(
        &mut self,
        index: usize,
        live_w: f32,
        spec: &dcomp::WidgetChipSpec,
    ) -> (bool, bool) {
        let Some(next_state) =
            opentaskbar_ui::chip_spec::PowerModeVisualState::from_spec(spec.unstyled())
        else {
            return (false, false);
        };
        let tail_changed = self.adopt_chip_tail(index, spec);
        let animate = self.eases_own_width(index, spec);
        let wv = &mut self.widget_visuals[index];
        if !animate {
            let changed = (live_w - wv.width_dips).abs() > 0.5
                || wv.power_mode_anim.is_some()
                || wv.power_mode_state.as_ref() != Some(&next_state);
            wv.width_dips = live_w;
            wv.power_mode_anim = None;
            wv.power_mode_state = Some(next_state);
            if changed {
                wv.last_key.clear();
            }
            return (false, changed || tail_changed);
        }
        let mut needs_bounds = tail_changed;
        if let Some(anim) = wv.power_mode_anim.as_mut() {
            if anim.to != next_state || (anim.target_width - live_w).abs() > 0.5 {
                let prev_reserve = anim.window_reserve(wv.width_dips);
                anim.retarget(next_state.clone(), live_w);
                if anim.window_reserve(wv.width_dips) > prev_reserve + 0.5 {
                    needs_bounds = true;
                }
                wv.last_key.clear();
            }
            wv.power_mode_state = Some(next_state);
            return (true, needs_bounds);
        }
        let prev_state = wv
            .power_mode_state
            .clone()
            .unwrap_or_else(|| next_state.clone());
        let started =
            PowerModeChipAnim::begin(prev_state, next_state.clone(), wv.width_dips, live_w, true);
        wv.power_mode_state = Some(next_state);
        if let Some(anim) = started {
            if anim.window_reserve(wv.width_dips) > 0.5 {
                needs_bounds = true;
            }
            wv.power_mode_anim = Some(anim);
            wv.last_key.clear();
            return (true, needs_bounds);
        }
        (false, needs_bounds)
    }

    /// Synchronises the Keep Awake chip's smooth width + content transition against
    /// its latest live target width. Returns `(animating, needs_window_bounds)`.
    pub(crate) fn sync_awake_transition(&mut self, index: usize, live_w: f32) -> (bool, bool) {
        let Some(spec) = self
            .widget_visuals
            .get(index)
            .map(|wv| self.dock_spec(wv.id.as_str()))
        else {
            return (false, false);
        };
        self.sync_awake_transition_with_spec(index, live_w, &spec)
    }

    /// [`Self::sync_awake_transition`] with the chip spec already built.
    fn sync_awake_transition_with_spec(
        &mut self,
        index: usize,
        live_w: f32,
        spec: &dcomp::WidgetChipSpec,
    ) -> (bool, bool) {
        let Some(next_state) =
            opentaskbar_ui::chip_spec::AwakeVisualState::from_spec(spec.unstyled())
        else {
            return (false, false);
        };
        let tail_changed = self.adopt_chip_tail(index, spec);
        let animate = self.eases_own_width(index, spec);
        let wv = &mut self.widget_visuals[index];
        if !animate {
            let changed = (live_w - wv.width_dips).abs() > 0.5 || wv.awake_anim.is_some();
            wv.width_dips = live_w;
            wv.awake_anim = None;
            wv.awake_state = Some(next_state);
            if changed {
                wv.last_key.clear();
            }
            return (false, changed || tail_changed);
        }
        let mut needs_bounds = tail_changed;
        if let Some(anim) = wv.awake_anim.as_mut() {
            if anim.to != next_state || (anim.target_width - live_w).abs() > 0.5 {
                let prev_reserve = anim.window_reserve(wv.width_dips);
                anim.retarget(next_state.clone(), live_w);
                if anim.window_reserve(wv.width_dips) > prev_reserve + 0.5 {
                    needs_bounds = true;
                }
                wv.last_key.clear();
            }
            wv.awake_state = Some(next_state);
            return (true, needs_bounds);
        }
        let prev_state = wv.awake_state.clone().unwrap_or_else(|| next_state.clone());
        let started =
            AwakeChipTransition::begin(prev_state, next_state.clone(), wv.width_dips, live_w, true);
        wv.awake_state = Some(next_state);
        if let Some(anim) = started {
            if anim.window_reserve(wv.width_dips) > 0.5 {
                needs_bounds = true;
            }
            wv.awake_anim = Some(anim);
            wv.last_key.clear();
            return (true, needs_bounds);
        }
        (false, needs_bounds)
    }

    /// The fully hidden dock's widget refresh: keeps the runtime's timers,
    /// reminders and provider schedules alive and lets the islands advance, but
    /// rebuilds no dock chip and commits no frame - nothing of the dock is on
    /// screen. Remote fetches are left to the reveal refresh.
    pub(crate) fn refresh_widgets_while_hidden(&mut self) {
        if dynamic_island::is_modal_flyout_active() {
            return;
        }
        // A dock without widgets leaves telemetry polling to the main dock.
        if !self.renders_no_widgets() || self.overflow_runtime_settings.is_some() {
            let settings = self
                .overflow_runtime_settings
                .as_ref()
                .map_or(&self.settings, |(_, settings)| settings);
            self.widget_runtime.tick_while_hidden(settings);
        }
        if let Some(island) = &mut self.dynamic_island {
            island.tick();
        }
    }

    /// Synchronizes bounded motion for the Wireless & Bluetooth Batteries dock
    /// chip (level springs, appearance switch crossfade, and single-pass plug-in
    /// charging sheen). Returns `true` while an animation frame is needed.
    pub(crate) fn sync_wireless_chip_transition(
        &mut self,
        index: usize,
        trigger_sheen: bool,
    ) -> bool {
        let spec = self.dock_spec(self.widget_visuals[index].id.as_str());
        self.sync_wireless_chip_transition_with_spec(index, trigger_sheen, &spec)
    }

    /// [`Self::sync_wireless_chip_transition`] with the chip spec already built.
    fn sync_wireless_chip_transition_with_spec(
        &mut self,
        index: usize,
        trigger_sheen: bool,
        spec: &dcomp::WidgetChipSpec,
    ) -> bool {
        let animate = self.animations_effective() && self.widget_anim_gate_open();
        let next_state = WirelessChipSnapshot::from_spec(spec);
        let wv = &mut self.widget_visuals[index];
        let Some(next_state) = next_state else {
            wv.wireless_anim = None;
            wv.wireless_state = None;
            return false;
        };
        if !animate {
            let had_anim = wv.wireless_anim.take().is_some();
            wv.wireless_state = Some(next_state);
            if had_anim {
                wv.last_key.clear();
            }
            return false;
        }
        let prev_state = wv
            .wireless_state
            .clone()
            .unwrap_or_else(|| next_state.clone());
        if let Some(anim) = wv.wireless_anim.as_mut() {
            if prev_state != next_state || trigger_sheen {
                anim.retarget(&prev_state, &next_state, trigger_sheen);
                wv.last_key.clear();
            }
            wv.wireless_state = Some(next_state);
            return true;
        }
        let started =
            WirelessChipTransition::begin(&prev_state, &next_state, trigger_sheen, animate);
        wv.wireless_state = Some(next_state);
        if let Some(anim) = started {
            wv.wireless_anim = Some(anim);
            wv.last_key.clear();
            return true;
        }
        false
    }

    /// Briefly pulses the wireless battery chip's charging sheen once (e.g. on
    /// flyout open), then settles back to a static charging mark.
    pub(crate) fn trigger_wireless_charging_sheen(&mut self) {
        if !self.animations_effective() || !self.widget_anim_gate_open() {
            return;
        }
        let mut started = false;
        for idx in 0..self.widget_visuals.len() {
            if widgets::registry::canonical_widget_id(self.widget_visuals[idx].id.as_str())
                == "bluetoothbattery"
            {
                started |= self.sync_wireless_chip_transition(idx, true);
            }
        }
        if started {
            self.ensure_animation();
        }
    }

    pub(crate) fn refresh_widgets(&mut self) -> bool {
        self.refresh_widgets_inner(true)
    }

    /// Hover/click repaint: rebuilds chips and strip geometry but leaves
    /// telemetry polling to the `TIMER_WIDGETS` timer. Interaction paths run at
    /// the 120 ms throttle, so repeating the whole poll there multiplied its
    /// cost; nothing a hover or click changes needs a fresh poll.
    pub(crate) fn refresh_widgets_interaction(&mut self) -> bool {
        self.refresh_widgets_inner(false)
    }

    /// Animation-timer variant: repaints chips from the current state but leaves the
    /// heavy telemetry poll to the widget timer, so a 4 Hz media-progress tick cannot
    /// double the poll rate.
    ///
    /// Only the chips that move with time are rebuilt, so one playing track or one
    /// charging battery costs the same with 4 widgets as with 64. The full pass runs
    /// only when such a chip needs the strip laid out again; everything else keeps
    /// its own triggers (`TIMER_WIDGETS`, fresh telemetry, the seconds clock).
    pub(crate) fn refresh_widgets_animation(&mut self) -> bool {
        self.repaint_time_driven_chips()
            .unwrap_or_else(|| self.refresh_widgets_inner(false))
    }

    /// Repaints the time-driven chips in place. Returns `None`, before painting
    /// anything, when the full pass has to decide.
    fn repaint_time_driven_chips(&mut self) -> Option<bool> {
        if !crate::runtime_mode::widgets_enabled()
            || dynamic_island::is_modal_flyout_active()
            || self.content_order_drag.is_some()
        {
            return None;
        }
        let mut chips = Vec::new();
        for (index, wv) in self.widget_visuals.iter().enumerate() {
            if !chip_moves_with_time(&wv.id) {
                continue;
            }
            // A rotating group shares the width of its widest member.
            if wv.rotation_group.is_some() {
                return None;
            }
            let spec = self.dock_spec(&wv.id);
            let width = self.widget_open_width_for_spec(&wv.id, Some(&spec));
            let tail = self.chip_tail_dips(&spec);
            if chip_needs_reflow((wv.width_dips, wv.tail_dips), (width, tail)) {
                return None;
            }
            chips.push((index, spec));
        }
        // The islands share this runtime: they only re-render what changed.
        if let Some(island) = &mut self.dynamic_island {
            island.tick();
        }
        let mut changed = false;
        for (index, spec) in &chips {
            changed |= self.paint_dock_widget_chip_with_spec(*index, spec);
        }
        Some(changed)
    }

    fn refresh_widgets_inner(&mut self, poll: bool) -> bool {
        if !crate::runtime_mode::widgets_enabled() {
            return false;
        }
        if dynamic_island::is_modal_flyout_active() {
            return false;
        }
        self.sync_chip_expand();
        // A newly enabled/removed widget changes the strip width; the window
        // must follow, or the pill stays clamped to the old window (bogus
        // overflow + scroll chevrons) until some unrelated resize happens.
        let ordering = self.content_order_drag.is_some();
        if !ordering {
            self.update_widget_overflow();
        }
        let structure_changed = !ordering && self.sync_widget_visuals();
        // A dock without widgets leaves telemetry polling to the main dock, and an
        // interaction repaint leaves it to the `TIMER_WIDGETS` timer.
        if poll && self.polls_widget_telemetry() {
            let settings = self
                .overflow_runtime_settings
                .as_ref()
                .map_or(&self.settings, |(_, settings)| settings);
            // While nothing of the dock is on screen, decorative network polls wait; the
            // reveal path refreshes widgets immediately, so nothing stale is ever shown.
            let fully_hidden = self.target_hidden && self.hide_motion.value >= 0.98;
            self.widget_runtime.set_remote_fetch_paused(fully_hidden);
            if fully_hidden {
                self.widget_runtime.tick_hidden(settings);
            } else {
                self.widget_runtime.tick(settings);
            }
        }
        // The rules read what this poll left in memory.
        let rules_changed = poll && !ordering && self.evaluate_visibility_rules();
        let structure_changed = (rules_changed && self.sync_widget_visuals()) || structure_changed;
        // The islands share this runtime: they only re-render what changed.
        if let Some(island) = &mut self.dynamic_island {
            island.tick();
        }
        if ordering {
            let mut changed = false;
            for index in 0..self.widget_visuals.len() {
                changed |= self.paint_dock_widget_chip(index);
            }
            return changed;
        }
        // One spec per widget serves the measured-width, awake and paint passes
        // below; each pass used to rebuild the same spec from unchanged state.
        let specs = self.chip_spec_pass();
        let live_widths = self.measured_widget_widths_with(Some(&specs));
        let mut changed = false;
        let mut width_changed = false;
        let mut awake_animating = false;
        // A resizing widget reflows the strip: its neighbours and the pill
        // glide from where they show (captured only when a width jumps; the
        // Keep Awake and Power Mode chips animate their own width smoothly so they skip FLIP,
        // except for the details that open and close after them).
        let reflow = if live_widths
            .iter()
            .zip(&self.widget_visuals)
            .zip(&specs)
            .enumerate()
            .any(|(index, ((live_w, wv), spec))| {
                if self.eases_own_width(index, spec) {
                    (self.chip_tail_dips(spec) - wv.tail_dips).abs() > 0.5
                } else {
                    (live_w - wv.width_dips).abs() > 0.5
                }
            }) {
            self.reflow_snapshot()
        } else {
            None
        };
        for (index, live_w) in live_widths.into_iter().enumerate() {
            let spec = specs.get(index);
            let id = self.widget_visuals[index].id.as_str();
            let (is_awake, is_power_mode, is_wireless) =
                match widgets::registry::canonical_widget_id(id) {
                    "awake" => (self.animates_awake_chip(id), false, false),
                    "powermode" => (false, self.animates_power_mode_chip(id), false),
                    "bluetoothbattery" => (false, false, true),
                    _ => (false, false, false),
                };
            if is_awake {
                let (animating, needs_bounds) = match spec {
                    Some(spec) => self.sync_awake_transition_with_spec(index, live_w, spec),
                    None => self.sync_awake_transition(index, live_w),
                };
                awake_animating |= animating;
                width_changed |= needs_bounds;
            } else if is_power_mode {
                let (animating, needs_bounds) = match spec {
                    Some(spec) => self.sync_power_mode_transition_with_spec(index, live_w, spec),
                    None => self.sync_power_mode_transition(index, live_w),
                };
                awake_animating |= animating;
                width_changed |= needs_bounds;
            } else {
                let tail = spec.map_or(0.0, |spec| self.chip_tail_dips(spec));
                let wv = &mut self.widget_visuals[index];
                wv.tail_dips = tail;
                wv.awake_anim = None;
                wv.power_mode_anim = None;
                // Nothing eases from here once the chip animates itself again.
                wv.awake_state = None;
                wv.power_mode_state = None;
                if (live_w - wv.width_dips).abs() > 0.5 {
                    wv.width_dips = live_w;
                    wv.last_key.clear();
                    width_changed = true;
                }
                if is_wireless {
                    awake_animating |= match spec {
                        Some(spec) => {
                            self.sync_wireless_chip_transition_with_spec(index, false, spec)
                        }
                        None => self.sync_wireless_chip_transition(index, false),
                    };
                }
            }
            changed |= match spec {
                Some(spec) => self.paint_dock_widget_chip_with_spec(index, spec),
                None => self.paint_dock_widget_chip(index),
            };
        }
        if width_changed || structure_changed {
            self.sync_window_bounds();
        }
        if awake_animating {
            self.ensure_animation();
        }
        self.finish_reflow(reflow);
        if self.settings.show_recycle_bin && self.sync_recycle_bin_state() {
            changed = true;
        }
        changed || structure_changed
    }

    /// Mouse / hover paths run at up to 1000 Hz. Rebuilding widget chips is
    /// cheap but not free; coalesce those requests into one per frame budget.
    /// Settings reloads and animation ticks call `refresh_widgets` directly.
    pub(crate) fn refresh_widgets_throttled(&mut self) -> bool {
        let now = Instant::now();
        if !layout::widget_refresh_due(self.last_widget_refresh, now) {
            return false;
        }
        self.last_widget_refresh = Some(now);
        self.refresh_widgets_interaction()
    }
}

/// Hands every id in `next` the item of `previous` that already carries it, in
/// `next` order. New ids get `None`; items no id asks for are dropped.
pub(super) fn reuse_by_id<T>(
    previous: Vec<T>,
    next: &[&str],
    id_of: impl Fn(&T) -> &str,
) -> Vec<Option<T>> {
    let mut previous: Vec<Option<T>> = previous.into_iter().map(Some).collect();
    next.iter()
        .map(|id| {
            previous
                .iter_mut()
                .find(|slot| slot.as_ref().is_some_and(|item| id_of(item) == *id))
                .and_then(Option::take)
        })
        .collect()
}

/// Materializes every widget's chip spec once, in widget order, for one
/// refresh pass. Width measurement, Keep Awake transitions and painting then
/// consume the stored specs instead of rebuilding them from unchanged state.
pub(super) fn chip_specs_for_pass<'a>(
    ids: impl IntoIterator<Item = &'a str>,
    spec_for: impl FnMut(&'a str) -> dcomp::WidgetChipSpec,
) -> Vec<dcomp::WidgetChipSpec> {
    ids.into_iter().map(spec_for).collect()
}

/// Whether chip `id` can look different on the next `TIMER_WIDGET_ANIM` tick without
/// any new data: the media timeline, the battery charging wave and the live pills.
/// These are the sources `DockState::widget_anim_wanted` arms the timer for.
pub(super) fn chip_moves_with_time(id: &str) -> bool {
    matches!(
        widgets::registry::canonical_widget_id(id),
        "media" | "battery"
    ) || widgets::LivePlatform::from_widget_id(id).is_some()
}

/// Whether a chip shown at `(width, tail)` no longer fits its content, by the same
/// half-DIP tolerance the full refresh resizes with.
pub(super) fn chip_needs_reflow(shown: (f32, f32), wanted: (f32, f32)) -> bool {
    (wanted.0 - shown.0).abs() > 0.5 || (wanted.1 - shown.1).abs() > 0.5
}

/// Cadence of `TIMER_WIDGET_ANIM` for media and live pills.
pub(super) const MEDIA_PROGRESS_TICK_MS: u32 = 250;

/// Widget animation only runs while some of the dock is on screen: not while the
/// session is locked or the display is off, not once a hide has (nearly) finished,
/// and not while a fullscreen app covers this dock's monitor.
pub(super) fn widget_anim_gate_open(
    suspended: bool,
    target_hidden: bool,
    hide_progress: f32,
    fullscreen_on_own_monitor: bool,
) -> bool {
    !(suspended || fullscreen_on_own_monitor || (target_hidden && hide_progress >= 0.98))
}

/// A light strip, or a secondary dock with secondary widgets turned off, renders
/// no widget at all: it must not poll widget telemetry nor fire AI quota alerts
/// (the main dock already does both).
#[cfg(test)]
pub(super) fn dock_renders_no_widgets(
    light_strip: bool,
    is_secondary: bool,
    secondary_widgets: bool,
) -> bool {
    light_strip || (is_secondary && !secondary_widgets)
}

/// Keeps the lightweight secondary-dock path for ordinary mirrors while
/// allowing an explicit dock or shared placement to opt that dock back into
/// rendering and telemetry.
pub(super) fn dock_renders_no_widgets_for_monitor(
    light_strip: bool,
    is_secondary: bool,
    secondary_widgets: bool,
    settings: &DockSettings,
    monitors: &[win32::MonitorInfo],
    dock_device: &str,
) -> bool {
    let explicit = is_secondary
        && widgets::active_widgets(settings).into_iter().any(|widget| {
            dynamic_island::is_widget_explicitly_placed_on_dock(
                settings,
                widget.id.as_ref(),
                monitors,
                dock_device,
            )
        });
    if light_strip {
        return !explicit;
    }
    if !is_secondary || secondary_widgets {
        return false;
    }
    !explicit
}

/// Everything the dock's theme-dependent surfaces need, resolved once from the
/// live theme snapshot: colours, radii and the pill's paint policy.
///
/// Both the initial window setup (`DockState::new`) and every live theme
/// rebuild (`rebuild_theme_surfaces`) consume this snapshot, so a cold start
/// paints exactly what reloading the same settings would paint. There is no
/// separate fixed colour tuple for the initial surfaces and no second copy of
/// the background/border alpha policy. Two runtime inputs stay explicit: the
/// effective dock background is passed in (the caller owns the Bare shell style
/// and OLED state) and [`Self::paint`] takes whether the Clear Crystal host
/// actually attached.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct DockRenderSnapshot {
    /// Final pill radius in DIPs (user override > theme token > profile, then
    /// shrink for small docks and clamp to half the pill height).
    pub(crate) radius: f32,
    pub(crate) pill_rgb: design::Rgb,
    pub(crate) bd_rgba: (u8, u8, u8, f32),
    pub(crate) hover_rgba: (u8, u8, u8, f32),
    pub(crate) press_rgba: (u8, u8, u8, f32),
    pub(crate) div_rgba: (u8, u8, u8, f32),
    pub(crate) dot_act_rgba: (u8, u8, u8, f32),
    pub(crate) accent: design::Rgb,
    /// Effective dock background for this frame (Bare shell style and OLED care
    /// already applied by the caller).
    pub(crate) dock_background: SurfaceBackground,
    /// `dock_background` after the opacity→mode decision.
    pub(crate) effective_background: SurfaceBackground,
    custom_border_rgb: Option<design::Rgb>,
    has_custom_border: bool,
}

/// Paint values derived from a [`DockRenderSnapshot`] for the pill surface.
///
/// The same policy serves the initial setup and the live rebuild;
/// `glass_host_active` is the only runtime input (whether the Clear Crystal
/// host attached and is enabled).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct DockSurfacePaint {
    pub(crate) true_black: bool,
    pub(crate) bg_alpha: f32,
    pub(crate) bd_alpha: f32,
    pub(crate) user_bd: design::Rgb,
    pub(crate) pill_bg: design::Rgb,
}

/// Outline of a clear dock when the system cannot run the glass host at all.
const CLEAR_FALLBACK_EDGE: (u8, u8, u8, f32) = (0xff, 0xff, 0xff, 0.5);

impl DockRenderSnapshot {
    /// Resolves the snapshot from the same inputs on every path.
    ///
    /// Colours keep the stock dock look until a token actually diverges from
    /// the default palette; the radius follows explicit user styles first and
    /// the theme-pack `DockRadius` only when the style is `Theme` and no
    /// explicit radius is set.
    pub(crate) fn resolve(
        settings: &DockSettings,
        is_dark: bool,
        pill_h: f32,
        materials: &design::theme::SurfaceMaterials,
        dock_background: SurfaceBackground,
    ) -> Self {
        // Use the same opacity→mode decision as the theme/material layer so the
        // generated materials and the DComp pill can never disagree.
        let effective_background =
            design::theme::background_for_opacity(dock_background, settings.dock_opacity);
        let custom_border_rgb = settings
            .dock_border_color
            .as_deref()
            .and_then(design::parse_hex_rgb);
        let has_custom_border =
            custom_border_rgb.is_some() || (settings.dock_border_thickness - 1.0).abs() > 0.05;
        let tokens = &materials.tokens;
        let themed_rgb = |key: &str, legacy: design::Rgb| -> design::Rgb {
            tokens
                .get(key)
                .filter(|value| !design::theme::is_default_token(key, is_dark, value))
                .and_then(design::theme::token_rgba)
                .map(|color| (color.r, color.g, color.b))
                .unwrap_or(legacy)
        };
        // Authored alpha modulates the role's stock alpha with one monotonic
        // rule: 0 -> invisible, 255 -> the stock interaction weight. An opaque
        // token therefore keeps today's look while a translucent one is not
        // rounded up to it.
        let themed_rgba =
            |key: &str, legacy: design::Rgb, legacy_alpha: f32| -> (u8, u8, u8, f32) {
                match tokens
                    .get(key)
                    .filter(|value| !design::theme::is_default_token(key, is_dark, value))
                    .and_then(design::theme::token_rgba)
                {
                    Some(color) => (
                        color.r,
                        color.g,
                        color.b,
                        legacy_alpha * f32::from(color.a) / 255.0,
                    ),
                    None => (legacy.0, legacy.1, legacy.2, legacy_alpha),
                }
            };
        let resolved_radius = design::shell_style::resolve_dock_corner_radius(settings, pill_h);
        let radius = if settings.dock_corner_style != DockCornerStyle::Theme
            || settings.dock_corner_radius.is_some()
        {
            resolved_radius
        } else {
            // Theme pack / editor `DockRadius` wins over the size profile.
            dcomp::custom_token_radius(&["DockRadius"])
                .or_else(|| {
                    materials
                        .radii
                        .get("DockRadius")
                        .map(|corner| corner.top_left as f32)
                        // Stock reference radius: a pack that keeps the default
                        // value must not override the size profile.
                        .filter(|value| {
                            (*value
                                - design::radius::RadiusManager::DEFAULT_REFERENCE_DOCK_RADIUS
                                    as f32)
                                .abs()
                                > 0.5
                        })
                })
                .map(|value| value.clamp(0.0, 32.0))
                .unwrap_or(resolved_radius)
        };
        // Corners shrink with the dock and never exceed half its height.
        let radius = (radius * layout::small_dock_factor(pill_h)).min(pill_h * 0.5);
        let pill_rgb = design::theme::token_rgba(&materials.fill)
            .map(|color| (color.r, color.g, color.b))
            .unwrap_or_else(|| {
                themed_rgb("DockMaterial", design::active_palette(is_dark).dock_pill)
            });
        let (bd_rgba, hover_rgba, press_rgba, div_rgba, dot_act_legacy) = if is_dark {
            (
                themed_rgba("DockBorderMaterial", (0xff, 0xff, 0xff), 0.11),
                themed_rgba("WidgetCardHover", (0xff, 0xff, 0xff), 0.10),
                themed_rgba("WidgetCardPressed", (0xff, 0xff, 0xff), 0.16),
                themed_rgba("DockHighlight", (0xff, 0xff, 0xff), 0.14),
                (0xff, 0xff, 0xff, 1.0),
            )
        } else {
            (
                themed_rgba("DockBorderMaterial", (0x18, 0x18, 0x1b), 0.11),
                themed_rgba("WidgetCardHover", (0x18, 0x18, 0x1b), 0.07),
                themed_rgba("WidgetCardPressed", (0x18, 0x18, 0x1b), 0.13),
                themed_rgba("DockHighlight", (0x18, 0x18, 0x1b), 0.14),
                (0x18, 0x18, 0x1b, 0.95),
            )
        };
        let accent = themed_rgb("AccentBrush", design::active_palette(is_dark).accent);
        // Running / active indicator dots follow `IndicatorBrush` and
        // `IndicatorForegroundBrush` (or the accent) of an active theme pack.
        let indicator_rgb = |keys: &[&str]| {
            dcomp::custom_token_rgba(keys)
                .map(|c| (c.r, c.g, c.b, (f32::from(c.a) / 255.0).max(0.55)))
        };
        let dot_run_theme = indicator_rgb(&["IndicatorBrush"]);
        let dot_act_theme = indicator_rgb(&["IndicatorForegroundBrush", "AccentBrush"]);
        let dot_act_rgba = if settings.active_indicator_style == ActiveIndicatorStyle::Dot {
            dot_act_theme.or(dot_run_theme).unwrap_or(dot_act_legacy)
        } else {
            (accent.0, accent.1, accent.2, 1.0)
        };
        Self {
            radius,
            pill_rgb,
            bd_rgba,
            hover_rgba,
            press_rgba,
            div_rgba,
            dot_act_rgba,
            accent,
            dock_background,
            effective_background,
            custom_border_rgb,
            has_custom_border,
        }
    }

    /// Pill paint policy for this snapshot.
    ///
    /// Shared by the initial setup and the live rebuild so background opacity,
    /// border weight, custom border colour and the OLED black pill cannot drift
    /// between the two paths. `glass_host_active` decides whether the Clear
    /// Crystal host owns the rim instead of the DComp border. A `clear` look never
    /// fills the pill: without the host it is an empty body with a light outline.
    pub(crate) fn paint(
        &self,
        settings: &DockSettings,
        glass_host_active: bool,
        clear: bool,
    ) -> DockSurfacePaint {
        let true_black = self.dock_background == SurfaceBackground::TrueBlack;
        // Opacity is general: Solid/TrueBlack draw the pill at the surface
        // opacity instead of forcing it opaque (only `None` is frameless).
        let bg_alpha = match self.dock_background {
            _ if clear => 0.0_f32,
            SurfaceBackground::None => 0.0_f32,
            SurfaceBackground::Solid => settings.dock_opacity.clamp(0.0, 1.0) as f32,
            SurfaceBackground::Glass | SurfaceBackground::Unknown if glass_host_active => 0.0_f32,
            SurfaceBackground::Glass | SurfaceBackground::Unknown => {
                match self.effective_background {
                    SurfaceBackground::None => 0.0_f32,
                    SurfaceBackground::Solid => 1.0_f32,
                    _ => (settings.dock_opacity.clamp(0.1, 1.0) * 0.88) as f32,
                }
            }
            SurfaceBackground::TrueBlack => settings.dock_opacity.clamp(0.0, 1.0) as f32,
        };
        let bd_alpha = if self.dock_background == SurfaceBackground::None
            || true_black
            || (glass_host_active && !self.has_custom_border)
        {
            0.0
        } else if self.custom_border_rgb.is_some() {
            0.65
        } else if clear && !glass_host_active {
            CLEAR_FALLBACK_EDGE.3
        } else {
            self.bd_rgba.3
        };
        let user_bd = self
            .custom_border_rgb
            .unwrap_or(if clear && !glass_host_active {
                (
                    CLEAR_FALLBACK_EDGE.0,
                    CLEAR_FALLBACK_EDGE.1,
                    CLEAR_FALLBACK_EDGE.2,
                )
            } else {
                (self.bd_rgba.0, self.bd_rgba.1, self.bd_rgba.2)
            });
        let pill_bg = if true_black {
            (0_u8, 0_u8, 0_u8)
        } else {
            self.pill_rgb
        };
        DockSurfacePaint {
            true_black,
            bg_alpha,
            bd_alpha,
            user_bd,
            pill_bg,
        }
    }
}

/// How one theme sync presents the shared design snapshot.
///
/// A running transition only interpolates material colours, so its frames
/// repaint the surfaces whose paint inputs interpolate and leave everything
/// else in place. The settled snapshot takes the full path once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ThemeSyncMode {
    /// One frame of a running transition: paint existing surfaces only.
    TransitionFrame,
    /// Final snapshot: rebuild every theme-dependent surface and the tree.
    FullRebuild,
}

impl ThemeSyncMode {
    pub(crate) fn for_frame(paint_only: bool) -> Self {
        if paint_only {
            Self::TransitionFrame
        } else {
            Self::FullRebuild
        }
    }

    /// Artwork keyed off settled settings and sizes (tray chevron, attention
    /// and badge tiles) cannot change while a transition runs: a theme change
    /// reaches this path through a settings reload that already repainted it.
    pub(crate) fn repaints_static_artwork(self) -> bool {
        self == Self::FullRebuild
    }

    /// Edit chrome holds its own nodes; a transition frame must not detach
    /// them. The final full sync recreates them with the new palette.
    pub(crate) fn detaches_edit_chrome(self) -> bool {
        self == Self::FullRebuild
    }

    /// Cached slot/stack surface bindings stay valid across a transition frame;
    /// a full sync rebinds them after reattaching the tree.
    pub(crate) fn resets_bindings(self) -> bool {
        self == Self::FullRebuild
    }

    /// Only the settled snapshot reconciles the visual tree.
    pub(crate) fn rebuilds_tree(self) -> bool {
        self == Self::FullRebuild
    }
}

/// Final Clear Crystal configuration for a resolved dock background.
///
/// The constructor and the live rebuild share it so the theme tint is applied
/// exactly once with the same OLED-aware background: a `TrueBlack` dock keeps
/// the plain material (no tint), every other background gets the theme/preset
/// tint. This is the only place that applies the dock's glass material, so
/// menus, flyouts and the island keep the shared look.
pub(crate) fn glass_config(
    settings: &DockSettings,
    dock_background: SurfaceBackground,
    appearance: super::state::SystemAppearance,
) -> design::spatial_glass::SpatialGlassConfig {
    let is_dark = appearance.is_dark;
    // High contrast keeps the denser original glass: the clear looks would leave the
    // dock without a readable body.
    let clear = appearance.system_colors.is_none()
        && design::spatial_glass::ClearOptics::for_material(settings.dock_glass_material).is_some();
    // A clear look has no body, so full opacity must not turn it into a solid fill.
    let opacity = if clear {
        settings.dock_opacity.min(0.99)
    } else {
        settings.dock_opacity
    };
    let mut config = design::spatial_glass::SpatialGlassConfig::from_settings(
        settings,
        dock_background,
        opacity,
        is_dark,
        false,
    )
    .adaptive_when(appearance.transparency && appearance.system_colors.is_none());
    if dock_background != SurfaceBackground::TrueBlack {
        let (tint, rim) = design::theme::theme_surface_tint("DockMaterial", "DockBorderMaterial");
        let frosty = settings.active_shell_preset.as_deref() == Some("frosty_glass");
        let icy_tint = if is_dark {
            (65, 93, 124)
        } else {
            (222, 240, 255)
        };
        config = config.with_theme_tint(
            tint.or(frosty.then_some(icy_tint)),
            rim.or(frosty.then_some((230, 246, 255))),
        );
    }
    if clear {
        config = config.with_dock_material(settings.dock_glass_material);
        if !appearance.transparency {
            config = config.without_live_backdrop();
        }
    }
    config
}

/// What the frame loop must do for the theme this tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ThemeFrameAction {
    /// The painted surfaces already show the current generation.
    None,
    /// A transition is running: refresh surface content without topology.
    Repaint,
    /// The transition settled and this dock has not painted that generation.
    Rebuild,
}

/// Pure generation guard for the theme repaint/rebuild decision: an unchanged
/// generation never rebuilds, a running transition only repaints while the
/// dock can show frames, and a settled transition rebuilds exactly once.
pub(crate) fn theme_frame_action(
    transition_active: bool,
    gate_open: bool,
    painted_generation: Option<u64>,
    current_generation: u64,
) -> ThemeFrameAction {
    if !gate_open {
        return ThemeFrameAction::None;
    }
    if transition_active {
        ThemeFrameAction::Repaint
    } else if painted_generation != Some(current_generation) {
        ThemeFrameAction::Rebuild
    } else {
        ThemeFrameAction::None
    }
}

/// Low-battery OLED trigger: disabled by the setting or a zero threshold, and
/// only fires on battery power at or below the threshold.
pub(crate) fn oled_low_battery_trigger(
    enabled: bool,
    threshold: u32,
    has_battery: bool,
    on_ac: bool,
    percent: u32,
) -> bool {
    enabled && threshold > 0 && has_battery && !on_ac && percent <= threshold
}

/// Night-light OLED trigger: an unknown Night Light state never fires it.
pub(crate) fn oled_night_light_trigger(enabled: bool, night_light: Option<bool>) -> bool {
    enabled && night_light.unwrap_or(false)
}

/// Samples the OLED auto-trigger inputs once. Shared by the constructor, which
/// must resolve them before the first surface is created, and the periodic
/// display-care tick. Only enabled triggers touch the system (one
/// `GetSystemPowerStatus` / one registry read).
pub(crate) fn sample_oled_state(settings: &DockSettings) -> (bool, bool) {
    let low_battery = if settings.oled_auto_trigger_enabled {
        let threshold = u32::try_from(settings.oled_low_battery_threshold).unwrap_or(0);
        let battery = widgets::telemetry::sample_battery();
        oled_low_battery_trigger(
            true,
            threshold,
            battery.has_battery,
            battery.on_ac,
            battery.percent,
        )
    } else {
        false
    };
    let night_light = settings.oled_auto_on_night_light
        && oled_night_light_trigger(true, widgets::telemetry::read_night_light());
    (low_battery, night_light)
}

impl DockState {
    /// Dock background after OLED care triggers (see `effective_dock_background`).
    pub(crate) fn effective_background(&self) -> SurfaceBackground {
        effective_dock_background(&self.settings, self.oled_low_battery, self.oled_night_light)
    }

    /// Re-samples the OLED auto-trigger inputs. Returns `true` when the
    /// effective dock background changed.
    pub(crate) fn sample_oled_inputs(&mut self) -> bool {
        let before = self.effective_background();
        (self.oled_low_battery, self.oled_night_light) = sample_oled_state(&self.settings);
        self.effective_background() != before
    }

    /// Display-care work on the existing 2 s widget timer (never per frame): OLED
    /// auto-triggers, the burn-in shift step and ambient-mode idle dimming.
    pub(crate) fn display_care_tick(&mut self) {
        if design::glass_guard::poll() {
            crate::ui::flyout::dismiss_active_flyout();
            crate::ui::menu::dismiss_active_menu();
            self.spatial_glass = None;
            self.rebuild_theme_surfaces();
            self.update_visuals();
            super::run::notify_glass_stopped();
        }
        if self.sample_oled_inputs() {
            self.rebuild_theme_surfaces();
            self.update_visuals();
        }
        // Energy saver suspends the live backdrop without a settings notification.
        if live_backdrop_available() != self.applied_appearance().transparency {
            // SAFETY: the dock HWND belongs to this thread; the handler re-checks.
            unsafe { PostMessageW(self.hwnd as HWND, WM_APP_SYSTEM_THEME_CHANGED, 0, 0) };
        }
        let burn = burn_in_shift_px(&self.settings, self.burn_in_epoch.elapsed().as_secs() / 60);
        if burn != self.burn_in_applied {
            self.burn_in_applied = burn;
            self.update_visuals();
        }
        let idle = self.settings.ambient_mode_enabled
            && idle_millis().is_some_and(|ms| ms >= AMBIENT_IDLE_SECS * 1000);
        self.set_ambient_dim(idle);
    }

    /// Smoothly dims the dock to `0.45` while ambient mode is idle, and restores it as
    /// soon as input resumes (compositor-side animation, no extra UI frames).
    pub(crate) fn set_ambient_dim(&mut self, dim: bool) {
        let target = if dim { AMBIENT_DIM_OPACITY } else { 1.0 };
        if (self.ambient_opacity - target).abs() < 0.001 {
            return;
        }
        let duration = if !self.animations_effective() {
            0.0
        } else if dim {
            1.2
        } else {
            0.25
        };
        let hide_opacity = (1.0 - self.hide_motion.value * 0.85).clamp(0.0, 1.0);
        let from = (self.ambient_opacity * hide_opacity).clamp(0.0, 1.0);
        let to = (target * hide_opacity).clamp(0.0, 1.0);
        self.dcomp.animate_root_opacity(from, to, duration);
        if let Some(ref mut glass) = self.spatial_glass {
            glass.set_opacity(to);
        }
        self.dcomp.commit_if_dirty();
        self.ambient_opacity = target;
    }

    pub(crate) fn rebuild_theme_surfaces(&mut self) {
        self.sync_theme_surfaces(false);
    }

    /// Repaint-only variant for a running theme transition: the topology and
    /// bindings are unchanged, so only surface content is refreshed.
    pub(crate) fn repaint_theme_surfaces(&mut self) {
        self.sync_theme_surfaces(true);
    }

    fn sync_theme_surfaces(&mut self, paint_only: bool) {
        let mode = ThemeSyncMode::for_frame(paint_only);
        crate::dock::dcomp::counters::record(if paint_only {
            crate::dock::dcomp::counters::Counter::ThemeSurfacePaint
        } else {
            crate::dock::dcomp::counters::Counter::ThemeSurfaceRebuild
        });
        if mode.detaches_edit_chrome() {
            // Edit chrome holds its own nodes; repainting a theme frame must
            // not detach them. The final full sync recreates them with the new
            // palette if edit mode is still active.
            self.clear_edit_visuals();
        }
        let dpi = self.dpi;
        let is_dark = self.is_dark;
        let base = self.size_profile().cell;
        let pill_h = self.effective_pill_height();

        // The DComp dock used to ignore `ThemeManager` entirely: editor/pack changes
        // to DockMaterial, DockBorderMaterial, WidgetCard(Hover/Pressed), DockHighlight
        // and DockRadius were invisible here. One resolved snapshot now feeds every
        // theme-dependent surface, shared with `DockState::new` so a cold start and a
        // live rebuild can never resolve different values.
        // OLED care can force `TrueBlack` (low battery / Night Light triggers).
        let dock_background = if self.settings.dock_shell_style == DockShellStyle::Bare {
            SurfaceBackground::None
        } else {
            self.effective_background()
        };
        let materials = design::theme::ThemeManager::materials(design::theme::SurfaceKind::Dock);
        let snapshot = DockRenderSnapshot::resolve(
            &self.settings,
            is_dark,
            pill_h,
            &materials,
            dock_background,
        );
        let radius = snapshot.radius;
        self.pill_radius_dips = radius;
        let pill_rgb = snapshot.pill_rgb;
        let rgba = |rgb: design::Rgb, alpha: f32| (rgb.0, rgb.1, rgb.2, alpha);
        let (hover_rgb, press_rgb, div_rgb, dot_act_rgb) = (
            snapshot.hover_rgba,
            snapshot.press_rgba,
            snapshot.div_rgba,
            snapshot.dot_act_rgba,
        );
        let accent = snapshot.accent;

        let glass_cfg = glass_config(&self.settings, dock_background, self.applied_appearance());
        if glass_cfg.enabled
            && !dcomp::recovery::plain_surface()
            && !design::spatial_glass::is_glass_disabled()
        {
            if let Some(ref mut glass) = self.spatial_glass {
                glass.apply_config(glass_cfg);
            } else if !paint_only {
                // The settings reload attached the glass before the fade began.
                // A host that failed there must not be retried on every frame.
                self.spatial_glass =
                    design::spatial_glass::SpatialGlassHost::attach(self.hwnd, false, glass_cfg);
                if let Some(glass) = &mut self.spatial_glass {
                    glass.set_opacity(self.ambient_opacity * self.hide_opacity_applied);
                }
            }
        } else {
            self.spatial_glass = None;
        }
        let glass_host_active = self
            .spatial_glass
            .as_ref()
            .is_some_and(design::spatial_glass::SpatialGlassHost::is_enabled);

        // One paint policy for the pill, shared with the initial setup: no
        // second copy of the background/border alpha rules can drift here.
        let paint = snapshot.paint(
            &self.settings,
            glass_host_active,
            glass_cfg.optics.is_some(),
        );
        let true_black = paint.true_black;
        let bg_alpha = paint.bg_alpha;
        let bd_alpha = paint.bd_alpha;
        let user_bd = paint.user_bd;
        let pill_bg = paint.pill_bg;
        let pill_bg = (pill_bg.0, pill_bg.1, pill_bg.2, bg_alpha);
        let pill_border = (user_bd.0, user_bd.1, user_bd.2, bd_alpha);
        let pill_flat = true_black
            || snapshot.effective_background == SurfaceBackground::Solid
            || self.settings.glass_rim_style == GlassRimStyle::None
            || glass_cfg.optics.is_some();
        let pill_radius_px = radius * dpi;
        let pill_h_px = pill_h * dpi;
        let pill_bw = self.settings.dock_border_thickness.clamp(0.0, 8.0) as f32;
        let split = self.settings.dock_shell_style == DockShellStyle::SplitIslands;
        let create_pill = || {
            self.dcomp.create_pill_nodes(
                pill_radius_px,
                pill_h_px,
                pill_bg,
                pill_border,
                dpi,
                pill_bw,
                pill_flat,
            )
        };
        // Reuse the attached pill nodes in both modes: the topology never
        // changes here, and a same-size repaint keeps the GPU surfaces. Sizes
        // only change when the interpolated radius crosses a device pixel; that
        // repaint is local to the pill.
        self.dcomp.repaint_pill_nodes(
            &mut self.pill,
            pill_radius_px,
            pill_h_px,
            pill_bg,
            pill_border,
            dpi,
            pill_bw,
            pill_flat,
        );
        let mut tray = self.pill_tray.take();
        match (tray.as_mut(), split) {
            (Some(pill), true) => {
                self.dcomp.repaint_pill_nodes(
                    pill,
                    pill_radius_px,
                    pill_h_px,
                    pill_bg,
                    pill_border,
                    dpi,
                    pill_bw,
                    pill_flat,
                );
            }
            (None, true) if !paint_only => tray = create_pill().ok(),
            (Some(_), false) if !paint_only => tray = None,
            (None, false) => {}
            // A transition cannot invent or drop the split-island topology:
            // fall back to the full path once instead of leaving stale nodes.
            _ => {
                self.pill_tray = tray;
                self.sync_theme_surfaces(false);
                return;
            }
        }
        self.pill_tray = tray;
        let bubble_px = (icon_container_size_dips_with(self.size_profile()) * dpi).ceil() as u32;
        let bubble_radius = icon_bubble_radius(&self.settings, bubble_px, dpi);
        match self.settings.icon_container_style {
            IconContainerStyle::None => self.icon_bubble = None,
            style => {
                let opacity = self.settings.icon_container_opacity as f32;
                let frosted = style == IconContainerStyle::FrostedBubble;
                match &mut self.icon_bubble {
                    Some(bubble) => {
                        bubble.update(&self.dcomp, bubble_px, bubble_px, |dc, w, h| {
                            self.dcomp.paint_icon_bubble(
                                dc,
                                w,
                                h,
                                bubble_radius,
                                pill_rgb,
                                opacity,
                                frosted,
                            )
                        });
                    }
                    None => match self.dcomp.create_icon_bubble_surface(
                        bubble_px,
                        bubble_radius,
                        pill_rgb,
                        opacity,
                        frosted,
                    ) {
                        Ok(surface) => {
                            self.icon_bubble =
                                Some(OwnedSurface::new(surface, bubble_px, bubble_px));
                        }
                        Err(error) => {
                            dcomp::log_graphics_error(
                                "Icon bubble surface creation failed",
                                format_args!("({bubble_px}px): {error}"),
                            );
                        }
                    },
                }
            }
        }
        if mode.resets_bindings() {
            for sv in &mut self.slot_visuals {
                sv.bound_secondary_source = String::new();
                for cell in &mut sv.mosaic_cells {
                    cell.bound_source = String::new();
                }
            }
        }
        if self.settings.active_indicator_style == ActiveIndicatorStyle::Tile {
            match &mut self.active_tile {
                Some(tile) => {
                    tile.update(&self.dcomp, bubble_px, bubble_px, |dc, w, h| {
                        self.dcomp
                            .paint_rounded_rect(dc, w, h, bubble_radius, rgba(accent, 0.25))
                    });
                }
                None => match self.dcomp.create_rounded_rect_surface(
                    bubble_px,
                    bubble_px,
                    bubble_radius,
                    rgba(accent, 0.25),
                ) {
                    Ok(surface) => {
                        self.active_tile = Some(OwnedSurface::new(surface, bubble_px, bubble_px));
                    }
                    Err(error) => {
                        dcomp::log_graphics_error(
                            "Active tile surface creation failed",
                            format_args!("({bubble_px}px): {error}"),
                        );
                    }
                },
            }
        } else {
            self.active_tile = None;
        }
        if let Some(tile) = &mut self.attention_tile {
            if mode.repaints_static_artwork() {
                tile.update(&self.dcomp, bubble_px, bubble_px, |dc, w, h| {
                    self.dcomp.paint_rounded_rect(
                        dc,
                        w,
                        h,
                        bubble_radius,
                        rgba(ATTENTION_AMBER, ATTENTION_TILE_ALPHA),
                    )
                });
            }
        } else {
            match self.dcomp.create_rounded_rect_surface(
                bubble_px,
                bubble_px,
                bubble_radius,
                rgba(ATTENTION_AMBER, ATTENTION_TILE_ALPHA),
            ) {
                Ok(surface) => {
                    self.attention_tile = Some(OwnedSurface::new(surface, bubble_px, bubble_px));
                }
                Err(error) => {
                    dcomp::log_graphics_error(
                        "Attention tile surface creation failed",
                        format_args!("({bubble_px}px): {error}"),
                    );
                }
            }
        }
        let shell_px = (base * dpi).ceil() as u32;
        let shell_accent = design::active_palette(is_dark).accent;
        let shell_radius = 10.0 * layout::small_dock_factor(pill_h) * dpi;
        self.shell_bg_hover
            .update(&self.dcomp, shell_px, shell_px, |dc, w, h| {
                self.dcomp.paint_shell_pill(
                    dc,
                    w,
                    h,
                    shell_radius,
                    hover_rgb,
                    is_dark,
                    false,
                    shell_accent,
                )
            });
        self.shell_bg_press
            .update(&self.dcomp, shell_px, shell_px, |dc, w, h| {
                self.dcomp.paint_shell_pill(
                    dc,
                    w,
                    h,
                    shell_radius,
                    press_rgb,
                    is_dark,
                    true,
                    shell_accent,
                )
            });
        let glyph_px = shell_glyph_surface_px(base, pill_h, dpi, self.icon_bubble.is_some());
        self.shell_glyph_surf_px = glyph_px;
        {
            // Repaint the long-lived glyph/divider surfaces in place: a theme
            // fade changes only colours, so no GPU surface needs reallocating.
            let dcomp = &self.dcomp;
            for (idx, glyph) in [
                ShellGlyph::Start,
                ShellGlyph::Search,
                ShellGlyph::TaskView,
                ShellGlyph::NotificationCenter,
            ]
            .into_iter()
            .enumerate()
            {
                let tint = shell_button_color(&self.settings, ShellButton::ALL[idx]);
                self.shell_icon_surfs[idx].update(dcomp, glyph_px, glyph_px, |dc, w, h| {
                    dcomp.paint_shell_glyph(dc, w, h, glyph, is_dark, tint)
                });
                self.shell_icons[idx].set_content(Some(&self.shell_icon_surfs[idx]));
            }
            self.divider_surf.update(
                dcomp,
                (1.5 * dpi).ceil() as u32,
                (layout::divider_height_dips(pill_h) * dpi).ceil() as u32,
                |dc, w, h| dcomp.paint_rounded_rect(dc, w, h, 0.75 * dpi, div_rgb),
            );
            self.divider.set_content(Some(&self.divider_surf));
            self.widget_divider.set_content(Some(&self.divider_surf));
        }
        let se_w_px = (SCROLL_EDGE_W_DIPS * dpi).ceil() as u32;
        let se_h_px = (pill_h * dpi).ceil() as u32;
        let scroll_scrim = dock_background != SurfaceBackground::None;
        self.scroll_prev_surf
            .update(&self.dcomp, se_w_px, se_h_px, |dc, w, h| {
                self.dcomp.paint_scroll_edge(
                    dc,
                    w,
                    h,
                    true,
                    radius * dpi,
                    pill_rgb,
                    scroll_scrim,
                    is_dark,
                    false,
                    dpi,
                )
            });
        self.scroll_prev_hover_surf
            .update(&self.dcomp, se_w_px, se_h_px, |dc, w, h| {
                self.dcomp.paint_scroll_edge(
                    dc,
                    w,
                    h,
                    true,
                    radius * dpi,
                    pill_rgb,
                    scroll_scrim,
                    is_dark,
                    true,
                    dpi,
                )
            });
        self.scroll_next_surf
            .update(&self.dcomp, se_w_px, se_h_px, |dc, w, h| {
                self.dcomp.paint_scroll_edge(
                    dc,
                    w,
                    h,
                    false,
                    radius * dpi,
                    pill_rgb,
                    scroll_scrim,
                    is_dark,
                    false,
                    dpi,
                )
            });
        self.scroll_next_hover_surf
            .update(&self.dcomp, se_w_px, se_h_px, |dc, w, h| {
                self.dcomp.paint_scroll_edge(
                    dc,
                    w,
                    h,
                    false,
                    radius * dpi,
                    pill_rgb,
                    scroll_scrim,
                    is_dark,
                    true,
                    dpi,
                )
            });
        {
            let dcomp = &self.dcomp;
            if mode.repaints_static_artwork() {
                self.tray_surf
                    .update(dcomp, glyph_px, glyph_px, |dc, w, h| {
                        dcomp.paint_shell_glyph(dc, w, h, ShellGlyph::TrayChevron, is_dark, None)
                    });
                self.tray_node.set_content(Some(&self.tray_surf));
            }
        }
        let bin_target_px = super::state::recycle_bin_surface_px(self.size_profile().icon, dpi);
        let bin_key = (bin_target_px, glyph_px, is_dark);
        if self.settings.show_recycle_bin && self.bin_paint_key != Some(bin_key) {
            // Extraction + downscale + paint are skipped entirely while the
            // inputs match; a theme fade only changes colours when the pill
            // tone flips, which is part of the key. A hidden Recycle Bin
            // creates no surfaces at all; enabling it invalidates the key.
            if let Ok((empty, empty_px)) = super::state::create_recycle_bin_surface(
                &self.dcomp,
                false,
                bin_target_px,
                glyph_px,
                is_dark,
            ) {
                self.bin_empty_surf = Some(empty);
                self.bin_empty_surf_px = empty_px;
                if let Ok((full, full_px)) = super::state::create_recycle_bin_surface(
                    &self.dcomp,
                    true,
                    bin_target_px,
                    glyph_px,
                    is_dark,
                ) {
                    self.bin_full_surf = Some(full);
                    self.bin_full_surf_px = full_px;
                    self.bin_paint_key = Some(bin_key);
                }
            }
        }
        if let Some(surface) = if self.bin_is_full {
            self.bin_full_surf.as_ref()
        } else {
            self.bin_empty_surf.as_ref()
        } {
            self.bin_node.set_content(Some(surface));
        }
        let (_, dot_max, dot_height, dot_radius) =
            indicator_dimensions(self.settings.active_indicator_style);
        let dot_h_px = (dot_height * dpi).ceil() as u32;
        let dot_w_px = (dot_max * dpi).ceil() as u32;
        self.dot_active
            .update(&self.dcomp, dot_w_px, dot_h_px, |dc, w, h| {
                self.dcomp
                    .paint_rounded_rect(dc, w, h, dot_radius * dpi, dot_act_rgb)
            });
        if mode.repaints_static_artwork() {
            self.dot_attention
                .update(&self.dcomp, dot_w_px, dot_h_px, |dc, w, h| {
                    self.dcomp.paint_rounded_rect(
                        dc,
                        w,
                        h,
                        dot_radius * dpi,
                        rgba(ATTENTION_AMBER, 1.0),
                    )
                });
        }
        let badge_dot_px = (10.0 * dpi).ceil().max(6.0) as u32;
        if mode.repaints_static_artwork() {
            self.badge_dot_surf
                .update(&self.dcomp, badge_dot_px, badge_dot_px, |dc, w, h| {
                    self.dcomp.paint_rounded_rect(
                        dc,
                        w,
                        h,
                        badge_dot_px as f32 * 0.5,
                        (0xe8, 0x11, 0x23, 1.0),
                    )
                });
        }
        if mode.resets_bindings() {
            // A full sync reattaches the slot visuals, so their bound badge and
            // dot state is stale. A paint-only theme frame keeps the same nodes;
            // resetting there would rebuild every badge surface on every frame.
            for sv in &mut self.slot_visuals {
                sv.bound_dot_state = 255;
                sv.badge_count = 0;
            }
        }
        if paint_only {
            // These nodes are not reattached here, so rebind the recreated
            // surfaces directly instead of running the whole tree sync.
            let bubble = self.icon_bubble.clone();
            let active = self.active_tile.clone();
            let attention = self.attention_tile.clone();
            for sv in &mut self.slot_visuals {
                if let (Some(node), Some(surface)) = (&sv.bg, &bubble) {
                    node.set_content(Some(surface));
                }
                if let (Some(node), Some(surface)) = (&sv.active_tile, &active) {
                    node.set_content(Some(surface));
                }
                if let (Some(node), Some(surface)) = (&sv.attention_tile, &attention) {
                    node.set_content(Some(surface));
                }
            }
        }
        // The fallback folder icon is only needed once a stack is visible; the
        // first real use extracts and caches it (`folder_fallback_surface`).
        if !self.stack_visuals.is_empty() {
            let _ = self.folder_fallback_surface();
        }
        if mode.resets_bindings() {
            for sv in &mut self.stack_visuals {
                sv.bound_source.clear();
                sv.bound_has_icon = false;
                sv.bound_surface_gen = 0;
            }
        }
        // Glyph halos follow the (possibly just-changed) pill tone; entries
        // whose halo flips get a fresh generation so visuals rebind above.
        self.refresh_icon_backdrops();
        self.sync_icon_styles();
        if mode.rebuilds_tree() {
            self.rebuild_visual_tree();
        }
    }

    /// Requests the disk save + full DComp rebuild on the idle `WM_APP_SETTINGS_RELOAD`
    /// message instead of inside a hover timer / `WM_MOUSEMOVE` handler.
    pub(crate) fn defer_settings_reload(&mut self) {
        if layout::claim_deferred_reload(&mut self.settings_reload_pending) {
            let posted = unsafe { PostMessageW(self.hwnd as HWND, WM_APP_SETTINGS_RELOAD, 0, 0) };
            if posted == 0 {
                // No idle message will ever consume the flag; roll it back so a
                // later hover-close can arm a fresh reload instead of being
                // coalesced into a request that was never delivered.
                self.settings_reload_pending = false;
            }
        }
    }

    /// Idle half of the deferred reload. The flyout already mutated `self.settings`
    /// in memory, so persist that change before re-reading it from disk. Returns
    /// whether a full reload ran, so a coalesced broadcast can reuse it.
    pub(crate) fn flush_deferred_settings_reload(&mut self) -> bool {
        if !layout::take_deferred_reload(&mut self.settings_reload_pending) {
            return false;
        }
        let commit = self.commit_widget_removal();
        if commit == edit_mode::RemovalCommit::AlreadySaved {
            if self.reload_msg != 0 {
                // SAFETY: same asynchronous reload broadcast as persisted dock drags.
                unsafe {
                    PostMessageW(HWND_BROADCAST, self.reload_msg, self.hwnd, 0);
                }
            }
            return false;
        }
        let removed = commit == edit_mode::RemovalCommit::SettingsMutated;
        if let Err(error) = self.save_settings_change(&settings::settings_path()) {
            opentaskbar_core::log::error(format!("Could not save dock settings: {error}"));
        } else if removed && self.reload_msg != 0 {
            // SAFETY: same asynchronous reload broadcast as persisted dock drags.
            unsafe {
                PostMessageW(HWND_BROADCAST, self.reload_msg, self.hwnd, 0);
            }
        }
        self.reload_settings_live();
        true
    }

    /// Moves the focus ring to the focused cell, or to the button the keyboard reached
    /// inside a chip. `cells` are logical; the ring is placed in physical coordinates.
    pub(crate) fn sync_keyboard_focus_visual(
        &mut self,
        cells: &[layout::PlacedCell],
        pill_span: (f32, f32),
        dpi: f32,
    ) {
        let Some(token) = self.keyboard_focus.as_deref() else {
            self.keyboard_focus_scroll_node.hide();
            self.keyboard_focus_pill_node.hide();
            return;
        };
        let (item, rect, slide_x) = if let Some(rect) = self.tray_keyboard_rect() {
            (layout::ContentItem::Tray, rect, 0.0)
        } else {
            let Some(cell) = cells.iter().find(|cell| match cell.item {
                layout::ContentItem::App(index) => self
                    .slots
                    .get(index)
                    .is_some_and(|slot| !slot.is_exiting() && slot.key == token),
                layout::ContentItem::Stack(index) => self
                    .stack_visuals
                    .get(index)
                    .is_some_and(|stack| stack.order_token == token),
                layout::ContentItem::Widget(index) => self
                    .widget_visuals
                    .get(index)
                    .is_some_and(|widget| widget.order_token == token),
                layout::ContentItem::Start | layout::ContentItem::Tray => false,
            }) else {
                self.keyboard_focus = None;
                self.keyboard_hovered_app = None;
                self.keyboard_focus_scroll_node.hide();
                self.keyboard_focus_pill_node.hide();
                return;
            };
            (cell.item, cell.rect, self.content_item_slide_x(cell.item))
        };
        let axis = layout::axis_for_edge(effective_edge(&self.settings));
        let rect = (rect.0 + slide_x, rect.1, rect.2 + slide_x, rect.3);
        let (left, top, right, bottom) = axis.phys_rect(pill_span, rect);
        // Buttons of a chip count from its physical left edge in every language.
        let (left, right) = self
            .focused_button_span()
            .map_or((left, right), |(from, to)| (left + from, left + to));
        let color = design::active_palette(self.is_dark).selected_stroke;
        let margin_px = (layout::KEYBOARD_FOCUS_MARGIN_DIPS * dpi).ceil().max(2.0) as u32;
        let stroke_px = (layout::KEYBOARD_FOCUS_STROKE_DIPS * dpi).round().max(1.0) as u32;
        let width_px = (((right - left).max(0.0) * dpi).ceil() as u32)
            .saturating_add(margin_px.saturating_mul(2))
            .max(1);
        let height_px = (((bottom - top).max(0.0) * dpi).ceil() as u32)
            .saturating_add(margin_px.saturating_mul(2))
            .max(1);
        let radius_px = ((bottom - top).max(0.0) * dpi * 0.3)
            .min(12.0 * dpi)
            .round() as u32;
        let surface_matches = self.keyboard_focus_surface.as_ref().is_some_and(|surface| {
            surface.width_px == width_px
                && surface.height_px == height_px
                && surface.margin_px == margin_px
                && surface.stroke_px == stroke_px
                && surface.radius_px == radius_px
                && surface.color == color
        });
        if !surface_matches {
            let surface = match self.dcomp.create_keyboard_focus_surface(
                width_px,
                height_px,
                margin_px as f32,
                stroke_px as f32,
                radius_px as f32,
                color,
            ) {
                Ok(surface) => surface,
                Err(error) => {
                    dcomp::log_graphics_error("Keyboard focus surface creation failed", &error);
                    self.keyboard_focus_scroll_node.hide();
                    self.keyboard_focus_pill_node.hide();
                    return;
                }
            };
            self.keyboard_focus_surface = Some(KeyboardFocusSurface {
                width_px,
                height_px,
                margin_px,
                stroke_px,
                radius_px,
                color,
                surface,
            });
        }
        let Some(surface) = self.keyboard_focus_surface.as_ref() else {
            self.keyboard_focus_scroll_node.hide();
            self.keyboard_focus_pill_node.hide();
            return;
        };
        let x_px = (left * dpi).round() - margin_px as f32;
        let y_px = (top * dpi).round() - margin_px as f32;
        match item {
            layout::ContentItem::App(_) | layout::ContentItem::Stack(_) => {
                self.keyboard_focus_pill_node.hide();
                self.keyboard_focus_scroll_node
                    .set_content(Some(&surface.surface));
                self.keyboard_focus_scroll_node
                    .set_transform(1.0, 1.0, x_px, y_px);
            }
            layout::ContentItem::Widget(_) | layout::ContentItem::Tray => {
                self.keyboard_focus_scroll_node.hide();
                self.keyboard_focus_pill_node
                    .set_content(Some(&surface.surface));
                self.keyboard_focus_pill_node
                    .set_transform(1.0, 1.0, x_px, y_px);
            }
            layout::ContentItem::Start => {
                self.keyboard_focus_scroll_node.hide();
                self.keyboard_focus_pill_node.hide();
            }
        }
    }
}

/// Delay from `ms_into_second` (on the `GetLocalTime` clock) to a moment safely
/// inside the next second. A wake-up that still lands in the old second just
/// re-arms for a few milliseconds, so no second is ever skipped.
#[must_use]
pub(crate) const fn clock_second_delay_ms(ms_into_second: u32) -> u32 {
    1000 - (ms_into_second % 1000) + 30
}

/// `TIMER_WIDGETS` period while nothing of the dock is on screen; only alerts and the
/// throttled hidden refresh ride on it.
pub(crate) const WIDGETS_HIDDEN_PERIOD_MS: u32 = 10_000;
/// Spacing of full telemetry refreshes while the dock is completely hidden.
pub(crate) const WIDGETS_HIDDEN_REFRESH: Duration = Duration::from_secs(20);

/// Delay until the next `TIMER_WIDGETS` tick. Visible ticks land on even wall-clock
/// seconds with the same offset as the seconds clock, so both timers share one wake-up.
#[must_use]
pub(crate) const fn widgets_timer_delay_ms(on_screen: bool, second: u32, ms: u32) -> u32 {
    if !on_screen {
        return WIDGETS_HIDDEN_PERIOD_MS;
    }
    let to_next_second = clock_second_delay_ms(ms);
    if second.is_multiple_of(2) {
        to_next_second + 1000
    } else {
        to_next_second
    }
}

/// A deadline must beat the base cadence by this much before it moves the timer: the
/// few-millisecond lead of a freshly polled source must not break the even-second phase
/// shared with the seconds clock.
const POLL_DEADLINE_SLACK_MS: u32 = 100;

/// Delay until the next `TIMER_WIDGETS` tick, pulled earlier by the earliest widget poll
/// deadline when there is one. The base cadence stays a cap (housekeeping rides this
/// timer) and a hidden dock ignores poll deadlines so its telemetry cadence stays the
/// hidden period.
#[must_use]
pub(crate) const fn widgets_timer_next_delay_ms(
    on_screen: bool,
    second: u32,
    ms: u32,
    poll_deadline_ms: Option<u32>,
) -> u32 {
    let base = widgets_timer_delay_ms(on_screen, second, ms);
    match poll_deadline_ms {
        Some(deadline) if on_screen => {
            // A deadline in the current millisecond still gets one millisecond: a zero
            // delay would make the re-armed timer spin.
            let deadline = if deadline == 0 { 1 } else { deadline };
            if deadline < base.saturating_sub(POLL_DEADLINE_SLACK_MS) {
                deadline
            } else {
                base
            }
        }
        _ => base,
    }
}

/// Whether a completely hidden dock owes a full telemetry refresh. The half-second of
/// slack keeps timer jitter from pushing a due refresh out by another whole period.
#[must_use]
pub(crate) fn hidden_refresh_due(last: Instant, now: Instant) -> bool {
    now.saturating_duration_since(last) + Duration::from_millis(500) >= WIDGETS_HIDDEN_REFRESH
}
