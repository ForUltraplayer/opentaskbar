#![allow(clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_untyped)]
#![allow(clippy::map_unwrap_or)]
use crate::dock::*;

/// AppBar reason tag for the main dock's own work-area reservation while
/// Explorer's native taskbar is still enabled.
pub(crate) const STANDALONE_APPBAR_REASON: &str = "main-standalone-dock";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct NativeBarRefresh {
    reserve_strip: bool,
    sync_controls: bool,
}

fn native_bar_refresh(
    is_secondary: bool,
    replacement_enabled: bool,
    appbar_managed: bool,
) -> NativeBarRefresh {
    // A main dock on another display can already own an AppBar when
    // replacement ends. It still has to release the Windows shortcuts and flyouts.
    let sync_controls = !is_secondary && !replacement_enabled;
    NativeBarRefresh {
        reserve_strip: sync_controls && !appbar_managed,
        sync_controls,
    }
}

/// Identity of the settings file as last written by this dock: length plus
/// modification time. A reload compares it before reusing the saved snapshot;
/// any other writer changes at least one of the two.
fn settings_file_stamp(path: &Path) -> Option<(u64, Option<std::time::SystemTime>)> {
    std::fs::metadata(path)
        .ok()
        .map(|metadata| (metadata.len(), metadata.modified().ok()))
}

/// Find a visible maximized application on this monitor, even when another
/// monitor owns the foreground. Used only for explicit geometry diagnostics.
fn maximized_monitor_frame(monitor: usize) -> Option<(usize, RECT)> {
    use windows_sys::Win32::Graphics::Dwm::{
        DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GWL_EXSTYLE, GetWindowLongPtrW, GetWindowThreadProcessId, IsIconic,
        IsWindowVisible, IsZoomed, WS_EX_TOOLWINDOW,
    };

    struct Search {
        monitor: usize,
        process: u32,
        frame: Option<(usize, RECT)>,
    }

    unsafe extern "system" fn visit(hwnd: HWND, data: LPARAM) -> i32 {
        // SAFETY: EnumWindows invokes this callback synchronously with the live Search pointer.
        let search = unsafe { &mut *(data as *mut Search) };
        // SAFETY: Win32 queries accept enumerated HWNDs, including windows destroyed mid-scan.
        unsafe {
            let mut process = 0;
            GetWindowThreadProcessId(hwnd, &raw mut process);
            if process == search.process
                || IsWindowVisible(hwnd) == 0
                || IsIconic(hwnd) != 0
                || IsZoomed(hwnd) == 0
                || GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW != 0
                || MonitorFromWindow(hwnd, 0) as usize != search.monitor
            {
                return 1;
            }
            let mut cloaked = 0u32;
            if DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED as u32,
                (&raw mut cloaked).cast(),
                std::mem::size_of_val(&cloaked) as u32,
            ) != 0
                || cloaked != 0
            {
                return 1;
            }
            let mut frame = RECT::default();
            if DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS as u32,
                (&raw mut frame).cast(),
                std::mem::size_of_val(&frame) as u32,
            ) == 0
                && frame.right > frame.left
                && frame.bottom > frame.top
            {
                search.frame = Some((hwnd as usize, frame));
                return 0;
            }
        }
        1
    }

    // SAFETY: Search remains live until the synchronous enumeration returns.
    unsafe {
        let mut search = Search {
            monitor,
            process: GetCurrentProcessId(),
            frame: None,
        };
        EnumWindows(Some(visit), (&raw mut search) as LPARAM);
        search.frame
    }
}

impl DockState {
    fn replace_settings(&mut self, next: DockSettings) {
        let previous_show_desktop_mode = self.settings.show_desktop_mode;
        let mut next = next;
        crate::runtime_mode::apply_overrides(&mut next);
        if self.settings != next {
            self.cancel_genie(true);
            self.invalidate_layout();
            design::glass_guard::update_look(design::glass_guard::look_hash(&next));
        }
        let had_widgets = !self.renders_no_widgets();
        self.personal
            .settings_changed(self.settings.personalization.groups != next.personalization.groups);
        self.icon_animations = next.icon_animations.sanitized();
        self.settings = next;
        self.overflow_runtime_settings = None;
        self.overflow_last_check = None;
        self.effective.window.set(None);
        alt_tab_3d::apply_settings(&self.settings);
        super::super::genie::update_renderer(&self.settings);
        self.release_genie_snapshots_if_disabled();
        if had_widgets && self.renders_no_widgets() {
            self.release_widget_runtime_state();
        }
        // Turning `Win+D` interception off hands the shortcut back to Windows,
        // which cannot restore windows this engine minimized: put them back first.
        if crate::dock::layout::show_desktop_mode_change_needs_restore(
            previous_show_desktop_mode,
            self.settings.show_desktop_mode,
        ) {
            self.restore_show_desktop_after_mode_change();
        }
    }

    /// A dock that stopped rendering widgets (secondary widgets turned off) no
    /// longer polls telemetry, so drop everything its runtime retained instead of
    /// keeping stale readings, histories and caches alive. The box keeps its
    /// address; a fresh runtime starts polling again if widgets come back.
    fn release_widget_runtime_state(&mut self) {
        *self.widget_runtime = WidgetRuntime::with_shared_telemetry(&self.settings);
        self.widget_runtime.install_host_callbacks(
            std::sync::Arc::new(crate::dock::spawn_settings_for_widget),
            std::sync::Arc::new(|target, action| {
                crate::dock::post_genie_window_action(target, action)
            }),
            std::sync::Arc::new(crate::dock::notify_widget_data_ready),
        );
        self.ai_reset_watches = Vec::new();
        self.ai_reset_alerts = Vec::new();
    }

