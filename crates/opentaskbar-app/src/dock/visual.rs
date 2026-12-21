#![allow(clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(clippy::map_unwrap_or, clippy::redundant_closure_for_method_calls)]
use crate::dock::autohide::hide_slide_needs_frames;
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
            self.arm_widgets_timer();
            self.sync_clock_second_timer();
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
    pub(crate) fn arm_widgets_timer(&mut self) {
        let on_screen = self.widget_anim_gate_open();
        let mut now = windows_sys::Win32::Foundation::SYSTEMTIME::default();
        // SAFETY: GetLocalTime fills the SYSTEMTIME on the stack.
        unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&raw mut now) };
        let delay = widgets_timer_delay_ms(
            on_screen,
            u32::from(now.wSecond),
            u32::from(now.wMilliseconds),
        );
        // SAFETY: re-arming (replacing) a timer of this window.
        unsafe { SetTimer(self.hwnd as HWND, TIMER_WIDGETS, delay, None) };
        self.widgets_timer_slow = !on_screen;
    }

    pub(crate) fn spawn_vsync_thread(&self) {
        let hwnd_val = self.hwnd;
        let signal = self.anim_signal.clone();
        let tick_pending = self.tick_pending.clone();
        let shutdown = self.shutdown.clone();
        let target_fps = self.target_fps.clone();
        std::thread::Builder::new()
            .name("dock-vsync".to_owned())
            // The parked worker only sleeps, parks on the condvar and posts ticks:
            // a compact 256 KiB stack keeps its reserved address space (and peak
            // commit) a fraction of the 2 MiB default.
            .stack_size(256 * 1024)
            .spawn(move || {
                let (lock, cvar) = &*signal;
                // Last time a VSync tick was actually posted. If `tick_pending`
                // stays set without the window processing it (a modal message
                // loop removed it, or the post was lost), the producer would
                // otherwise stall forever and freeze every animation.
                let mut last_post = Instant::now();
                loop {
                    {
                        let mut active = lock.lock().unwrap_or_else(|e| e.into_inner());
                        while !*active && !shutdown.load(Ordering::Relaxed) {
                            active = cvar.wait(active).unwrap_or_else(|e| e.into_inner());
                        }
                        drop(active);
                    }
                    if shutdown.load(Ordering::Relaxed) {
                        break;
                    }
                    let fps = target_fps.load(Ordering::Relaxed);
                    if fps == 0 {
                        let flush_start = Instant::now();
                        let hr = unsafe { DwmFlush() };
                        // If DwmFlush fails (e.g. DWM composition unavailable, RDP/VM,
                        // secure desktop) or returns immediately without waiting for VBlank,
                        // sleep one frame interval so this thread never spins at 100% of a core.
                        if hr != 0 || flush_start.elapsed() < Duration::from_millis(2) {
                            std::thread::sleep(Duration::from_millis(16));
                        }
                    } else {
                        std::thread::sleep(Duration::from_nanos(
                            1_000_000_000u64 / u64::from(fps.max(15)),
                        ));
                    }
                    if shutdown.load(Ordering::Relaxed) {
                        break;
                    }
                    // Animation may have been paused while we slept; do not post
                    // a VSYNC tick into a window that no longer needs frames.
                    {
                        let (lock, _) = &*signal;
                        if !*lock
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                        {
                            continue;
                        }
                    }
                    if !tick_pending.swap(true, Ordering::AcqRel) {
                        let posted = unsafe { PostMessageW(hwnd_val as HWND, WM_APP_VSYNC, 0, 0) };
                        if posted == 0 {
                            tick_pending.store(false, Ordering::Release);
                        } else {
                            last_post = Instant::now();
                        }
                    } else if last_post.elapsed() > Duration::from_millis(120) {
                        // The pending tick never reached the window. Force a new
                        // one so a lost message cannot freeze the animation loop.
                        tick_pending.store(false, Ordering::Release);
                        if !tick_pending.swap(true, Ordering::AcqRel) {
                            let posted =
                                unsafe { PostMessageW(hwnd_val as HWND, WM_APP_VSYNC, 0, 0) };
                            if posted == 0 {
                                tick_pending.store(false, Ordering::Release);
                            } else {
                                last_post = Instant::now();
                            }
                        }
                    }
                }
            })
            .ok();
    }

    pub(crate) fn is_animating(&self) -> bool {
        let (lock, _) = &*self.anim_signal;
        *lock.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn set_animating(&self, active: bool) {
        let (lock, cvar) = &*self.anim_signal;
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        if *guard != active {
            *guard = active;
            drop(guard);
            if active {
                cvar.notify_one();
            }
        }
    }

    /// True while the Windows session is locked or the display is powered off.
    pub(crate) fn is_suspended(&self) -> bool {
        self.session_locked || self.display_off
    }

    /// Arms `TIMER_WINDOW_CLOSE` at 50 ms while a close animation or rapid window
    /// transition is active, backs off to 250 ms (4 Hz) in steady state, and kills it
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
        if want == self.window_close_timer_ms {
            return;
        }
        unsafe {
            match want {
                Some(interval_ms) => {
                    SetTimer(self.hwnd as HWND, TIMER_WINDOW_CLOSE, interval_ms, None);
                }
                None => {
                    let _ = KillTimer(self.hwnd as HWND, TIMER_WINDOW_CLOSE);
                }
            }
        }
        self.window_close_timer_ms = want;
    }

    pub(crate) fn update_suspension_state(&mut self, session_locked: bool, display_off: bool) {
        let was_suspended = self.is_suspended();
        self.session_locked = session_locked;
        self.display_off = display_off;
        if !self.is_secondary {
            // Locked or display-off time is never counted; the tracker also flushes here.
            self.widget_runtime
                .on_screen_time_suspension(session_locked, display_off);
        }
        let now_suspended = self.is_suspended();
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
        }
        self.dcomp.commit();
        unsafe {
            let hwnd = self.hwnd as HWND;
            let _ = KillTimer(hwnd, TIMER_POLL);
            let _ = KillTimer(hwnd, TIMER_WINDOW_CLOSE);
            let _ = KillTimer(hwnd, TIMER_WIDGETS);
            let _ = KillTimer(hwnd, TIMER_WIDGET_ANIM);
            let _ = KillTimer(hwnd, TIMER_CLOCK_SECOND);
            let _ = KillTimer(hwnd, TIMER_REVEALED_GUARD);
            let _ = KillTimer(hwnd, TIMER_DRAG_MERGE);
            let _ = KillTimer(hwnd, TIMER_HIDE_DELAY);
            let _ = KillTimer(hwnd, TIMER_WINDOW_CREATION);
        }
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
        unsafe {
            SetTimer(self.hwnd as HWND, TIMER_POLL, 800, None);
        }
        self.arm_widgets_timer();
        if let Some(island) = &mut self.dynamic_island {
            island.set_suspended(false);
        }
        self.overlap_dirty = true;
        self.invalidate_native_visibility();
        self.sync_slots(false);
        self.sync_window_close_timer();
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
        if design::theme::ThemeManager::theme_transition_active()
            || self.theme_painted_generation != Some(design::theme::ThemeManager::generation())
        {
            self.ensure_animation();
        }
    }

    /// Motion decided without a layout pass: springs, slides, timers and
    /// effects already carry their own settled state.
    fn has_cheap_motion(&self, now: Instant) -> bool {
        // A running theme transition needs frames only while this dock can show
        // them; an expired one needs exactly one final repaint (deferred while
        // the dock is hidden).
        if self.widget_anim_gate_open()
            && (design::theme::ThemeManager::theme_transition_active()
                || self.theme_painted_generation != Some(design::theme::ThemeManager::generation()))
        {
            return true;
        }
        if self.edit.moving() || self.edit.tray_slide != 0.0 || self.edit.tray_velocity != 0.0 {
            return true;
        }
        if self.drag_physics_in_motion() || self.reflow_in_motion() {
            return true;
        }
        if self.has_pending_hover_effect(now) {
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
        self.dock_frame_due = true;
        if self.last_frame.is_none() {
            self.last_frame = Some(Instant::now());
        }
        self.set_animating(true);
    }

    pub(crate) fn rebuild_visual_tree(&mut self) {
        self.bump_layout_revision();
        self.dcomp.remove_all_children(&self.dcomp.root);
        self.dcomp.add_child(&self.dcomp.root, &self.pill.left);
        self.dcomp.add_child(&self.dcomp.root, &self.pill.center);
        self.dcomp.add_child(&self.dcomp.root, &self.pill.right);
        if let Some(pill) = &self.pill_tray {
            for node in [&pill.left, &pill.center, &pill.right] {
                self.dcomp.add_child(&self.dcomp.root, node);
            }
        }
        self.dcomp.add_child(&self.dcomp.root, &self.edit_under);
        self.pill_scroll_container.remove_all_children();
        self.dcomp
            .add_child(&self.dcomp.root, &self.pill_scroll_container);
        self.scroll_container.remove_all_children();
        self.dcomp
            .add_child(&self.dcomp.root, &self.scroll_container);

        for i in 0..3 {
            self.pill_scroll_container.add_child(&self.shell_bgs[i]);
            self.pill_scroll_container.add_child(&self.shell_icons[i]);
        }
        self.pill_scroll_container.add_child(&self.divider);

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
                let dot_clip = self.dcomp.create_rect_clip().ok();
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
                        *node = self.dcomp.create_node().ok();
                    }
                    if let Some(node) = node {
                        node.set_content(Some(surface));
                        self.scroll_container.add_child(node);
                    }
                } else {
                    *node = None;
                }
            }
            // Secondary group-member icon sits behind the primary icon in z-order.
            if let Some(sec) = &sv.secondary_icon {
                self.scroll_container.add_child(sec);
            }
            for cell in &sv.mosaic_cells {
                if let Some(node) = &cell.icon {
                    self.scroll_container.add_child(node);
                }
            }
            self.scroll_container.add_child(&sv.icon);
            self.scroll_container.add_child(&sv.dot);
            if let Some(badge) = &sv.badge {
                self.scroll_container.add_child(badge);
            }
        }
        // Reattach after rebuilding the child collection and keep the count above
        // every mosaic icon in DirectComposition's z-order.
        for sv in &self.slot_visuals {
            if let Some(badge) = &sv.group_overflow_badge {
                self.scroll_container.add_child(badge);
            }
        }
        for wv in &self.widget_visuals {
            self.pill_scroll_container.add_child(&wv.bg);
            if let Some(ambient) = &wv.media_ambient {
                self.pill_scroll_container.add_child(&ambient.clip_node);
            }
            if let Some(live) = &wv.live_ambient {
                self.pill_scroll_container.add_child(&live.anchor);
            }
            self.pill_scroll_container.add_child(&wv.node);
        }

        self.sync_stack_visuals();
        for sv in &self.stack_visuals {
            // Backdrop stays inside the rounded pill clip; the folder icon lives in
            // the headroom-capable container so magnification can lift it.
            self.pill_scroll_container.add_child(&sv.bg);
            self.scroll_container.add_child(&sv.icon);
        }

        self.pill_scroll_container.add_child(&self.widget_divider);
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
                has_icon: false,
                bound_surface_gen: 0,
                label: String::new(),
                hover_scale: 1.0,
                hover_vel: 0.0,
                press_scale: 1.0,
                press_vel: 0.0,
            });
        }
        for pin in &self.tray_pin_visuals {
            self.pill_scroll_container.add_child(&pin.bg);
            self.pill_scroll_container.add_child(&pin.icon);
        }
        self.pill_scroll_container.add_child(&self.tray_bg);
        self.pill_scroll_container.add_child(&self.tray_node);
        self.pill_scroll_container
            .add_child(&self.keyboard_focus_pill_node);
        // With the app icons, so magnification can rise above the pill.
        self.scroll_container.add_child(&self.bin_bg);
        self.scroll_container.add_child(&self.bin_node);
        self.scroll_container
            .add_child(&self.keyboard_focus_scroll_node);

        self.dcomp
            .add_child(&self.dcomp.root, &self.scroll_prev_node);
        self.dcomp
            .add_child(&self.dcomp.root, &self.scroll_next_node);
        self.dcomp.add_child(&self.dcomp.root, &self.edit_shadow);
        self.dcomp.add_child(&self.dcomp.root, &self.drag_ghost);
        self.dcomp.add_child(&self.dcomp.root, &self.tooltip_node);
        self.dcomp.add_child(&self.dcomp.root, &self.edit_root);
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

    /// Visible dock widgets in `settings.widget_order` (canonical, case-insensitive),
    /// unlisted widgets keeping their catalog order.
    pub(crate) fn configured_dock_widgets(&self) -> Vec<&'static widgets::WidgetDescriptor> {
        let active: Vec<&'static widgets::WidgetDescriptor> = self
            .effective
            .active_widgets
            .as_deref()
            .unwrap_or_default()
            .iter()
            .copied()
            .filter(|wd| {
                // A secondary light strip reserves shelf space but carries no
                // widget cards; `secondary_widgets = false` suppresses them on
                // any secondary dock. Island-only placement can also suppress them.
                // `active_widgets` already applies the Settings toggles (Media
                // included), so there is no second `show_media` gate here.
                (!self.light_strip
                    || dynamic_island::is_widget_explicitly_placed_on_dock(
                        &self.settings,
                        wd.id,
                        &self.all_monitors,
                        &self.monitor.device_name,
                    ))
                    && (!self.is_secondary
                        || self.settings.secondary_widgets
                        || dynamic_island::is_widget_explicitly_placed_on_dock(
                            &self.settings,
                            wd.id,
                            &self.all_monitors,
                            &self.monitor.device_name,
                        ))
                    && (wd.id != "media"
                        || !widgets::media_hide_when_idle(&self.settings)
                        || self.widget_runtime.media_recently_present())
                    && dynamic_island::is_widget_visible_on_dock(
                        &self.settings,
                        wd.id,
                        &self.all_monitors,
                        &self.monitor.device_name,
                    )
            })
            .collect();
        let ids: Vec<&'static str> = active.iter().map(|wd| wd.id).collect();
        let ordered = layout::apply_widget_order(&ids, &self.settings.widget_order)
            .into_iter()
            .filter_map(|id| active.iter().find(|wd| wd.id == id).copied())
            .collect();
        // One chip per configured instance (currency pair, World Clock city, …),
        // right after the primary chip.
        let expanded = widgets::registry::expand_widget_instances(ordered, &self.settings);
        // One chip per connected email account when more than one is connected.
        widgets::registry::expand_email_dock_instances(
            expanded,
            widgets::email_display_account_count(&self.widget_runtime.email_activity),
        )
    }

    pub(crate) fn ordered_dock_widgets(&self) -> Vec<&'static widgets::WidgetDescriptor> {
        let configured = self.configured_dock_widgets();
        super::widget_overflow::route_widgets(self, configured)
    }

    /// Chip width when fully expanded.
    pub(crate) fn widget_open_width_for(&self, id: &str) -> f32 {
        if layout::is_vertical(effective_edge(&self.settings)) {
            return 60.0;
        }
        self.widget_full_width_for(id) * self.widget_shrink.get(id).copied().unwrap_or(1.0)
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
            let id = Some(self.widget_visuals[index].id);
            if id == previous || id == self.hovered_widget || id == pressed {
                self.paint_dock_widget_chip(index);
            }
        }
    }

    /// Draws widget `index` if its content, size or interaction changed since
    /// its last surface. Returns `true` when it was redrawn.
    pub(crate) fn paint_dock_widget_chip(&mut self, index: usize) -> bool {
        let widget_h = self.size_profile().cell;
        let vertical = layout::is_vertical(effective_edge(&self.settings));
        let fit = self.widget_fit_scale();
        let chrome = dcomp::ChipChrome::for_dock(&self.settings);
        let Some(wv) = self.widget_visuals.get(index) else {
            return false;
        };
        let id = wv.id;
        let interaction = if self.pressed_widget == Some(id) {
            WidgetInteraction::Pressed(self.hovered_widget_sub)
        } else if self.hovered_widget == Some(id) {
            WidgetInteraction::Hovered(self.hovered_widget_sub)
        } else {
            WidgetInteraction::Idle
        };
        let spec = self
            .widget_runtime
            .chip_spec(id, &self.settings, self.is_dark);
        let mut mesh_changed = false;
        let width_dips = wv.width_dips;
        let visible = self.widget_anim_gate_open();
        if let Some(live) = &mut self.widget_visuals[index].live_ambient {
            let source = spec.live_ambient();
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
        let paint = self.chip_paint(&self.settings);
        let redrawn = paint.repaint(
            &self.dcomp,
            &mut self.widget_visuals[index],
            &spec,
            interaction,
            &mut self.widget_key_scratch,
        );
        if redrawn
            && self.animations_effective()
            && crate::widgets::registry::canonical_widget_id(self.widget_visuals[index].id)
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
        Some(WidgetGhostFrame {
            grab_offset_dips: if vertical { (0.0, grab) } else { (grab, 0.0) },
            widget_id: crate::widgets::registry::canonical_widget_id(widget.id).to_owned(),
            content: WidgetGhostContent::Chip {
                spec: self
                    .widget_runtime
                    .chip_spec(widget.id, &self.settings, self.is_dark),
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
            is_dark: self.is_dark,
            chrome: dcomp::ChipChrome::for_dock(&self.settings),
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
        let icon = self.icon_surfaces.get(key.as_ref())?.raw.clone()?;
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
            } else {
                (grab_offset_x, 0.0)
            },
            source_hwnd: self.hwnd,
        })
    }

    /// Live chip width before any ShrinkPriority overflow compaction.
    pub(crate) fn widget_full_width_for(&self, id: &str) -> f32 {
        let width = self.widget_runtime.widget_width_dips_for_density(
            id,
            &self.settings,
            self.effective.widget_density(id),
        );
        let width = if widgets::LivePlatform::from_widget_id(id).is_some() {
            let spec = self
                .widget_runtime
                .chip_spec(id, &self.settings, self.is_dark);
            self.dcomp
                .live_pill_width(&spec)
                .map(|measured| (measured * self.effective.widget_density(id)).max(160.0))
                .or_else(|| self.dcomp.dock_count_chip_width(&spec))
                .unwrap_or(width)
        } else if id == "clock" {
            self.clock_min_width_dips().unwrap_or(width)
        } else if id == "weather" {
            let spec = self
                .widget_runtime
                .chip_spec(id, &self.settings, self.is_dark);
            self.dcomp.dock_weather_width(&spec, width)
        } else if matches!(
            widgets::registry::canonical_widget_id(id),
            "currency" | "crypto" | "stockmarket"
        ) {
            let spec = self
                .widget_runtime
                .chip_spec(id, &self.settings, self.is_dark);
            self.dcomp.dock_finance_width(&spec, width)
        } else if widgets::registry::canonical_widget_id(id) == "awake" {
            // Size the chip to its measured label so the switch trails the
            // text at the standard gap instead of the descriptor width,
            // which reserved room for the longest translation.
            let spec = self
                .widget_runtime
                .chip_spec(id, &self.settings, self.is_dark);
            self.dcomp
                .dock_awake_width(&spec, width, self.size_profile().cell)
        } else if opentaskbar_ui::chip_spec::is_content_sized_count_widget(
            widgets::registry::canonical_widget_id(id),
        ) {
            let spec = self
                .widget_runtime
                .chip_spec(id, &self.settings, self.is_dark);
            self.dcomp.dock_count_chip_width(&spec).unwrap_or(width)
        } else {
            width
        };
        width * self.widget_fit_scale()
    }

    fn clock_min_width_dips(&self) -> Option<f32> {
        let spec = self
            .widget_runtime
            .chip_spec("clock", &self.settings, self.is_dark);
        self.dcomp.dock_clock_min_width(&spec)
    }

    /// Visible pill thickness for this monitor.
    pub(crate) fn effective_pill_height(&self) -> f32 {
        if layout::is_vertical(effective_edge(&self.settings)) {
            return self.size_profile().shelf;
        }
        self.effective
            .height_dips
            .unwrap_or_else(|| pill_height_dips(&self.settings))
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
    pub(crate) fn measured_widget_widths(&mut self) -> Vec<(&'static str, f32)> {
        let vertical = layout::is_vertical(effective_edge(&self.settings));
        let mut full: Vec<_> = self
            .widget_visuals
            .iter()
            .map(|wv| {
                (
                    wv.id,
                    if vertical {
                        60.0
                    } else {
                        self.widget_full_width_for(wv.id)
                    },
                )
            })
            .collect();
        let next = if vertical
            || self.widget_visuals.is_empty()
            || layout::themed_full_width_active(&self.settings)
            || layout::split_island_capsule(&self.settings)
        {
            // The capsule widget island keeps its natural widths. If the
            // padded strip exceeds the viewport, scroll the strip instead.
            HashMap::new()
        } else {
            let full_sum: f32 = full.iter().map(|(_, w)| *w).sum();
            let current_sum: f32 = self.widget_visuals.iter().map(|wv| wv.width_dips).sum();
            let fit = self.widget_fit_scale();
            let natural = self.rest_content_width_at(Instant::now()) - current_sum + full_sum;
            let mon_w = self.mon_w_dips();
            let available = self
                .effective
                .width_dips
                .map_or(mon_w - 16.0, |w| w.min(mon_w - 16.0))
                .max(200.0);
            let overflow = natural - available;
            if !widget_needs_shrink(overflow) {
                self.widget_shrink.clear();
                return full;
            }
            let shrinkable = widget_shrink_candidates(&self.settings, &full);
            let clock_min_width = if shrinkable.iter().any(|(id, _)| *id == "clock") {
                self.clock_min_width_dips().unwrap_or(0.0)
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
        self.widget_shrink = next;
        for (id, width) in &mut full {
            *width *= self.widget_shrink.get(*id).copied().unwrap_or(1.0);
        }
        full
    }

    /// Reconciles `widget_visuals` with the enabled widgets. Returns `true` when
    /// the set changed (the visual tree was rebuilt), so callers re-size the window.
    pub(crate) fn sync_widget_visuals(&mut self) -> bool {
        let active = self.ordered_dock_widgets();
        let same = self.widget_visuals.len() == active.len()
            && self
                .widget_visuals
                .iter()
                .zip(active.iter())
                .all(|(v, d)| v.id == d.id);
        if same {
            return false;
        }
        self.widget_visuals.clear();
        *self.tray_order_cache.get_mut() = None;
        self.effective.window.set(None);
        for wd in active {
            if let (Ok(bg), Ok(node)) = (self.dcomp.create_node(), self.dcomp.create_node()) {
                bg.hide();
                let open = self.widget_open_width_for(wd.id);
                let width_dips = open;
                let media_ambient = if wd.id == "media" {
                    MediaAmbientVisuals::new(&self.dcomp).map(Box::new)
                } else {
                    None
                };
                let awake_state = if widgets::registry::canonical_widget_id(wd.id) == "awake" {
                    let spec = self
                        .widget_runtime
                        .chip_spec(wd.id, &self.settings, self.is_dark);
                    opentaskbar_ui::chip_spec::AwakeVisualState::from_spec(&spec)
                } else {
                    None
                };
                let power_mode_state =
                    if widgets::registry::canonical_widget_id(wd.id) == "powermode" {
                        let spec =
                            self.widget_runtime
                                .chip_spec(wd.id, &self.settings, self.is_dark);
                        opentaskbar_ui::chip_spec::PowerModeVisualState::from_spec(&spec)
                    } else {
                        None
                    };
                let wireless_state =
                    if widgets::registry::canonical_widget_id(wd.id) == "bluetoothbattery" {
                        let spec =
                            self.widget_runtime
                                .chip_spec(wd.id, &self.settings, self.is_dark);
                        WirelessChipSnapshot::from_spec(&spec)
                    } else {
                        None
                    };
                self.widget_visuals.push(WidgetVisual {
                    order_token: format!("widget:{}", settings::canonical_widget_order_id(wd.id)),
                    slide_x: 0.0,
                    slide_vel_x: 0.0,
                    id: wd.id,
                    width_dips,
                    awake_state,
                    awake_anim: None,
                    power_mode_state,
                    power_mode_anim: None,
                    wireless_state,
                    wireless_anim: None,
                    bg,
                    media_ambient,
                    live_ambient: widgets::LivePlatform::from_widget_id(wd.id)
                        .and_then(|_| DockLiveAmbient::new(&self.dcomp, &node)),
                    node,
                    last_key: String::new(),
                    glass_hover: None,
                    pulsing: false,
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

    /// Index of the dock clock chip while it shows seconds.
    pub(crate) fn seconds_clock_index(&self) -> Option<usize> {
        if !self.settings.clock_show_seconds {
            return None;
        }
        self.widget_visuals.iter().position(|wv| wv.id == "clock")
    }

    /// Arms `TIMER_CLOCK_SECOND` for just after the next wall-clock second, so
    /// a seconds clock ticks in step with the system clock; disarms it when no
    /// seconds clock is shown or the dock is not visible.
    pub(crate) fn sync_clock_second_timer(&self) {
        let hwnd = self.hwnd as HWND;
        if self.is_suspended()
            || self.target_hidden
            || self.fullscreen_on_own_monitor
            || self.seconds_clock_index().is_none()
        {
            // SAFETY: killing a timer of this window; a missing timer is a no-op.
            let _ = unsafe { KillTimer(hwnd, TIMER_CLOCK_SECOND) };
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
        // SAFETY: re-arming (replacing) a timer of this window.
        unsafe { SetTimer(hwnd, TIMER_CLOCK_SECOND, delay, None) };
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
                let _ = crate::platform::toast::show_info_toast(&loc::t_fmt(
                    "AiUsageResetToast",
                    &[name],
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

    /// Lazily registers or tears down OS power-setting notifications strictly while
    /// the Power Mode widget is enabled on this dock (or the main Dynamic Island).
    pub(crate) fn sync_power_mode_watcher(&mut self) {
        let on_dock = self
            .widget_visuals
            .iter()
            .any(|wv| widgets::registry::canonical_widget_id(wv.id) == "powermode");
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

    /// Synchronises the Power Mode pill's smooth needle spring + label crossfade transition.
    pub(crate) fn sync_power_mode_transition(&mut self, index: usize, live_w: f32) -> (bool, bool) {
        let Some(id) = self.widget_visuals.get(index).map(|wv| wv.id) else {
            return (false, false);
        };
        let spec = self
            .widget_runtime
            .chip_spec(id, &self.settings, self.is_dark);
        let Some(next_state) = opentaskbar_ui::chip_spec::PowerModeVisualState::from_spec(&spec)
        else {
            return (false, false);
        };
        let animate = self.power_mode_motion_enabled();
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
            return (false, changed);
        }
        let mut needs_bounds = false;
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
        (false, false)
    }

    /// Synchronises the Keep Awake chip's smooth width + content transition against
    /// its latest live target width. Returns `(animating, needs_window_bounds)`.
    pub(crate) fn sync_awake_transition(&mut self, index: usize, live_w: f32) -> (bool, bool) {
        let Some(id) = self.widget_visuals.get(index).map(|wv| wv.id) else {
            return (false, false);
        };
        let spec = self
            .widget_runtime
            .chip_spec(id, &self.settings, self.is_dark);
        let Some(next_state) = opentaskbar_ui::chip_spec::AwakeVisualState::from_spec(&spec) else {
            return (false, false);
        };
        let animate = self.awake_motion_enabled();
        let wv = &mut self.widget_visuals[index];
        if !animate {
            let changed = (live_w - wv.width_dips).abs() > 0.5 || wv.awake_anim.is_some();
            wv.width_dips = live_w;
            wv.awake_anim = None;
            wv.awake_state = Some(next_state);
            if changed {
                wv.last_key.clear();
            }
            return (false, changed);
        }
        let mut needs_bounds = false;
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
        (false, false)
    }

    /// Synchronizes bounded motion for the Wireless & Bluetooth Batteries dock
    /// chip (level springs, appearance switch crossfade, and single-pass plug-in
    /// charging sheen). Returns `true` while an animation frame is needed.
    pub(crate) fn sync_wireless_chip_transition(
        &mut self,
        index: usize,
        trigger_sheen: bool,
    ) -> bool {
        let animate = self.animations_effective() && self.widget_anim_gate_open();
        let spec = self.widget_runtime.chip_spec(
            self.widget_visuals[index].id,
            &self.settings,
            self.is_dark,
        );
        let Some(next_state) = WirelessChipSnapshot::from_spec(&spec) else {
            return false;
        };
        let wv = &mut self.widget_visuals[index];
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
            if widgets::registry::canonical_widget_id(self.widget_visuals[idx].id)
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
        if dynamic_island::is_modal_flyout_active() {
            return false;
        }
        // A newly enabled/removed widget changes the strip width; the window
        // must follow, or the pill stays clamped to the old window (bogus
        // overflow + scroll chevrons) until some unrelated resize happens.
        let ordering = self.content_order_drag.is_some();
        if !ordering {
            self.update_widget_overflow();
        }
        let structure_changed = !ordering && self.sync_widget_visuals();
        // A dock without widgets leaves telemetry polling to the main dock.
        if !self.renders_no_widgets() || self.overflow_runtime_settings.is_some() {
            let settings = self
                .overflow_runtime_settings
                .as_ref()
                .map_or(&self.settings, |(_, settings)| settings);
            self.widget_runtime.tick(settings);
        }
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
        let live_widths = self.measured_widget_widths();
        let mut changed = false;
        let mut width_changed = false;
        let mut awake_animating = false;
        let awake_anim_allowed = self.awake_motion_enabled();
        let power_mode_anim_allowed = self.power_mode_motion_enabled();
        // A resizing widget reflows the strip: its neighbours and the pill
        // glide from where they show (captured only when a width jumps; the
        // Keep Awake and Power Mode chips animate their own width smoothly so they skip FLIP).
        let reflow = if live_widths
            .iter()
            .zip(&self.widget_visuals)
            .any(|((_, live_w), wv)| {
                let cid = widgets::registry::canonical_widget_id(wv.id);
                let self_animated = (awake_anim_allowed && cid == "awake")
                    || (power_mode_anim_allowed && cid == "powermode");
                !self_animated && (live_w - wv.width_dips).abs() > 0.5
            }) {
            self.reflow_snapshot()
        } else {
            None
        };
        for (index, (id, live_w)) in live_widths.into_iter().enumerate() {
            let cid = widgets::registry::canonical_widget_id(id);
            if cid == "awake" {
                let (animating, needs_bounds) = self.sync_awake_transition(index, live_w);
                awake_animating |= animating;
                width_changed |= needs_bounds;
            } else if cid == "powermode" {
                let (animating, needs_bounds) = self.sync_power_mode_transition(index, live_w);
                awake_animating |= animating;
                width_changed |= needs_bounds;
            } else {
                let wv = &mut self.widget_visuals[index];
                if (live_w - wv.width_dips).abs() > 0.5 {
                    wv.width_dips = live_w;
                    wv.last_key.clear();
                    width_changed = true;
                }
                if cid == "bluetoothbattery" && self.sync_wireless_chip_transition(index, false) {
                    awake_animating = true;
                }
            }
            changed |= self.paint_dock_widget_chip(index);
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
        self.refresh_widgets()
    }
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
                widget.id,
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
    /// Crystal host owns the rim instead of the DComp border.
    pub(crate) fn paint(
        &self,
        settings: &DockSettings,
        glass_host_active: bool,
    ) -> DockSurfacePaint {
        let true_black = self.dock_background == SurfaceBackground::TrueBlack;
        // Opacity is general: Solid/TrueBlack draw the pill at the surface
        // opacity instead of forcing it opaque (only `None` is frameless).
        let bg_alpha = match self.dock_background {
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
        } else {
            self.bd_rgba.3
        };
        let user_bd =
            self.custom_border_rgb
                .unwrap_or((self.bd_rgba.0, self.bd_rgba.1, self.bd_rgba.2));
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

impl DockState {
    /// Dock background after OLED care triggers (see `effective_dock_background`).
    pub(crate) fn effective_background(&self) -> SurfaceBackground {
        effective_dock_background(&self.settings, self.oled_low_battery, self.oled_night_light)
    }

    /// Samples the OLED auto-trigger inputs. Only the enabled triggers touch the
    /// system (one `GetSystemPowerStatus` / one registry read). Returns `true` when the
    /// effective dock background changed.
    pub(crate) fn sample_oled_inputs(&mut self) -> bool {
        let before = self.effective_background();
        self.oled_low_battery = self.settings.oled_auto_trigger_enabled && {
            let threshold = u32::try_from(self.settings.oled_low_battery_threshold).unwrap_or(0);
            let battery = widgets::telemetry::sample_battery();
            threshold > 0 && battery.has_battery && !battery.on_ac && battery.percent <= threshold
        };
        self.oled_night_light = self.settings.oled_auto_on_night_light
            && widgets::telemetry::read_night_light().unwrap_or(false);
        self.effective_background() != before
    }

    /// Display-care work on the existing 2 s widget timer (never per frame): OLED
    /// auto-triggers, the burn-in shift step and ambient-mode idle dimming.
    pub(crate) fn display_care_tick(&mut self) {
        if self.sample_oled_inputs() {
            self.rebuild_theme_surfaces();
            self.update_visuals();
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
        self.clear_edit_visuals();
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

        let mut glass_cfg = design::spatial_glass::SpatialGlassConfig::from_settings(
            &self.settings,
            dock_background,
            self.settings.dock_opacity,
            is_dark,
            false,
        );
        if dock_background != SurfaceBackground::TrueBlack {
            let (tint, rim) =
                design::theme::theme_surface_tint("DockMaterial", "DockBorderMaterial");
            let frosty = self.settings.active_shell_preset.as_deref() == Some("frosty_glass");
            let icy_tint = if is_dark {
                (65, 93, 124)
            } else {
                (222, 240, 255)
            };
            glass_cfg = glass_cfg.with_theme_tint(
                tint.or(frosty.then_some(icy_tint)),
                rim.or(frosty.then_some((230, 246, 255))),
            );
        }
        if glass_cfg.enabled {
            if let Some(ref mut glass) = self.spatial_glass {
                glass.apply_config(glass_cfg);
            } else {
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
        let paint = snapshot.paint(&self.settings, glass_host_active);
        let true_black = paint.true_black;
        let bg_alpha = paint.bg_alpha;
        let bd_alpha = paint.bd_alpha;
        let user_bd = paint.user_bd;
        let pill_bg = paint.pill_bg;
        let create_pill = || {
            self.dcomp.create_pill_nodes(
                radius * dpi,
                pill_h * dpi,
                (pill_bg.0, pill_bg.1, pill_bg.2, bg_alpha),
                (user_bd.0, user_bd.1, user_bd.2, bd_alpha),
                dpi,
                self.settings.dock_border_thickness.clamp(0.0, 8.0) as f32,
                true_black
                    || snapshot.effective_background == SurfaceBackground::Solid
                    || self.settings.glass_rim_style == GlassRimStyle::None,
            )
        };
        if let Ok(pill) = create_pill() {
            self.pill = pill;
        }
        self.pill_tray = if self.settings.dock_shell_style == DockShellStyle::SplitIslands {
            create_pill().ok()
        } else {
            None
        };
        let bubble_px = (icon_container_size_dips_with(self.size_profile()) * dpi).ceil() as u32;
        let bubble_radius = match self.settings.dock_corner_style {
            DockCornerStyle::Capsule
                if self.settings.active_shell_preset.as_deref() == Some("os26_liquid_glass") =>
            {
                15.0 * dpi
            }
            DockCornerStyle::Capsule => bubble_px as f32 * 0.5,
            DockCornerStyle::Squircle => 15.0 * dpi,
            DockCornerStyle::Subtle => 7.0 * dpi,
            DockCornerStyle::Theme | DockCornerStyle::Unknown => 10.0 * dpi,
        };
        self.icon_bubble = match self.settings.icon_container_style {
            IconContainerStyle::None => None,
            style => self
                .dcomp
                .create_icon_bubble_surface(
                    bubble_px,
                    bubble_radius,
                    pill_rgb,
                    self.settings.icon_container_opacity as f32,
                    style == IconContainerStyle::FrostedBubble,
                )
                .ok(),
        };
        for sv in &mut self.slot_visuals {
            sv.bound_secondary_source = String::new();
            for cell in &mut sv.mosaic_cells {
                cell.bound_source = String::new();
            }
        }
        self.active_tile = (self.settings.active_indicator_style == ActiveIndicatorStyle::Tile)
            .then(|| {
                self.dcomp.create_rounded_rect_surface(
                    bubble_px,
                    bubble_px,
                    bubble_radius,
                    rgba(accent, 0.25),
                )
            })
            .and_then(Result::ok);
        self.attention_tile = self
            .dcomp
            .create_rounded_rect_surface(
                bubble_px,
                bubble_px,
                bubble_radius,
                rgba(ATTENTION_AMBER, ATTENTION_TILE_ALPHA),
            )
            .ok();
        let shell_px = (base * dpi).ceil() as u32;
        let shell_accent = design::active_palette(is_dark).accent;
        if let Ok(s) = self.dcomp.create_shell_pill_surface(
            shell_px,
            10.0 * layout::small_dock_factor(pill_h) * dpi,
            hover_rgb,
            is_dark,
            false,
            shell_accent,
        ) {
            self.shell_bg_hover = s;
        }
        if let Ok(s) = self.dcomp.create_shell_pill_surface(
            shell_px,
            10.0 * layout::small_dock_factor(pill_h) * dpi,
            press_rgb,
            is_dark,
            true,
            shell_accent,
        ) {
            self.shell_bg_press = s;
        }
        let glyph_px = shell_glyph_surface_px(base, pill_h, dpi, self.icon_bubble.is_some());
        self.shell_glyph_surf_px = glyph_px;
        for (idx, glyph) in [ShellGlyph::Start, ShellGlyph::Search, ShellGlyph::TaskView]
            .into_iter()
            .enumerate()
        {
            let tint = shell_button_color(&self.settings, ShellButton::ALL[idx]);
            if let Ok(s) = self
                .dcomp
                .create_tinted_shell_glyph_surface(glyph, glyph_px, is_dark, tint)
            {
                self.shell_icons[idx].set_content(Some(&s));
            }
        }
        if let Ok(s) = self.dcomp.create_rounded_rect_surface(
            (1.5 * dpi).ceil() as u32,
            (layout::divider_height_dips(pill_h) * dpi).ceil() as u32,
            0.75 * dpi,
            div_rgb,
        ) {
            self.divider.set_content(Some(&s));
            self.widget_divider.set_content(Some(&s));
        }
        let se_w_px = (SCROLL_EDGE_W_DIPS * dpi).ceil() as u32;
        let se_h_px = (pill_h * dpi).ceil() as u32;
        if let Ok(s) = self.dcomp.create_scroll_edge_surface(
            true,
            se_w_px,
            se_h_px,
            radius * dpi,
            pill_rgb,
            dock_background != SurfaceBackground::None,
            is_dark,
            false,
            dpi,
        ) {
            self.scroll_prev_surf = s;
        }
        if let Ok(s) = self.dcomp.create_scroll_edge_surface(
            true,
            se_w_px,
            se_h_px,
            radius * dpi,
            pill_rgb,
            dock_background != SurfaceBackground::None,
            is_dark,
            true,
            dpi,
        ) {
            self.scroll_prev_hover_surf = s;
        }
        if let Ok(s) = self.dcomp.create_scroll_edge_surface(
            false,
            se_w_px,
            se_h_px,
            radius * dpi,
            pill_rgb,
            dock_background != SurfaceBackground::None,
            is_dark,
            false,
            dpi,
        ) {
            self.scroll_next_surf = s;
        }
        if let Ok(s) = self.dcomp.create_scroll_edge_surface(
            false,
            se_w_px,
            se_h_px,
            radius * dpi,
            pill_rgb,
            dock_background != SurfaceBackground::None,
            is_dark,
            true,
            dpi,
        ) {
            self.scroll_next_hover_surf = s;
        }
        if let Ok(s) =
            self.dcomp
                .create_shell_glyph_surface(ShellGlyph::TrayChevron, glyph_px, is_dark)
        {
            self.tray_node.set_content(Some(&s));
        }
        let bin_target_px = super::state::recycle_bin_surface_px(self.size_profile().icon, dpi);
        if let Ok((empty, empty_px)) = super::state::create_recycle_bin_surface(
            &self.dcomp,
            false,
            bin_target_px,
            glyph_px,
            is_dark,
        ) {
            self.bin_empty_surf = empty;
            self.bin_empty_surf_px = empty_px;
        }
        if let Ok((full, full_px)) = super::state::create_recycle_bin_surface(
            &self.dcomp,
            true,
            bin_target_px,
            glyph_px,
            is_dark,
        ) {
            self.bin_full_surf = full;
            self.bin_full_surf_px = full_px;
        }
        self.bin_node.set_content(Some(if self.bin_is_full {
            &self.bin_full_surf
        } else {
            &self.bin_empty_surf
        }));
        let (_, dot_max, dot_height, dot_radius) =
            indicator_dimensions(self.settings.active_indicator_style);
        let dot_h_px = (dot_height * dpi).ceil() as u32;
        if let Ok(s) = self.dcomp.create_rounded_rect_surface(
            (dot_max * dpi).ceil() as u32,
            dot_h_px,
            dot_radius * dpi,
            dot_act_rgb,
        ) {
            self.dot_active = s;
        }
        if let Ok(s) = self.dcomp.create_rounded_rect_surface(
            (dot_max * dpi).ceil() as u32,
            dot_h_px,
            dot_radius * dpi,
            rgba(ATTENTION_AMBER, 1.0),
        ) {
            self.dot_attention = s;
        }
        let badge_dot_px = (10.0 * dpi).ceil().max(6.0) as u32;
        if let Ok(s) = self.dcomp.create_rounded_rect_surface(
            badge_dot_px,
            badge_dot_px,
            badge_dot_px as f32 * 0.5,
            (0xe8, 0x11, 0x23, 1.0),
        ) {
            self.badge_dot_surf = s;
        }
        for sv in &mut self.slot_visuals {
            sv.bound_dot_state = 255;
            sv.badge_count = 0;
        }
        if let Some(surf) = icon_cache::extract_default_folder_icon()
            .and_then(|raw| self.dcomp.create_app_icon_surface(&raw).ok())
        {
            self.folder_fallback_surf = Some(surf);
        }
        for sv in &mut self.stack_visuals {
            sv.bound_source.clear();
            sv.bound_has_icon = false;
            sv.bound_surface_gen = 0;
        }
        // Glyph halos follow the (possibly just-changed) pill tone; entries
        // whose halo flips get a fresh generation so visuals rebind above.
        self.refresh_icon_backdrops();
        self.rebuild_visual_tree();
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
    /// in memory, so persist that change before re-reading it from disk.
    pub(crate) fn flush_deferred_settings_reload(&mut self) {
        if !layout::take_deferred_reload(&mut self.settings_reload_pending) {
            return;
        }
        let commit = self.commit_widget_removal();
        if commit == edit_mode::RemovalCommit::AlreadySaved {
            if self.reload_msg != 0 {
                // SAFETY: same asynchronous reload broadcast as persisted dock drags.
                unsafe {
                    PostMessageW(HWND_BROADCAST, self.reload_msg, self.hwnd, 0);
                }
            }
            return;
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
    }

    pub(crate) fn sync_keyboard_focus_visual(&mut self, cells: &[layout::PlacedCell], dpi: f32) {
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
        let (left, top, right, bottom) = rect;
        let (left, right) = (left + slide_x, right + slide_x);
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
            let Ok(surface) = self.dcomp.create_keyboard_focus_surface(
                width_px,
                height_px,
                margin_px as f32,
                stroke_px as f32,
                radius_px as f32,
                color,
            ) else {
                self.keyboard_focus_scroll_node.hide();
                self.keyboard_focus_pill_node.hide();
                return;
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

/// Whether a completely hidden dock owes a full telemetry refresh. The half-second of
/// slack keeps timer jitter from pushing a due refresh out by another whole period.
#[must_use]
pub(crate) fn hidden_refresh_due(last: Instant, now: Instant) -> bool {
    now.saturating_duration_since(last) + Duration::from_millis(500) >= WIDGETS_HIDDEN_REFRESH
}