    /// Writes this dock's settings change after merging it onto the current file,
    /// so a concurrent Settings edit is kept instead of overwritten.
    ///
    /// When the file changed since this dock last loaded or wrote it (typically a
    /// Settings edit), the local snapshot is first rebased onto the newer file so
    /// the follow-up reload keeps every field instead of reverting the other edit.
    /// A file that is absent is a clean first run and is written normally; a file
    /// that exists but cannot be read is protected from being overwritten.
    pub(crate) fn save_settings_change(&mut self, path: &Path) -> std::io::Result<()> {
        // Local edits (including widget removal and reorder) precede the save.
        self.effective.refresh_widget_list(&self.settings);
        // A file that is still unreadable must not be replaced by the defaults
        // this dock runs on: that would discard every stored preference. A
        // readable file clears the flag again in `reload_settings_live`.
        if self.settings_unreadable.is_some() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "settings file is unreadable; refusing to overwrite it",
            ));
        }
        // Read, merge and write under one lock: an unlocked read followed by a
        // separate write let a concurrent Settings/island save land in between and
        // be silently overwritten by this dock's merged snapshot.
        let mut edited = self.settings.clone();
        if !self.settings.mirror_main_dock {
            let id = self.monitor.settings_id();
            let baseline = scoped_dock_settings(
                self.settings_baseline.clone(),
                &self.monitor,
                self.is_secondary,
            );
            let pins = monitor_pin_snapshot(&edited);
            if pins != monitor_pin_snapshot(&baseline) {
                edited.monitor_dock_pins.insert(id.to_owned(), pins);
            }
            // The live view contains this monitor's pins. Keep the shared values
            // intact when merging the edit into the persisted settings.
            apply_monitor_pin_snapshot(&mut edited, &monitor_pin_snapshot(&self.settings_baseline));
        }
        if self.is_secondary && self.monitor.stable_id.is_some() {
            let id = self.monitor.settings_id();
            if let Some(profile) = self.settings_baseline.monitor_dock_profile(id).cloned() {
                let baseline = &self.settings_baseline;
                let scoped_baseline = scoped_dock_settings(baseline.clone(), &self.monitor, true);
                if matches!(
                    profile.mode,
                    settings::MonitorDockMode::FullDock | settings::MonitorDockMode::WidgetsOnly
                ) {
                    let widgets_changed = edited.enabled_widgets != scoped_baseline.enabled_widgets
                        || edited.show_clock_widget != scoped_baseline.show_clock_widget
                        || edited.show_system_stats_widget
                            != scoped_baseline.show_system_stats_widget;
                    let order_changed = edited.widget_order != scoped_baseline.widget_order;
                    if widgets_changed || order_changed {
                        if widgets_changed {
                            let mut widgets = edited.enabled_widgets.clone();
                            for (name, enabled) in [
                                ("Clock", edited.show_clock_widget),
                                ("SystemStats", edited.show_system_stats_widget),
                            ] {
                                if enabled
                                    && !widgets.iter().any(|widget| {
                                        settings::canonical_widget_setting_id(widget)
                                            .eq_ignore_ascii_case(name)
                                    })
                                {
                                    widgets.push(name.to_owned());
                                }
                            }
                            edited.monitor_dock_profile_mut(id).widgets = Some(widgets);
                        }
                        if order_changed {
                            let order = edited.widget_order.clone();
                            edited.monitor_dock_profile_mut(id).widget_order = Some(order);
                        }
                    }
                }
                if profile.mode != settings::MonitorDockMode::Inherit {
                    edited.show_on_all_monitors = baseline.show_on_all_monitors;
                    edited.mirror_main_dock = baseline.mirror_main_dock;
                    edited.secondary_widgets = baseline.secondary_widgets;
                    edited.show_start_button = baseline.show_start_button;
                    edited.show_search_button = baseline.show_search_button;
                    edited.show_task_view_button = baseline.show_task_view_button;
                    edited.show_notification_center_button =
                        baseline.show_notification_center_button;
                    edited.show_desktop_button = baseline.show_desktop_button;
                    edited.show_tray_button = baseline.show_tray_button;
                    edited.show_recycle_bin = baseline.show_recycle_bin;
                    match baseline.extra.get("secondary_light_strip") {
                        Some(value) => {
                            edited
                                .extra
                                .insert("secondary_light_strip".into(), value.clone());
                        }
                        None => {
                            edited.extra.remove("secondary_light_strip");
                        }
                    }
                }
                if profile.background.is_some() {
                    edited.dock_background = baseline.dock_background;
                }
                if profile.opacity.is_some() {
                    edited.dock_opacity = baseline.dock_opacity;
                }
                if profile.size.is_some() {
                    edited.size = baseline.size;
                }
                if profile.edge.is_some() {
                    edited.edge = baseline.edge;
                }
                if profile.shell_style.is_some() {
                    edited.dock_shell_style = baseline.dock_shell_style;
                }
                if profile.auto_hide.is_some() {
                    edited.auto_hide = baseline.auto_hide;
                }
                if profile.width_mode.is_some() {
                    edited.dock_width_mode = baseline.dock_width_mode;
                }
                if profile.width_pixels.is_some() {
                    edited.dock_width_pixels = baseline.dock_width_pixels;
                }
                if profile.width_percent.is_some() {
                    edited.dock_width_percent = baseline.dock_width_percent;
                }
                if profile.height_mode.is_some() {
                    edited.dock_height_mode = baseline.dock_height_mode;
                }
                if profile.height_pixels.is_some() {
                    edited.dock_height_pixels = baseline.dock_height_pixels;
                }
                if profile.height_percent.is_some() {
                    edited.dock_height_percent = baseline.dock_height_percent;
                }
                if profile.apps.is_some() {
                    edited.secondary_apps = baseline.secondary_apps;
                }
                if profile.widgets.is_some()
                    || matches!(
                        profile.mode,
                        settings::MonitorDockMode::FullDock
                            | settings::MonitorDockMode::WidgetsOnly
                    )
                {
                    edited.enabled_widgets.clone_from(&baseline.enabled_widgets);
                    edited.show_clock_widget = baseline.show_clock_widget;
                    edited.show_system_stats_widget = baseline.show_system_stats_widget;
                }
                if profile.widget_order.is_some()
                    || matches!(
                        profile.mode,
                        settings::MonitorDockMode::FullDock
                            | settings::MonitorDockMode::WidgetsOnly
                    )
                {
                    edited.widget_order.clone_from(&baseline.widget_order);
                }
            }
        }
        let merged = settings::update_settings(path, |latest| {
            let merged = match latest {
                Ok(latest) if latest != self.settings_baseline => {
                    settings::merge_edited_settings(&self.settings_baseline, &edited, latest)
                        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?
                }
                Ok(_) => edited,
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => edited,
                // The file became unreadable between load and save. Writing the in-memory
                // snapshot would replace a recoverable file (and its `extra` keys) with
                // defaults, so refuse until the user chooses to overwrite it.
                Err(err) => {
                    return Err(std::io::Error::new(
                        err.kind(),
                        format!(
                            "settings file became unreadable; refusing to overwrite it ({err})"
                        ),
                    ));
                }
            };
            Ok(Some(merged))
        })?
        .ok_or_else(|| std::io::Error::other("settings update did not produce a snapshot"))?;
        let mut reloaded = scoped_dock_settings(merged.clone(), &self.monitor, self.is_secondary);
        crate::runtime_mode::apply_overrides(&mut reloaded);
        self.settings = reloaded;
        self.effective.refresh_widget_list(&self.settings);
        // Only a successful write becomes the new baseline: on failure memory and
        // disk still agree on the old baseline, so the next attempt re-merges.
        self.settings_baseline = merged;
        // The reload that follows a save can apply this snapshot instead of
        // reading the same bytes back, as long as no other writer touched the file.
        self.saved_settings_stamp = settings_file_stamp(path);
        Ok(())
    }

    pub(crate) fn reload_settings_live(&mut self) {
        // Display/DPI changes rebuild the docks with a fresh monitor snapshot.
        // Ordinary live edits can arrive every 33 ms; reuse that snapshot here.
        let path = settings::settings_path();
        // A save by this dock already put the merged snapshot into the baseline.
        // Applying it directly avoids a second read and two JSON parses; the
        // stamp check keeps a concurrent writer's newer file authoritative.
        if let Some(stamp) = self.saved_settings_stamp.take()
            && settings_file_stamp(&path) == Some(stamp)
            && !crate::dock::monitors::migrate_reloaded_monitor_bindings(
                &path,
                &mut self.settings_baseline,
                &self.all_monitors,
            )
        {
            self.settings_unreadable = None;
            let saved = self.settings_baseline.clone();
            self.apply_settings_snapshot(saved);
            return;
        }
        let mut loaded = settings::load_with_recovery(&path);
        if self.settings_unreadable.is_none()
            && loaded.unreadable.is_none()
            && crate::dock::monitors::migrate_reloaded_monitor_bindings(
                &path,
                &mut loaded.settings,
                &self.all_monitors,
            )
        {
            // The migration re-read the file under the write lock. Use the latest
            // persisted snapshot, including any concurrently saved Settings edits.
            loaded = settings::load_with_recovery(&path);
        }
        // Clear the sticky rejection once the file loads again (for example
        // after Settings repaired it): the dock then runs on the file's
        // content, so saving is safe. While it stays unreadable, keep the
        // protection session-wide: this dock must never replace it with the
        // defaults it is running on.
        self.settings_unreadable = loaded.unreadable;
        self.settings_baseline = loaded.settings.clone();
        self.apply_settings_snapshot(loaded.settings);
    }

    /// Applies one settings snapshot to the dock: rebuilds every surface that
    /// depends on it and refreshes the derived state. The caller owns
    /// [`Self::settings_baseline`].
    fn apply_settings_snapshot(&mut self, settings: DockSettings) {
        let next = scoped_dock_settings(settings, &self.monitor, self.is_secondary);
        crate::widgets::developer::poll(&next, true);
        if self.settings != next {
            let _ = self.cancel_widget_or_stack_drag();
        }
        if monitor_topology_changed(&self.settings, &next)
            || ((self.settings.show_on_all_monitors || !self.monitor.is_primary)
                && (self.settings.auto_hide != next.auto_hide))
        {
            self.replace_settings(next);
            if crate::dock::run::request_rebuild(crate::dock::run::RebuildReason::Settings) {
                opentaskbar_core::log::info(
                    "Dock rebuild requested: monitor topology or auto-hide settings changed.",
                );
                unsafe {
                    PostQuitMessage(0);
                }
            }
            return;
        }
        // A dragged slider reloads many times a second. Redraw only what depends
        // on size, and ignore a queued broadcast for a value already applied.
        let appearance = SystemAppearance::read(next.theme);
        let theme_changed = self.applied_appearance() != appearance;
        if !theme_changed && is_animation_only_change(&self.settings, &next) {
            self.apply_animations_live(next);
            return;
        }
        if !theme_changed && is_sizing_only_change(&self.settings, &next) {
            self.apply_sizing_live(next);
            return;
        }
        if self.size_settle_pending {
            if !theme_changed && self.settings == next {
                return;
            }
            self.cancel_size_settle();
        }
        // Re-resolve effective geometry/density for this monitor before any
        // rebuild; the cached values feed every subsequent hot-path frame.
        self.effective =
            EffectiveMetrics::beside_native_bar(&next, &self.monitor, self.effective.native_bar);
        self.replace_settings(next);
        self.sync_clipboard_history_listener();
        self.sync_screen_time_tracking();
        // Settings reload is a full rebuild: styles/visibility may have changed
        // outside the per-frame sync, so force a fresh native-state read.
        self.invalidate_native_visibility();
        self.manual_hidden_override = None;
        self.widget_runtime.sync_countdown_default(&self.settings);
        crate::platform::launcher_compat::set_enabled(self.settings.command_palette_compat_enabled);
        set_win_key_reveal_gate(&self.settings);
        sync_replace_volume_osd(&self.settings);
        crate::dock::run::set_tray_keyboard_gate(&self.settings);
        crate::dock::run::sync_show_desktop_shortcut(&self.settings);
        sync_keyboard_hook(keyboard_hook_required_for(&self.settings));
        crate::apply_native_flyout_reposition(&self.settings);
        self.refresh_shell_button_anchors();
        // The Settings window runs in a separate process: apply its language change here too.
        loc::set_language(&self.settings.language);
        design::fonts::apply_settings(&self.settings);
        crate::dock::ui_font::restore_missing(&self.settings);
        // Live theme engine: theme pack, Windows accent layer and editor
        // token overrides are re-synced in one atomic snapshot before any
        // surface is rebuilt. The animated variant eases colour-source
        // changes over the shared motion token (reduced motion applies them
        // instantly).
        crate::design::theme::sync_from_settings_animated(&self.settings);
        // `ui_font_family` / `ui_font_size` / `InterfaceFont` apply immediately.
        self.dcomp.clear_text_format_cache();
        self.sample_oled_inputs();
        if !self.settings.ambient_mode_enabled {
            self.set_ambient_dim(false);
        }
        if !self.is_secondary {
            register_global_hotkeys_if_changed(self.hwnd as HWND, &self.settings);
        }
        self.hovered_tray_pin = None;
        self.pressed_tray_pin = None;
        let updated_fps = Self::compute_target_fps(&self.settings, &self.monitor.device_name);
        self.target_fps.store(updated_fps, Ordering::Relaxed);
        crate::ui::flyout::set_motion_prefs(self.animations_effective(), updated_fps);
        self.sync_micro_animations();
        self.is_dark = appearance.is_dark;
        self.system_colors = appearance.system_colors;
        self.system_transparency = appearance.transparency;
        if let Some(ref mut island) = self.dynamic_island {
            island.apply(&self.settings, &self.all_monitors, self.is_dark);
        }
        sync_island_alert_forwarding(&self.settings);
        if !self.is_secondary {
            sync_radio_state_monitor(&self.settings);
        }
        self.pins = load_effective_pins(&self.settings);
        for wv in &mut self.widget_visuals {
            wv.last_key.clear();
        }
        self.tooltip_cache = None;
        // An expired transition record lingers until the next commit, so the
        // activity (not mere existence) decides whether this rebuild is final.
        let theme_generation = design::theme::ThemeManager::generation();
        let theme_fading = design::theme::ThemeManager::theme_transition_active();
        self.rebuild_theme_surfaces();
        // An immediate sync left no running transition: this rebuild is final.
        // While a fade runs, the VSync loop paints the remaining frames.
        if !theme_fading {
            self.theme_painted_generation = Some(theme_generation);
        }
        self.sync_shell_reservation();
        // Preserve the user's current scroll position across widget additions/removals so
        // removing a widget never snaps the taskbar back to the leading edge; clamp safely
        // to the updated strip bounds after visuals and window size are synced.
        let preserved_scroll = self.scroll_target.max(0.0);
        self.hovered_widget = None;
        self.hovered_widget_sub = None;
        self.hovered_stack = None;
        self.hovered_idx = None;
        self.hovered_scroll = None;
        self.tooltip_cache = None;
        self.tooltip_node.hide();
        self.sync_live_tray_icons();
        self.request_tray_refresh();
        self.sync_slots(false);
        // Bring widget and folder-stack visuals in line with the new settings
        // *before* sizing the window. Sizing first measured the previous
        // widget/stack set, and the later `sync_widget_visuals` rebuild never
        // re-sized, so enabling widgets left the window (and the pill clamped
        // to it) at the old width with a scrolling strip.
        let widgets_rebuilt = self.sync_widget_visuals();
        if !widgets_rebuilt && (self.stack_visuals_stale() || self.tray_pin_visuals_stale()) {
            self.rebuild_visual_tree();
        }
        self.sync_window_bounds();
        if !layout::split_island_capsule(&self.settings) {
            let max_scroll = self.live_scroll_metrics().max_scroll;
            let clamped_scroll = preserved_scroll.clamp(0.0, max_scroll);
            self.scroll_offset = clamped_scroll;
            self.scroll_target = clamped_scroll;
        }
        // Settings reload is a deliberate full rebuild, not a hot-path wake-up.
        self.widget_runtime.poll_now();
        let _ = self.refresh_widgets();
        self.evaluate_auto_hide();
        self.update_visuals();
        // A theme-source change may have started a transition; wake the VSync
        // producer so its frames are actually driven (no-op when settled).
        if design::theme::ThemeManager::theme_transition_active() {
            self.ensure_animation();
        }
        // The rebuild settled: reclaim the transient D2D/DComp/GDI working-set pages
        // it touched (throttled to once per WORKING_SET_TRIM_INTERVAL).
        maybe_trim_working_set();
    }

    /// Resizes the dock in place. Every surface is prepared before the window
    /// moves, so the move and the new frame reach the screen together. Slow
    /// shell work waits for `settle_live_resize`.
    pub(crate) fn apply_sizing_live(&mut self, next: DockSettings) {
        if self.settings.edge != next.edge {
            self.clear_edit_visuals();
        }
        let old_profile = self.effective.size_profile(&self.settings);
        let old_base = old_profile.cell;
        let old_pill_h = self
            .effective
            .height_dips
            .unwrap_or_else(|| pill_height_dips(&self.settings));
        let next_effective =
            EffectiveMetrics::beside_native_bar(&next, &self.monitor, self.effective.native_bar);
        let next_profile = next_effective.size_profile(&next);
        let next_base = next_profile.cell;
        let next_pill_h = next_effective
            .height_dips
            .unwrap_or_else(|| pill_height_dips(&next));
        let chip_geometry_changed = old_base != next_base || old_pill_h != next_pill_h;
        self.effective = next_effective;
        self.replace_settings(next);
        // Clear stale hover, fisheye, spring velocity, and cached layout state so
        // rapid slider changes always compute one coherent geometry snapshot.
        self.hovered_widget = None;
        self.hovered_widget_sub = None;
        self.hovered_stack = None;
        self.hovered_idx = None;
        self.hovered_scroll = None;
        self.hover_mouse_x = None;
        self.stack_hover_x = None;
        // Reset to the uncapped session maximum, NOT 1.0: several consumers
        // apply session_max_scale as a plain `.min()` cap, so 1.0 would pin
        // magnification at the merge-target floor and keep the spring awake.
        self.session_max_scale = layout::MAX_FISHEYE_SCALE;
        self.hover_rest_sm = None;
        self.shell_scales = [1.0; ShellButton::ALL.len()];
        self.shell_velocities = [0.0; ShellButton::ALL.len()];
        self.tray_hover_scale = 1.0;
        self.tray_hover_vel = 0.0;
        self.bin_hover_scale = 1.0;
        self.bin_hover_vel = 0.0;
        for slot in &mut self.slots {
            slot.scale = 1.0;
            slot.scale_velocity = 0.0;
            slot.slide_x = 0.0;
            slot.slide_vel_x = 0.0;
        }
        for sv in &mut self.stack_visuals {
            sv.scale = 1.0;
            sv.scale_velocity = 0.0;
        }
        self.tooltip_cache = None;
        self.tooltip_node.hide();
        let preserved_scroll = self.scroll_target.max(0.0);
        if chip_geometry_changed {
            self.rebuild_theme_surfaces();
        }
        let mut awake_animating = false;
        for (index, width_dips) in self.measured_widget_widths().into_iter().enumerate() {
            let is_awake =
                widgets::registry::canonical_widget_id(self.widget_visuals[index].id.as_str())
                    == "awake";
            if !chip_geometry_changed
                && is_awake
                && self.eases_own_width(
                    index,
                    &self.dock_spec(self.widget_visuals[index].id.as_str()),
                )
            {
                let (animating, _) = self.sync_awake_transition(index, width_dips);
                awake_animating |= animating;
                if animating {
                    self.paint_dock_widget_chip(index);
                }
                continue;
            }
            let widget_geometry_changed = self.widget_visuals[index].width_dips != width_dips
                || self.widget_visuals[index].awake_anim.is_some();
            let tail_dips = self.expanded_tail_dips(self.widget_visuals[index].id.as_str());
            self.widget_visuals[index].width_dips = width_dips;
            self.widget_visuals[index].tail_dips = tail_dips;
            self.widget_visuals[index].awake_anim = None;
            if self.animates_awake_chip(&self.widget_visuals[index].id) {
                let spec = self.dock_spec(self.widget_visuals[index].id.as_str());
                self.widget_visuals[index].awake_state =
                    opentaskbar_ui::chip_spec::AwakeVisualState::from_spec(spec.unstyled());
            }
            if chip_geometry_changed || widget_geometry_changed {
                self.paint_dock_widget_chip(index);
            }
        }
        // A size change can move the tray-pin width budget, leaving the visuals
        // with a stale count; rebuild (prune/grow) before sizing the window.
        if self.tray_pin_visuals_stale() {
            self.rebuild_visual_tree();
        }
        self.sync_window_bounds();
        if awake_animating {
            self.ensure_animation();
        }
        let max_scroll = self.live_scroll_metrics().max_scroll;
        let clamped_scroll = preserved_scroll.clamp(0.0, max_scroll);
        self.scroll_offset = clamped_scroll;
        self.scroll_target = clamped_scroll;
        self.update_visuals();
        self.arm_size_settle();
    }

    /// Takes new animation settings without rebuilding anything.
    fn apply_animations_live(&mut self, next: DockSettings) {
        self.replace_settings(next);
        self.hover_effects.clear();
        self.sync_micro_animations();
        // A larger magnification needs more room above the dock.
        self.sync_window_bounds();
        self.update_visuals();
        // Shares the settle timer, which also absorbs duplicate broadcasts.
        self.arm_size_settle();
    }

    /// Applies the micro animation option to the menus and forgets badges it no longer moves.
    fn sync_micro_animations(&mut self) {
        let enabled = micro_animations_effective(&self.settings);
        crate::ui::menu::set_transitions_enabled(enabled);
        if !enabled {
            self.badge_motion.clear();
        }
    }

    fn arm_size_settle(&mut self) {
        self.size_settle_pending = true;
        let armed = unsafe { SetTimer(self.hwnd as HWND, TIMER_SIZE_SETTLE, SIZE_SETTLE_MS, None) };
        if armed == 0 {
            opentaskbar_core::log::warn(
                "Could not arm live dock-size settle timer; applying the final layout immediately",
            );
            self.settle_live_resize();
        }
    }

    pub(crate) fn cancel_size_settle(&mut self) {
        self.size_settle_pending = false;
        unsafe {
            let _ = KillTimer(self.hwnd as HWND, TIMER_SIZE_SETTLE);
        }
    }

    /// The size stopped changing: reserve the new work area and catch up.
    pub(crate) fn settle_live_resize(&mut self) {
        self.cancel_size_settle();
        self.sync_shell_reservation();
        self.request_missing_icons();
        self.evaluate_auto_hide();
        self.update_visuals();
        maybe_trim_working_set();
    }

    /// Retry a lost registration or position on the existing poll timer.
    pub(crate) fn recover_shell_reservation(&mut self) {
        const MAX_RECOVERY_ATTEMPTS: u8 = 8;
        if self.appbar_recovery_attempts >= MAX_RECOVERY_ATTEMPTS {
            return;
        }
        if !self.appbar_recovery_pending {
            if self.appbar_registered && self.last_monitor_appbar.is_none() {
                self.appbar_recovery_attempts += 1;
                self.sync_shell_reservation();
                if self.last_monitor_appbar.is_some() {
                    self.appbar_recovery_attempts = 0;
                }
            }
            return;
        }
        if self.settings.auto_hide != AutoHideMode::Disabled
            || (self.appbar_reason == STANDALONE_APPBAR_REASON
                && crate::taskbar_consent::replacement_enabled())
        {
            self.appbar_recovery_pending = false;
            return;
        }
        self.appbar_recovery_attempts += 1;
        if opentaskbar_shell::appbar::register(self.hwnd, 0, self.appbar_reason) == 0 {
            opentaskbar_core::log::warn("Could not restore the dock AppBar registration");
            return;
        }
        self.appbar_registered = true;
        self.appbar_recovery_pending = false;
        self.sync_shell_reservation();
        if self.last_monitor_appbar.is_some() {
            self.appbar_recovery_attempts = 0;
        }
    }

    /// Follows a native taskbar that appeared, left, moved or changed size.
    /// Called on work-area, display and shell-restart notices only. The dock's
    /// own reservation raises the first of these too; it does not change the
    /// measured bar, so that notice ends here.
    pub(crate) fn refresh_native_bar(&mut self) {
        let previous = self.effective.native_bar;
        let bar = measure_native_bar(self.monitor.handle, previous);
        let refresh = native_bar_refresh(
            self.is_secondary,
            crate::taskbar_consent::replacement_enabled(),
            self.appbar_registered || self.appbar_recovery_pending,
        );
        if refresh.reserve_strip {
            let strip_px = self.effective.reserved_strip_px(&self.settings, self.dpi);
            self.sync_standalone_appbar(strip_px);
        }
        if refresh.sync_controls {
            sync_keyboard_hook(keyboard_hook_required_for(&self.settings));
            crate::apply_native_flyout_reposition(&self.settings);
        }
        if bar == previous {
            return;
        }
        opentaskbar_core::log::info(format!(
            "Native taskbar changed from {previous:?} to {bar:?}; moving the dock."
        ));
        self.effective.native_bar = bar;
        // The size settle that follows also renews the reservation.
        self.apply_sizing_live(self.settings.clone());
    }

    pub(crate) fn shell_restarted(&mut self) {
        self.refresh_native_bar();
        self.appbar_recovery_attempts = 0;
        if self.appbar_registered {
            self.appbar_registered = false;
            self.last_monitor_appbar = None;
            self.appbar_recovery_pending = true;
            self.recover_shell_reservation();
        } else if self.appbar_recovery_pending {
            self.recover_shell_reservation();
        }
    }

    /// Matches the show-desktop corner and reserved work area to the dock.
    fn sync_shell_reservation(&mut self) {
        let corner_visible = self.desired_show_desktop_visible();
        if self.show_desktop_corner.is_none() {
            // No corner yet (deferred, disabled or failed): let the next
            // visibility sync try again with the current settings.
            self.startup_corner_attempted = false;
        }
        if let Some(ref corner) = self.show_desktop_corner {
            let corner_h = self.effective.corner_height_dips(&self.settings);
            if corner.update_for_edge(
                effective_edge(&self.settings),
                self.dock_area().into_owned(),
                corner_h,
                self.is_dark,
                corner_visible,
            ) {
                self.native_window.corner_visible = Some(corner_visible);
            }
        }
        let desired_total_px = self.effective.reserved_strip_px(&self.settings, self.dpi);
        self.sync_monitor_appbar(desired_total_px);
        let auto_hide = self.settings.auto_hide != AutoHideMode::Disabled;
        if !self.is_secondary {
            // With replacement off, Windows still owns the native taskbar, so the
            // dock has to reserve its own strip or maximized windows overlap it.
            self.sync_standalone_appbar(desired_total_px);
            opentaskbar_shell::taskbar::update_replacement_settings(
                self.hwnd,
                auto_hide,
                if self.monitor.is_primary {
                    desired_total_px
                } else {
                    0
                },
            );
        } else if self.appbar_registered && auto_hide {
            self.release_appbar();
        }
    }

    /// Gives this dock's own work-area reservation back.
    fn release_appbar(&mut self) {
        let removed = opentaskbar_shell::appbar::unregister(self.hwnd, self.appbar_reason) != 0;
        // An active replacement adopts a leftover registration of this window,
        // so a late second removal would take the replacement's strip away.
        let adopted = self.appbar_reason == STANDALONE_APPBAR_REASON
            && crate::taskbar_consent::replacement_enabled();
        // Any other removal that did not land stays registered, so the poll timer
        // (`recover_shell_reservation`) and the teardown both retry it.
        self.appbar_registered = !removed && !adopted;
        self.last_monitor_appbar = None;
        if removed {
            self.appbar_recovery_attempts = 0;
        }
    }

    /// Owns the work-area reservation of a main dock that runs alongside
    /// Explorer's native taskbar (taskbar replacement disabled). Registers the
    /// AppBar on first use, keeps its rectangle in sync with the dock edge and
    /// thickness, and releases it when auto-hide or replacement makes the
    /// reservation unnecessary.
    pub(crate) fn sync_standalone_appbar(&mut self, strip_px: i32) {
        if !self.monitor.is_primary {
            // A main dock placed on another display already reserves there
            // through the `main-target-display` AppBar.
            return;
        }
        let keep = !crate::taskbar_consent::replacement_enabled()
            && self.settings.auto_hide == AutoHideMode::Disabled;
        if !keep {
            if self.appbar_registered && self.appbar_reason == STANDALONE_APPBAR_REASON {
                self.release_appbar();
            }
            return;
        }
        if self.appbar_registered && self.appbar_reason != STANDALONE_APPBAR_REASON {
            // Another owner (mirror/target display) already reserved this edge.
            return;
        }
        if !self.appbar_registered {
            if opentaskbar_shell::appbar::register(self.hwnd, 0, STANDALONE_APPBAR_REASON) == 0 {
                self.appbar_reason = STANDALONE_APPBAR_REASON;
                self.appbar_recovery_pending = true;
                return;
            }
            self.appbar_registered = true;
            self.appbar_reason = STANDALONE_APPBAR_REASON;
        }
        let edge = effective_edge(&self.settings);
        let (_, _, width, _) = self.window_rect_for_layout();
        let requested = self
            .effective
            .appbar_rect(&self.settings, &self.monitor, width, strip_px);
        let edge = layout::appbar_position_flags(edge);
        if opentaskbar_shell::appbar::set_position_pinned(
            self.hwnd,
            edge,
            requested,
            self.appbar_reason,
        )
        .is_some()
        {
            self.last_monitor_appbar = Some((edge, requested));
        }
    }

    /// Capture physical geometry only when verbose logging is explicitly enabled.
    /// Called on shell transitions, never from the render or polling path.
    pub(crate) fn log_monitor_geometry(&self, phase: &str) {
        if !opentaskbar_core::log::debug_enabled() {
            return;
        }
        use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
        use windows_sys::Win32::Foundation::RECT;
        use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITORINFO};
        use windows_sys::Win32::UI::HiDpi::{
            GetAwarenessFromDpiAwarenessContext, GetDpiForWindow, GetThreadDpiAwarenessContext,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect;

        let rect = |r: RECT| (r.left, r.top, r.right, r.bottom);
        let mut monitor = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: the monitor and window handles are queried into local output buffers.
        let monitor_info = unsafe { GetMonitorInfoW(self.monitor.handle as _, &raw mut monitor) };
        let mut dock = RECT::default();
        let dock_rect =
            (unsafe { GetWindowRect(self.hwnd as _, &raw mut dock) } != 0).then_some(rect(dock));
        let maximized = maximized_monitor_frame(self.monitor.handle);
        if phase == "activation" && maximized.is_none() {
            return;
        }
        let dwm_bounds = |hwnd| {
            let mut bounds = RECT::default();
            // SAFETY: DWM writes a RECT into the correctly sized output buffer.
            let status = unsafe {
                DwmGetWindowAttribute(
                    windows::Win32::Foundation::HWND(hwnd as _),
                    DWMWA_EXTENDED_FRAME_BOUNDS,
                    (&raw mut bounds).cast(),
                    std::mem::size_of::<RECT>() as u32,
                )
            };
            status.is_ok().then_some(rect(bounds))
        };
        let dock_frame = dwm_bounds(self.hwnd as windows_sys::Win32::Foundation::HWND);
        let frame = maximized.map(|(_, bounds)| rect(bounds));
        let pill = self
            .visible_pill_screen_rect()
            .map(|r| (r.left, r.top, r.right, r.bottom));
        // SAFETY: the dock HWND is live and the DPI context query has no pointer outputs.
        let (window_dpi, awareness) = unsafe {
            (
                GetDpiForWindow(self.hwnd as _),
                GetAwarenessFromDpiAwarenessContext(GetThreadDpiAwarenessContext()),
            )
        };
        let visible_gap_px = frame.zip(pill).map(|(frame, pill)| pill.1 - frame.3);
        let work_gap_px = (monitor_info != 0)
            .then_some(monitor.rcWork.bottom)
            .zip(pill)
            .map(|(bottom, pill)| pill.1 - bottom);
        opentaskbar_core::log::debug(format!(
            "MonitorGeometry phase={phase} monitor={:#x} dock_scale={} window_dpi={window_dpi} thread_awareness={awareness} bounds={:?} work={:?} dock={dock_rect:?} dock_frame={dock_frame:?} pill={pill:?} maximized_hwnd={:?} maximized_frame={frame:?} visible_gap_px={visible_gap_px:?} work_gap_px={work_gap_px:?} height_dips={:?} top_gap_dips={:?} bottom_gap_dips={:?} appbar={}",
            self.monitor.handle,
            self.dpi,
            (
                self.monitor.left,
                self.monitor.top,
                self.monitor.right,
                self.monitor.bottom
            ),
            (monitor_info != 0).then_some(rect(monitor.rcWork)),
            maximized.map(|(hwnd, _)| hwnd),
            self.effective.height_dips,
            self.effective.top_gap_dips,
            self.effective.bottom_gap_dips,
            self.appbar_reason,
        ));
    }

    /// Resolve the light strip from the same physical geometry used for painting.
    pub(crate) fn light_strip_requested_rect(&self) -> Option<RECT> {
        let pill = self.visible_pill_screen_rect()?;
        Some(light_strip_appbar_rect(
            effective_edge(&self.settings),
            self.window_rect_for_layout(),
            &self.monitor,
            pill.top,
        ))
    }

    /// Resize each monitor's reservation when its dock geometry changes.
    pub(crate) fn sync_monitor_appbar(&mut self, strip_px: i32) {
        if !self.appbar_registered
            || !is_monitor_appbar_reason(self.appbar_reason)
            || self.settings.auto_hide != AutoHideMode::Disabled
        {
            return;
        }
        let edge_kind = effective_edge(&self.settings);
        let edge = layout::appbar_position_flags(edge_kind);
        let window = self.window_rect_for_layout();
        let requested = if self.appbar_reason == SECONDARY_LIGHT_STRIP_APPBAR {
            let Some(requested) = self.light_strip_requested_rect() else {
                return;
            };
            requested
        } else {
            self.effective
                .appbar_rect(&self.settings, &self.monitor, window.2, strip_px)
        };
        if !monitor_appbar_needs_update(self.last_monitor_appbar, edge, requested) {
            return;
        }
        let committed = match edge_kind {
            DockEdge::Bottom | DockEdge::Unknown => {
                opentaskbar_shell::appbar::set_position_bottom_exact(
                    self.hwnd,
                    requested,
                    self.appbar_reason,
                )
            }
            DockEdge::Left | DockEdge::Right => opentaskbar_shell::appbar::set_position_pinned(
                self.hwnd,
                edge,
                requested,
                self.appbar_reason,
            ),
        };
        if committed.is_some() {
            self.last_monitor_appbar = Some((edge, requested));
        }
        self.log_monitor_geometry("appbar-update");
    }
}

/// True when the per-monitor AppBar edge or requested work-area rectangle differs
/// from the last committed registration, preventing redundant synchronous
/// `SHAppBarMessage` (`ABM_QUERYPOS`/`ABM_SETPOS`) storms on unrelated reloads.
#[must_use]
pub(crate) fn monitor_appbar_needs_update(
    previous: Option<(u32, windows_sys::Win32::Foundation::RECT)>,
    edge: u32,
    requested: windows_sys::Win32::Foundation::RECT,
) -> bool {
    match previous {
        Some((prev_edge, prev_rc)) => {
            prev_edge != edge
                || prev_rc.left != requested.left
                || prev_rc.top != requested.top
                || prev_rc.right != requested.right
                || prev_rc.bottom != requested.bottom
        }
        None => true,
    }
}

#[cfg(test)]
mod monitor_appbar_tests {
    use super::*;

    #[test]
    fn existing_appbar_does_not_keep_replacement_shortcuts_or_flyouts() {
        let managed = native_bar_refresh(false, false, true);
        assert!(managed.sync_controls);
        assert!(!managed.reserve_strip);
        let standalone = native_bar_refresh(false, false, false);
        assert!(standalone.sync_controls);
        assert!(standalone.reserve_strip);

        for managed in [false, true] {
            for (secondary, replacing) in [(true, false), (true, true), (false, true)] {
                let refresh = native_bar_refresh(secondary, replacing, managed);
                assert!(!refresh.sync_controls);
                assert!(!refresh.reserve_strip);
            }
        }
    }

    #[test]
    fn monitor_appbar_skips_unchanged_edge_and_rect() {
        let rc = RECT {
            left: 1920,
            top: 1026,
            right: 3840,
            bottom: 1080,
        };
        let edge = layout::appbar_position_flags(DockEdge::Bottom);
        assert!(monitor_appbar_needs_update(None, edge, rc));
        assert!(!monitor_appbar_needs_update(Some((edge, rc)), edge, rc));
        assert!(monitor_appbar_needs_update(
            Some((edge, rc)),
            edge,
            RECT { top: 1020, ..rc }
        ));
        assert!(monitor_appbar_needs_update(
            Some((edge, rc)),
            layout::appbar_position_flags(DockEdge::Left),
            rc
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::settings_file_stamp;

    #[test]
    fn settings_file_stamp_tracks_file_changes() {
        let dir = std::env::temp_dir().join(format!(
            "otb-settings-stamp-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        std::fs::write(&path, b"{}").unwrap();
        let first = settings_file_stamp(&path).expect("stamp after write");
        assert_eq!(first.0, 2);
        // A different length is always detected.
        std::fs::write(&path, b"{\"a\":1}").unwrap();
        let changed = settings_file_stamp(&path).expect("stamp after change");
        assert_ne!(first.0, changed.0);
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(settings_file_stamp(&path).is_none());
    }
}
