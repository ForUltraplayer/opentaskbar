#![allow(clippy::ref_as_ptr)]
#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(clippy::single_match_else)]
use crate::dock::dcomp::{SystemCardState, recovery};
use crate::dock::dynamic_island::*;
use opentaskbar_core::settings::{
    ClockDateLayout, SurfaceBackground, WidgetDensityMode, resolve_widget_density,
    widget_density_for,
};

/// Destroys a partially constructed island window unless construction finished.
///
/// Declared before the composition engine so Rust's reverse drop order releases
/// the DirectComposition target before the HWND it is bound to.
struct IslandWindowCleanup(HWND);

impl IslandWindowCleanup {
    fn disarm(&mut self) {
        self.0 = std::ptr::null_mut();
    }
}

impl Drop for IslandWindowCleanup {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // Construction can panic after the window object was published and
            // then dropped; clearing GWLP_USERDATA first keeps WM_DESTROY from
            // dereferencing freed memory.
            // SAFETY: the guarded window was created on this thread.
            unsafe {
                set_window_long_ptr(self.0, GWLP_USERDATA, 0);
                DestroyWindow(self.0);
            }
        }
    }
}

/// Forced colours require an opaque system-colour capsule without a glass host.
pub(super) fn island_glass_config(
    settings: &DockSettings,
    is_dark: bool,
    top_flush: bool,
    attached_edge: Option<design::attached_island::AttachedEdge>,
    forced_colors: bool,
) -> design::spatial_glass::SpatialGlassConfig {
    if forced_colors {
        return design::spatial_glass::SpatialGlassConfig::disabled(is_dark);
    }
    let (tint, rim) = island_theme_tint(settings);
    let mut cfg = design::spatial_glass::SpatialGlassConfig::from_settings(
        settings,
        settings.dynamic_island_background,
        settings.dynamic_island_opacity,
        is_dark,
        top_flush,
    )
    .with_theme_tint(tint, rim);
    cfg.attached_edge = attached_edge;
    cfg
}

impl DynamicIslandWindow {
    #[allow(clippy::too_many_arguments)] // explicit construction inputs keep the Win32 setup readable
    pub(crate) fn create(
        monitor: MonitorInfo,
        widget_ids: Vec<String>,
        settings: &DockSettings,
        all_monitors: &[MonitorInfo],
        is_dark: bool,
        reload_msg: u32,
        mut runtime: SharedRuntime,
        position_key: &str,
    ) -> Option<Box<Self>> {
        let class_name = wide("OpenTaskBarDynamicIsland");
        let hinstance = unsafe { GetModuleHandleW(std::ptr::null()) };
        let ex_style =
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP;
        let init_w = (FIXED_WIDTH_DIPS * monitor.dpi_scale).ceil() as i32;
        let init_h = (COMPACT_HEIGHT_DIPS * monitor.dpi_scale).ceil() as i32;
        // Spawn already at the persisted spot so a restarted island never flashes
        // at the monitor top before the first `position_window()`.
        let (init_x, init_y) =
            island_settings_origin(&monitor, init_w, init_h, settings, position_key);

        let hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                class_name.as_ptr(),
                wide("Dynamic Island").as_ptr(),
                WS_POPUP,
                init_x,
                init_y,
                init_w,
                init_h,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                hinstance,
                std::ptr::null(),
            )
        };
        if hwnd.is_null() {
            return None;
        }
        let mut cleanup = IslandWindowCleanup(hwnd);
        let hwnd_val = hwnd as usize;
        win32::configure_native_dock_hwnd(hwnd_val);
        // Own touch input: WM_TOUCH replaces the OS touch->mouse emulation and
        // TWF_FINETOUCH enables multi-contact gestures. Failure is non-fatal.
        // SAFETY: hwnd belongs to this thread.
        unsafe {
            windows_sys::Win32::UI::Input::Touch::RegisterTouchWindow(
                hwnd,
                windows_sys::Win32::UI::Input::Touch::TWF_FINETOUCH,
            );
        }

        let preview_mode = runtime.get().is_preview();
        let dcomp = match DcompEngine::new(hwnd_val) {
            Ok(engine) => engine,
            Err(err) => {
                opentaskbar_core::log::error(format!(
                    "DynamicIsland DcompEngine init failed on {}: {err}",
                    monitor.device_name
                ));
                // `cleanup` owns the HWND and destroys it after this return.
                return None;
            }
        };

        let entrance_node = dcomp.create_node().ok()?;
        dcomp.add_child(&dcomp.root, &entrance_node);
        let wave_nodes = [
            dcomp.create_node().ok()?,
            dcomp.create_node().ok()?,
            dcomp.create_node().ok()?,
            dcomp.create_node().ok()?,
        ];
        let chrome_node = dcomp.create_node().ok()?;
        let viewport_node = dcomp.create_node().ok()?;
        let viewport_clip = dcomp.create_rect_clip().ok()?;
        unsafe {
            let _ = viewport_node.visual.SetClip(&viewport_clip);
        }
        entrance_node.add_child(&chrome_node);
        let media_ambient = crate::dock::state::MediaAmbientVisuals::new(&dcomp).map(Box::new);
        if let Some(ref ambient) = media_ambient {
            entrance_node.add_child(&ambient.clip_node);
        }
        let atmosphere_node = dcomp.create_node().ok()?;
        let atmosphere_clip = dcomp.create_rect_clip().ok()?;
        atmosphere_node.set_clip(&atmosphere_clip);
        atmosphere_node.hide();
        entrance_node.add_child(&atmosphere_node);
        let bar_clip = dcomp.create_rect_clip().ok()?;
        DcompEngine::update_clip_rect(&bar_clip, 0.0, 0.0, 8.0, 16.0);
        for node in &wave_nodes {
            node.set_clip(&bar_clip);
            chrome_node.add_child(node);
            node.hide();
        }
        entrance_node.add_child(&viewport_node);
        let details_node = dcomp.create_node().ok()?;
        details_node.hide();
        entrance_node.add_child(&details_node);

        let style = settings.dynamic_island_style();
        let top_flush = matches!(
            style,
            DynamicIslandStyle::Notch | DynamicIslandStyle::Attached
        );
        let attached_edge = (style == DynamicIslandStyle::Attached)
            .then_some(design::attached_island::AttachedEdge::Top);
        let system_colors = win32::forced_window_colors();
        let glass_cfg = island_glass_config(
            settings,
            is_dark,
            top_flush,
            attached_edge,
            system_colors.is_some(),
        );
        let spatial_glass = if glass_cfg.enabled
            && !recovery::plain_surface()
            && !design::spatial_glass::is_glass_disabled()
        {
            design::spatial_glass::SpatialGlassHost::attach(hwnd_val, false, glass_cfg)
        } else {
            None
        };
        let refresh_hz = win32::monitor_refresh_hz(&monitor.device_name);

        let mut boxed = Box::new(Self {
            hwnd: hwnd_val,
            monitor,
            all_monitors: all_monitors.to_vec(),
            settings: settings.clone(),
            settings_baseline: settings.clone(),
            is_dark,
            system_colors,
            reload_msg,
            runtime,
            dcomp,
            spatial_glass,
            entrance_node,
            entrance: None,
            entrance_center: 0.0,
            wave_nodes,
            wave_color: None,
            wave_rect: None,
            modal_paused: false,
            suspended: false,
            visibility_interval_ms: VISIBILITY_INTERVAL_MS,
            overlay_deadline: None,
            paused_overlay_ms: None,
            chrome_node,
            chrome_surface: None,
            media_ambient,
            atmosphere_node,
            atmosphere_clip,
            atmosphere: IslandAtmosphereState::default(),
            atmosphere_timer: false,
            viewport_node,
            viewport_clip,
            page_nodes: Vec::new(),
            page_ids: Vec::new(),
            chip_widths: Vec::new(),
            groups: Vec::new(),
            current_page: 0,
            focus_slot: 0,
            expanded_focus_id: None,
            detail_scroll_offset: 0.0,
            copied_clip: None,
            chip_tooltip: None,
            width_dips: FIXED_WIDTH_DIPS,
            slide_offset_px: 0.0,
            slide_anim: None,
            pointer_down: false,
            is_dragging: false,
            drag_start_x: 0.0,
            drag_start_page: 0,
            position_key: position_key.to_owned(),
            hovered_btn: None,
            hovered_media_bar: false,
            media_scrub_ratio: None,
            measured_card: None,
            system_card: None,
            slider_drag: None,
            pressed_quick: None,
            pressed_btn: None,
            hovered_chip: None,
            hovered_widget_sub: None,
            pressed_chip: None,
            hovered_action: None,
            maximize_keyboard_focus: false,
            pressed_action: None,
            clock_selected_day: None,
            clock_calendar: None,
            clock_hovered_day: None,
            clock_note_draft: String::new(),
            clock_note_input_focused: false,
            clock_note_ids: Vec::new(),
            clock_hovered_drawer_target: None,
            tracking_mouse: false,
            touch: crate::touch::TouchRecognizer::default(),
            is_visible: false,
            target_hidden: true,
            hide_progress: 1.0,
            hide_last_tick: None,
            island: IslandState::new(widget_ids.clone()),
            details_node,
            detail_surface: None,
            details_visible: false,
            detail_page_id: None,
            detail_spec: None,
            detail_layout: None,
            detail_pack7: None,
            wheel_dedup: WheelDedup::default(),
            last_wheel_page: None,
            refresh_hz,
            last_fullscreen_scan: None,
            fullscreen_cached: false,
            input_passthrough: false,
            page_keys: Vec::new(),
            page_surfaces: Vec::new(),
            page_pos: Vec::new(),
            page_base: Vec::new(),
            render_scratch: IslandRenderScratch::default(),
            window_bounds: None,
            chrome_key: String::new(),
            detail_key: String::new(),
            fast_tick: false,
            flyout_open: false,
            preview_mode,
            scale: settings.dynamic_island_scale(),
            idle_mode: settings.dynamic_island_idle_mode(),
            closed_display: settings.dynamic_island_closed_display(),
            services: None,
            overlay_node: None,
            active_overlay: None,
            overlay_queue: VecDeque::new(),
            overlay_layout: None,
            overlay_key: String::new(),
            hovered_overlay_btn: None,
            pressed_overlay_btn: None,
            presentation: Presentation::Full,
            revealed: settings.dynamic_island_pinned()
                && settings.dynamic_island_idle_mode() != DynamicIslandIdleMode::Full,
            pinned: settings.dynamic_island_pinned(),
            pointer_inside: false,
            privacy_dots: 0,
            waveform_bars: [0; 4],
            waveform_timer: false,
            minimal_text: None,
            minimal_is_lyric: false,
            morph_anim: None,
            maximized: false,
            maximize_motion: opentaskbar_ui::motion::MotionChannel::new(
                0.0,
                maximize_spring_params(),
            ),
            maximize_last_tick: None,
            detail_transition: None,
            accessible: AccessibleElements::default(),
        });

        let ptr = (&mut *boxed as *mut Self) as isize;
        unsafe {
            set_window_long_ptr(hwnd, GWLP_USERDATA, ptr);
            SetTimer(hwnd, TIMER_VISIBILITY, VISIBILITY_INTERVAL_MS, None);
        }
        // The island lives on the dock UI thread: let the dock's `WH_MOUSE_LL`
        // hook route wheel notches here as well.
        crate::dock::register_island_wheel_hwnd(hwnd_val);
        crate::dock::widget_transfer::register_surface(
            crate::dock::widget_transfer::WidgetTransferSurface::Island,
            hwnd_val,
            boxed.monitor.settings_id(),
        );
        crate::dock::widget_transfer::set_surface_bounds(
            hwnd_val,
            Some(boxed.resting_island_rect()),
        );

        boxed.apply_internal(widget_ids, settings, is_dark);
        cleanup.disarm();
        Some(boxed)
    }

    pub(crate) fn apply(
        &mut self,
        monitor: MonitorInfo,
        widget_ids: Vec<String>,
        settings: &DockSettings,
        all_monitors: &[MonitorInfo],
        is_dark: bool,
    ) {
        let display_key = monitor.settings_id().to_owned();
        self.monitor = monitor;
        self.all_monitors = all_monitors.to_vec();
        crate::dock::widget_transfer::register_surface(
            crate::dock::widget_transfer::WidgetTransferSurface::Island,
            self.hwnd,
            &display_key,
        );
        crate::dock::widget_transfer::set_surface_bounds(
            self.hwnd,
            Some(self.resting_island_rect()),
        );
        // Settings reloads and display changes are the only events that can change
        // the refresh rate; never query it per animation frame.
        self.refresh_hz = win32::monitor_refresh_hz(&self.monitor.device_name);
        self.apply_internal(widget_ids, settings, is_dark);
    }

    pub(crate) fn apply_internal(
        &mut self,
        widget_ids: Vec<String>,
        settings: &DockSettings,
        is_dark: bool,
    ) {
        self.settings = settings.clone();
        self.settings_baseline = settings.clone();
        self.is_dark = is_dark;
        self.scale = settings.dynamic_island_scale();
        self.idle_mode = settings.dynamic_island_idle_mode();
        self.closed_display = settings.dynamic_island_closed_display();
        self.pinned = settings.dynamic_island_pinned();
        if self.pinned && self.idle_mode != DynamicIslandIdleMode::Full {
            self.revealed = true;
        }
        if self.idle_mode != DynamicIslandIdleMode::Minimal {
            self.minimal_text = None;
            self.minimal_is_lyric = false;
        }
        // SAFETY: `self.hwnd` is this island's live window.
        unsafe {
            DragAcceptFiles(self.hwnd as HWND, 0);
            if !settings.dynamic_island_hover_expand() {
                KillTimer(self.hwnd as HWND, TIMER_HOVER_EXPAND);
            }
        }
        // Theme, font, colour or style may have changed: every cached surface is stale.
        self.invalidate_surfaces();
        // `ui_font_family` / `ui_font_size` resolve when a text format is created, and
        // the format cache is keyed by (size, weight, alignment) only. Drop the
        // engine's cached `IDWriteTextFormat`s so island text re-renders with the
        // new face instead of staying frozen at window creation.
        self.dcomp.clear_text_format_cache();

        let display_order = settings
            .dynamic_island_widget_orders
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(self.monitor.settings_id()))
            .map(|(_, v)| v.as_slice());
        // reference passes displayOrder, widgetOrder, defaultOrder and timedOrder. The
        // timed widgets are already part of DEFAULT_WIDGET_ORDER; adding the
        // persisted widget order restores user reordering in the island.
        let mut ordered = policy::order_widgets(
            &widget_ids,
            display_order,
            Some(&settings.widget_order),
            DEFAULT_WIDGET_ORDER,
        );
        widgets::island_productivity::split_worldclock_pages(&mut ordered, settings);
        let mut ordered = self.runtime.get().expand_email_pages(&ordered);

        let mut saw_stocks = false;
        ordered.retain(|id| {
            if matches!(registry::canonical_widget_id(id), "markets" | "stockmarket") {
                return !std::mem::replace(&mut saw_stocks, true);
            }
            true
        });
        let selected_id = self.current_widget_id().map(str::to_owned);
        if ordered != self.page_ids {
            let previous_ids = std::mem::replace(&mut self.page_ids, ordered);
            self.groups.clear();
            self.hovered_chip = None;
            self.pressed_chip = None;
            self.rebuild_page_nodes(&previous_ids);
            self.relayout();
            let selected = selected_id
                .and_then(|sel| {
                    // Split World Clock cities share a widget, so prefer the exact page.
                    self.page_ids.iter().position(|id| *id == sel).or_else(|| {
                        self.page_ids
                            .iter()
                            .position(|id| island_widget_matches(id, &sel))
                    })
                })
                .and_then(|idx| group_position(&self.groups, idx));
            let (page, slot) = selected.unwrap_or((0, 0));
            self.current_page = page;
            self.focus_slot = slot;
            self.slide_anim = None;
            if self.page_ids.is_empty() && (self.maximized || self.maximize_motion.active) {
                self.maximized = false;
                self.maximize_motion.jump(0.0);
                self.maximize_last_tick = None;
            }
        }
        // Keep the shared state machine's page view in sync without losing the
        // expanded flag: a settings reload must not silently collapse the island.
        self.island.page_ids = self.page_ids.clone();
        self.island.page_index = self.current_page;

        self.apply_glass_config();
        self.relayout();
        self.slide_offset_px = -(self.current_page as f32) * self.viewport_width_px();
        self.position_window();
        self.render_all();
        self.visibility_interval_ms = self.desired_visibility_interval_ms();
        if !self.suspended {
            unsafe {
                SetTimer(
                    self.hwnd as HWND,
                    TIMER_VISIBILITY,
                    self.visibility_interval_ms,
                    None,
                );
            }
        }
        self.refresh_visibility();
    }

    pub(crate) fn invalidate_surfaces(&mut self) {
        self.chrome_key.clear();
        self.detail_key.clear();
        for key in &mut self.page_keys {
            key.clear();
        }
    }

    /// Frees the pixel memory of every cached island surface once the window is
    /// fully hidden. `show_window()` re-renders from scratch on reveal, so a
    /// resting-hidden island (Closed idle mode, auto-hide, fullscreen or Focus
    /// Mode suppression) pins no DComp surfaces while nobody can see it.
    pub(crate) fn release_hidden_surfaces(&mut self) {
        if self.is_visible {
            return;
        }
        let mut dirty = false;
        for ((node, key), surface) in self
            .page_nodes
            .iter()
            .zip(self.page_keys.iter_mut())
            .zip(self.page_surfaces.iter_mut())
        {
            if !key.is_empty() && node.try_set_content(None).is_ok() {
                key.clear();
                *surface = None;
                dirty = true;
            }
        }
        if !self.chrome_key.is_empty() && self.chrome_node.try_set_content(None).is_ok() {
            self.chrome_key.clear();
            self.chrome_surface = None;
            dirty = true;
        }
        if !self.detail_key.is_empty() && self.details_node.try_set_content(None).is_ok() {
            self.detail_key.clear();
            self.detail_surface = None;
            dirty = true;
        }
        if let Some(ambient) = self.media_ambient.as_deref_mut()
            && ambient.bound_mode.is_active()
        {
            ambient.hide_and_pause();
            dirty = true;
        }
        if self.atmosphere_timer {
            unsafe {
                KillTimer(self.hwnd as HWND, TIMER_ATMOSPHERE);
            }
            self.atmosphere_timer = false;
            self.atmosphere.reset_clock();
        }
        if self.atmosphere_node.try_set_content(None).is_ok() {
            self.atmosphere_node.hide();
            self.atmosphere.release_surface();
            dirty = true;
        }
        if dirty {
            self.dcomp.commit_if_dirty();
        }
    }

    pub(crate) fn is_attached(&self) -> bool {
        self.settings.dynamic_island_style() == DynamicIslandStyle::Attached
    }

    pub(crate) fn top_flush(&self) -> bool {
        matches!(
            self.settings.dynamic_island_style(),
            DynamicIslandStyle::Notch | DynamicIslandStyle::Attached
        )
    }

    /// Computes the live concave-shoulder silhouette when `Attached` style is active.
    pub(crate) fn attached_shape(&self) -> Option<design::attached_island::AttachedIslandShape> {
        if !self.is_attached() {
            return None;
        }
        let body_h = self.height_dips();
        let expand_t = ((body_h - COMPACT_HEIGHT_DIPS)
            / (MEDIA_EXPANDED_HEIGHT_DIPS - COMPACT_HEIGHT_DIPS))
            .clamp(0.0, 1.0);
        Some(design::attached_island::AttachedIslandShape::interpolated(
            design::attached_island::AttachedEdge::Top,
            self.capsule_width(),
            body_h,
            expand_t,
        ))
    }

    pub(crate) fn attached_shoulder_dips(&self) -> f32 {
        self.attached_shape()
            .map_or(0.0, |shape| shape.shoulder_radius_dips)
    }

    pub(crate) fn glass_config(&self) -> design::spatial_glass::SpatialGlassConfig {
        let attached_edge = self
            .is_attached()
            .then_some(design::attached_island::AttachedEdge::Top);
        island_glass_config(
            &self.settings,
            self.is_dark,
            self.top_flush(),
            attached_edge,
            self.system_colors.is_some(),
        )
    }

    pub(crate) fn apply_glass_config(&mut self) {
        let cfg = self.glass_config();
        if cfg.enabled && !recovery::plain_surface() && !design::spatial_glass::is_glass_disabled()
        {
            if let Some(ref mut glass) = self.spatial_glass {
                glass.apply_config(cfg);
            } else {
                self.spatial_glass =
                    design::spatial_glass::SpatialGlassHost::attach(self.hwnd, false, cfg);
            }
        } else {
            self.spatial_glass = None;
        }
    }

    pub(crate) fn glass_host_active(&self) -> bool {
        self.spatial_glass
            .as_ref()
            .is_some_and(design::spatial_glass::SpatialGlassHost::is_enabled)
    }

    /// Capsule body origin inside the window (DIPs):
    /// - `Attached`: `(shoulder_radius, 0)` so concave ears flank the body flush at `y = 0`.
    /// - `Notch`: flush at `(0, 0)`.
    /// - `Floating`: `8 DIP` below the monitor top with a transparent shadow margin around it.
    pub(crate) fn origin_dips(&self) -> (f32, f32) {
        if self.is_attached() {
            (self.attached_shoulder_dips(), 0.0)
        } else if self.top_flush() {
            (0.0, 0.0)
        } else {
            (FLOATING_MARGIN_DIPS, FLOATING_GAP_DIPS)
        }
    }

    /// Effective DPI: monitor scale × `DynamicIslandScale` (pill, chips and fonts scale
    /// together; hit testing divides by the same factor).
    pub(crate) fn dpi(&self) -> f32 {
        (self.monitor.dpi_scale * self.scale).max(0.5)
    }

    pub(crate) fn current_presentation(&self) -> Presentation {
        if self.active_overlay.is_some() {
            Presentation::Overlay
        } else if self.idle_mode == DynamicIslandIdleMode::Minimal
            && !self.revealed
            && !self.pinned
            && !self.island.expanded
            && !self.flyout_open
        {
            Presentation::Minimal
        } else {
            Presentation::Full
        }
    }

    /// Side reserve of the Minimal capsule (privacy dots left, waveform right).
    pub(crate) fn minimal_side_reserve(&self) -> f32 {
        let dots: f32 = match self.privacy_dots & 0b11 {
            0 => 0.0,
            0b11 => 22.0,
            _ => 12.0,
        };
        let wave = if self.waveform_timer { 22.0 } else { 0.0 };
        dots.max(wave)
    }

    /// Visible capsule width for the current presentation.
    pub(crate) fn capsule_width(&self) -> f32 {
        match self.current_presentation() {
            Presentation::Full => self.width_dips,
            Presentation::Minimal => {
                minimal_width_for(self.minimal_text.as_deref(), self.minimal_side_reserve())
            }
            Presentation::Overlay => self
                .overlay_layout
                .as_ref()
                .map_or(self.width_dips, |layout| layout.width),
        }
    }

    pub(crate) fn height_dips(&self) -> f32 {
        match self.current_presentation() {
            Presentation::Full => {
                if self.island.expanded {
                    let base = if let Some((_, _, card)) = self.active_system_card() {
                        let available = self.monitor.height() as f32 / self.dpi();
                        card_kit::system_card_height(card, self.detail_bottom_inset())
                            .min(available.max(COMPACT_HEIGHT_DIPS))
                    } else if let Some(height) = self.measured_height() {
                        height
                    } else {
                        expanded_detail_height(
                            self.current_widget_id(),
                            self.width_dips,
                            self.detail_bottom_inset(),
                            self.clock_selected_day.is_some(),
                        )
                    };
                    if self.maximized || self.maximize_motion.active {
                        let target = maximized_height_dips(base, self.monitor.height(), self.dpi());
                        let t = self.maximize_motion.value.clamp(0.0, 1.05);
                        return (base + (target - base) * t).max(base);
                    }
                    base
                } else {
                    policy::island_height_dips(false)
                }
            }
            Presentation::Minimal => MINIMAL_HEIGHT_DIPS,
            Presentation::Overlay => self
                .overlay_layout
                .as_ref()
                .map_or(COMPACT_HEIGHT_DIPS, |layout| layout.height),
        }
    }

    pub(crate) fn corner_radius_dips(&self) -> f32 {
        if let Some(shape) = self.attached_shape() {
            return shape.outer_radius_dips;
        }
        match self.current_presentation() {
            Presentation::Full => {
                if self.top_flush() {
                    island_geo::BOTTOM_RADIUS_DIPS
                } else if self.island.expanded {
                    FLOATING_EXPANDED_RADIUS_DIPS
                } else {
                    COMPACT_HEIGHT_DIPS * 0.5
                }
            }
            Presentation::Minimal | Presentation::Overlay => {
                let h = self.height_dips();
                if self.top_flush() {
                    island_geo::BOTTOM_RADIUS_DIPS.min(h * 0.5)
                } else {
                    (h * 0.5).min(FLOATING_EXPANDED_RADIUS_DIPS)
                }
            }
        }
    }

    /// Pin toggle is drawn and clickable in expanded details only.
    pub(crate) fn pin_visible(&self) -> bool {
        self.island.expanded && self.controls_visible()
    }

    /// Page indicators are hidden at rest. Expanded and pinned islands keep
    /// page navigation reachable without hover.
    pub(crate) fn controls_visible(&self) -> bool {
        self.current_presentation() == Presentation::Full
            && (self.pointer_inside || self.island.expanded || self.pinned)
    }

    /// Reconciles the island page visuals with `self.page_ids`, reusing the
    /// nodes and painted surfaces of pages that stay so a reload under an open
    /// menu never blanks the remaining widgets.
    pub(crate) fn rebuild_page_nodes(&mut self, previous_ids: &[String]) {
        struct PageVisual {
            id: String,
            node: VisualNode,
            key: String,
            surface: Option<crate::dock::dcomp::OwnedSurface>,
            pos: (f32, f32),
            base: (f32, f32),
        }
        let mut previous = Vec::with_capacity(self.page_nodes.len());
        let old_nodes = std::mem::take(&mut self.page_nodes);
        let old_keys = std::mem::take(&mut self.page_keys);
        let old_surfaces = std::mem::take(&mut self.page_surfaces);
        let old_pos = std::mem::take(&mut self.page_pos);
        let old_base = std::mem::take(&mut self.page_base);
        for ((((node, key), surface), pos), base) in old_nodes
            .into_iter()
            .zip(old_keys)
            .zip(old_surfaces)
            .zip(old_pos)
            .zip(old_base)
        {
            let Some(id) = previous_ids.get(previous.len()) else {
                break;
            };
            previous.push(PageVisual {
                id: id.clone(),
                node,
                key,
                surface,
                pos,
                base,
            });
        }
        let ids: Vec<&str> = self.page_ids.iter().map(String::as_str).collect();
        let kept = crate::dock::visual::reuse_by_id(previous, &ids, |visual| visual.id.as_str());
        self.dcomp.remove_all_children(&self.viewport_node.visual);
        for entry in kept {
            if let Some(visual) = entry {
                self.dcomp
                    .add_child(&self.viewport_node.visual, &visual.node);
                self.page_nodes.push(visual.node);
                self.page_keys.push(visual.key);
                self.page_surfaces.push(visual.surface);
                self.page_pos.push(visual.pos);
                self.page_base.push(visual.base);
            } else {
                match self.dcomp.create_node() {
                    Ok(node) => {
                        self.dcomp.add_child(&self.viewport_node.visual, &node);
                        self.page_nodes.push(node);
                        self.page_keys.push(String::new());
                        self.page_surfaces.push(None);
                        self.page_pos.push((f32::NAN, f32::NAN));
                        self.page_base.push((0.0, 0.0));
                    }
                    Err(error) => {
                        crate::dock::dcomp::log_graphics_error(
                            "DynamicIsland page node creation failed",
                            &error,
                        );
                    }
                }
            }
        }
    }

    fn compact_widget(&self, id: &str) -> bool {
        resolve_widget_density(&self.settings, id) == WidgetDensityMode::Compact
    }

    fn compact_layout(&self) -> bool {
        self.page_ids.iter().any(|id| self.compact_widget(id))
    }

    fn strip_gap_dips(&self) -> f32 {
        if self.compact_layout() {
            10.0
        } else {
            STRIP_GAP_DIPS
        }
    }

    fn measure_widget_widths(&self) -> Vec<f32> {
        let mut runtime = self.runtime;
        let rt = runtime.get();
        self.page_ids
            .iter()
            .map(|id| measured_page_width(&self.dcomp, rt, id, &self.settings, self.is_dark))
            .collect()
    }

    pub(crate) fn monitor_width_dips(&self) -> f32 {
        self.monitor.width() as f32 / self.dpi()
    }

    pub(crate) fn layout_mode(&self) -> DynamicIslandLayout {
        self.settings.dynamic_island_layout()
    }

    /// Widget index (into `page_ids`) the detail card / wheel / context menu target.
    pub(crate) fn current_widget_index(&self) -> Option<usize> {
        let group = self.groups.get(self.current_page)?;
        if let Some(hovered) = self.hovered_chip.filter(|idx| group.contains(idx))
            && !self.island.expanded
        {
            return Some(hovered);
        }
        group
            .get(self.focus_slot.min(group.len().saturating_sub(1)))
            .copied()
    }

    pub(crate) fn current_widget_id(&self) -> Option<&str> {
        self.current_widget_index()
            .and_then(|idx| self.page_ids.get(idx))
            .map(String::as_str)
    }

    /// Re-packs pages (Strip widths can change at runtime) and resizes the window
    /// when the island width changed. Returns `true` when the geometry changed.
    pub(crate) fn relayout(&mut self) -> bool {
        let widths = self.measure_widget_widths();
        let groups = match self.layout_mode() {
            DynamicIslandLayout::Paged => paged_groups(widths.len()),
            DynamicIslandLayout::Strip => {
                // Keep the same pages when expanded detail controls take up header space.
                let overhead = island_width_for_content(0.0, true, true) - sanitize_width(0.0);
                let budget = (self.fixed_width_dips() - overhead).max(80.0);
                pack_strip_pages(&widths, budget, self.strip_gap_dips())
            }
        };
        let mut changed = self.chip_widths != widths;
        if groups != self.groups {
            let selected = self.current_widget_index();
            self.groups = groups;
            let (page, slot) = selected
                .and_then(|idx| group_position(&self.groups, idx))
                .unwrap_or((
                    self.current_page.min(self.groups.len().saturating_sub(1)),
                    0,
                ));
            self.current_page = page;
            self.focus_slot = slot;
            self.island.page_index = page;
            self.hovered_chip = None;
            self.hovered_widget_sub = None;
            self.slide_anim = None;
            changed = true;
        }
        let width = self.width_for_current_page(&widths);
        self.chip_widths = widths;
        if (width - self.width_dips).abs() > 0.5 {
            self.width_dips = width;
            changed = true;
        }
        if changed {
            self.chrome_key.clear();
            self.detail_key.clear();
            if self.slide_anim.is_none() && !self.is_dragging {
                self.slide_offset_px = -(self.current_page as f32) * self.viewport_width_px();
            }
        }
        changed
    }

    /// Width limit for the compact header and the full-size expanded details.
    pub(crate) fn fixed_width_dips(&self) -> f32 {
        let monitor_dips = self.monitor_width_dips();
        let effective_inset = island_geo::EDGE_INSET_DIPS.max(self.origin_dips().0);
        policy::clamp_window_width(
            FIXED_WIDTH_DIPS,
            monitor_dips,
            MIN_COMPACT_WIDTH_DIPS,
            FIXED_WIDTH_DIPS,
            effective_inset,
        )
    }

    fn expanded_empty_card_width(&self) -> Option<f32> {
        let id = self.current_widget_id()?;
        if !card_kit::may_be_measured(id) {
            return None;
        }
        let mut runtime = self.runtime;
        let rt = runtime.get();
        rt.ensure_local_store_for(registry::canonical_widget_id(id));
        let spec = rt.island_detail_spec(id, &self.settings);
        let empty = spec.empty.as_ref()?;
        let open_full = spec.has_full_flyout
            && has_real_widget_flyout(id)
            && !spec.actions.iter().any(|a| a.id == "open_flyout");
        let open_full_label = open_full
            .then(|| opentaskbar_core::i18n::t(opentaskbar_core::i18n::Key::WidgetOpenDetails));
        let labels: Vec<&str> = spec
            .actions
            .iter()
            .map(|a| a.label.as_ref())
            .chain(open_full_label)
            .collect();
        Some(card_kit::empty_card_width(&spec.title, empty, &labels))
    }

    pub(crate) fn width_for_current_page(&self, widths: &[f32]) -> f32 {
        let limit = self.fixed_width_dips();
        if self.island.expanded {
            if let Some(width) = self.expanded_empty_card_width() {
                return width.min(limit);
            }
            return limit;
        }
        if !self.compact_layout() {
            return limit;
        }
        compact_capsule_width(widths, &self.groups, self.strip_gap_dips(), limit)
    }

    pub(crate) fn header_layout(&self) -> IslandHeaderLayout {
        let header_h = if self.notch_stats_expanded() {
            NOTCH_STATS_HEADER_DIPS
        } else if self.unified_detail_expanded() {
            MEDIA_EXPANDED_HEADER_DIPS
        } else {
            COMPACT_HEIGHT_DIPS
        };
        let mut header = island_header_layout_for_height(
            self.width_dips,
            header_h,
            self.height_dips(),
            self.groups.len(),
            self.current_page,
            self.island.expanded
                && has_expandable_content(self.page_ids.first().map(String::as_str)),
            self.controls_visible(),
        );
        if self.waveform_timer
            && self.waveform_slot_visible()
            && self.current_presentation() == Presentation::Full
        {
            header.content_left = (header.content_left + 24.0).min(header.content_right - 1.0);
        }
        header
    }

    /// Live System & Controls card of the expanded current widget.
    pub(crate) fn active_system_card(
        &self,
    ) -> Option<&(
        String,
        widgets::IslandDetailSpec,
        widgets::island_system::SystemCard,
    )> {
        let id = self.current_widget_id()?;
        self.system_card
            .as_ref()
            .filter(|(card_id, _, _)| self.island.expanded && card_id == id)
    }

    pub(crate) fn notch_stats_expanded(&self) -> bool {
        self.top_flush()
            && self.island.expanded
            && self
                .current_widget_id()
                .is_some_and(|id| registry::canonical_widget_id(id) == "stats")
    }

    pub(crate) fn header_height_dips(&self) -> f32 {
        if self.notch_stats_expanded() {
            NOTCH_STATS_HEADER_DIPS
        } else if self.unified_detail_expanded() {
            MEDIA_EXPANDED_HEADER_DIPS
        } else {
            COMPACT_HEIGHT_DIPS
        }
    }

    pub(crate) fn viewport_width_dips(&self) -> f32 {
        self.header_layout().content_width()
    }

    pub(crate) fn viewport_width_px(&self) -> f32 {
        self.viewport_width_dips() * self.dpi()
    }

    /// Window size in physical pixels: the capsule plus any Floating margin or Attached ears.
    pub(crate) fn window_size_px(&self) -> (i32, i32) {
        let dpi = self.dpi();
        if let Some(shape) = self.attached_shape() {
            let (tw, th) = shape.total_size();
            return (
                crate::dock::dcomp::surface_px(tw, dpi) as i32,
                crate::dock::dcomp::surface_px(th, dpi) as i32,
            );
        }
        let (ox, oy) = self.origin_dips();
        let w = crate::dock::dcomp::surface_px(self.capsule_width() + ox * 2.0, dpi) as i32;
        let h = crate::dock::dcomp::surface_px(self.height_dips() + oy + ox, dpi) as i32;
        (w, h)
    }

    pub(crate) fn hide_slide_px(&self) -> f32 {
        let (_, oy) = self.origin_dips();
        (self.height_dips() + oy + 6.0) * self.dpi()
    }

    pub(crate) fn position_window(&mut self) {
        let (win_w, win_h) = self.window_size_px();
        // One source of truth for placement: default top-center, or the saved
        // drag offset clamped inside the (possibly negative-origin) monitor.
        let (x, y) = island_settings_origin(
            &self.monitor,
            win_w,
            win_h,
            &self.settings,
            &self.position_key,
        );
        let bounds = (x, y, win_w, win_h);
        if self.window_bounds != Some(bounds)
            && unsafe {
                SetWindowPos(
                    self.hwnd as HWND,
                    HWND_TOPMOST,
                    x,
                    y,
                    win_w,
                    win_h,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                )
            } != 0
        {
            self.window_bounds = Some(bounds);
        }
        let header = self.header_layout();
        self.update_viewport_clip(&header);
        if self.slide_anim.is_none() && !self.is_dragging {
            self.slide_offset_px = -(self.current_page as f32) * self.viewport_width_px();
        }
        self.sync_glass_rect();
        self.apply_hide_offset();
    }

    /// Flat page viewport clip: sliding chips are never diagonally cut by the
    /// capsule's rounded corners. Recomputed whenever control visibility changes
    /// so the clip always matches the layout used by the renderer and hit tester.
    pub(crate) fn update_viewport_clip(&self, header: &IslandHeaderLayout) {
        let dpi = self.dpi();
        DcompEngine::update_rounded_clip_rect(
            &self.viewport_clip,
            header.content_left * dpi,
            0.0,
            header.content_right * dpi,
            self.header_height_dips() * dpi,
            0.0,
            0.0,
        );
    }

    pub(crate) fn sync_glass_rect(&mut self) {
        let dpi = self.dpi();
        let offset_y = -(self.hide_progress * self.hide_slide_px()).round();
        let (morph_sx, morph_sy, morph_alpha) =
            super::morph_pose_peek(self.morph_anim, Instant::now());
        if let Some(shape) = self.attached_shape() {
            let (tw, th) = shape.total_size();
            let w_px = crate::dock::dcomp::surface_px(tw, dpi) as f32;
            let h_px = crate::dock::dcomp::surface_px(th, dpi) as f32;
            let radius_px = shape.outer_radius_dips * dpi;
            let sr_px = shape.shoulder_radius_dips * dpi;
            if let Some(ref mut glass) = self.spatial_glass {
                glass.set_attached_shoulder_px(sr_px);
                glass.sync_rect(0.0, 0.0, w_px, h_px, radius_px, dpi, 0.0, offset_y);
            }
            self.sync_glass_morph(morph_sx, morph_sy, morph_alpha);
            return;
        }
        let (ox, oy) = self.origin_dips();
        let w_px = crate::dock::dcomp::surface_px(self.capsule_width(), dpi) as f32;
        let h_px = crate::dock::dcomp::surface_px(self.height_dips(), dpi) as f32;
        let radius_px = self.corner_radius_dips() * dpi;
        if let Some(ref mut glass) = self.spatial_glass {
            glass.set_attached_shoulder_px(0.0);
            glass.sync_rect(
                (ox * dpi).round(),
                (oy * dpi).round(),
                w_px,
                h_px,
                radius_px,
                dpi,
                0.0,
                offset_y,
            );
        }
        self.sync_glass_morph(morph_sx, morph_sy, morph_alpha);
    }

    /// True while the active page is the Media widget in Full presentation
    /// (both compact/minimized and expanded states).
    pub(crate) fn is_media_page_active(&self) -> bool {
        self.current_presentation() == Presentation::Full
            && self
                .current_widget_id()
                .is_some_and(|id| registry::canonical_widget_id(id) == "media")
    }

    /// True while the active page is the Clock widget in Full presentation.
    pub(crate) fn is_clock_page_active(&self) -> bool {
        self.current_presentation() == Presentation::Full
            && self
                .current_widget_id()
                .is_some_and(|id| registry::canonical_widget_id(id) == "clock")
    }

    /// True while the active page is the Weather widget in Full presentation.
    pub(crate) fn is_weather_page_active(&self) -> bool {
        self.current_presentation() == Presentation::Full
            && self
                .current_widget_id()
                .is_some_and(|id| registry::canonical_widget_id(id) == "weather")
    }

    /// True while the active page is the Prayer widget in Full presentation.
    pub(crate) fn is_prayer_page_active(&self) -> bool {
        self.current_presentation() == Presentation::Full
            && self
                .current_widget_id()
                .is_some_and(|id| registry::canonical_widget_id(id) == "prayer")
    }

    /// True while the expanded detail card is showing the dedicated Media layout,
    /// which already includes artwork, controls, and timeline so the header chip
    /// would only duplicate it.
    pub(crate) fn media_detail_expanded(&self) -> bool {
        self.island.expanded && self.is_media_page_active()
    }

    pub(crate) fn is_dev_page_active(&self) -> bool {
        self.current_widget_id()
            .is_some_and(is_dev_analytics_widget)
    }

    /// Measured height of the current page's card, when its content sizes it.
    pub(crate) fn measured_height(&self) -> Option<f32> {
        let (id, height) = self.measured_card.as_ref()?;
        (self.current_widget_id() == Some(id.as_str())).then_some(*height)
    }

    /// True while an expanded detail card (Media, Clock, Weather, Prayer, or Dev/Analytics)
    /// owns its own full header content and hides the compact header chip to avoid duplication.
    pub(crate) fn unified_detail_expanded(&self) -> bool {
        self.island.expanded
            && (self.is_media_page_active()
                || self.measured_height().is_some()
                || self.is_clock_page_active()
                || self.is_weather_page_active()
                || self.is_prayer_page_active()
                || self
                    .current_widget_id()
                    .is_some_and(widgets::island_quotes::is_quote_page)
                || self.is_live_page_active()
                || self.is_productivity_page_active()
                || self.is_dev_page_active()
                || self.current_widget_id().is_some_and(|id| {
                    widgets::island_system::is_system_widget(registry::canonical_widget_id(id))
                }))
    }

    /// True while the active page is a Twitch, Kick or YouTube live card in Full presentation.
    pub(crate) fn is_live_page_active(&self) -> bool {
        self.current_presentation() == Presentation::Full
            && self
                .current_widget_id()
                .and_then(widgets::LivePlatform::from_widget_id)
                .is_some()
    }

    /// Bottom inset of the expanded detail card: room for page dots with several pages.
    pub(crate) fn detail_bottom_inset(&self) -> f32 {
        if self.groups.len() > 1 {
            DETAILS_BOTTOM_WITH_DOTS_DIPS
        } else {
            island_geo::DETAILS_PADDING_BOTTOM_DIPS
        }
    }

    /// True while the active page is a productivity widget with its own island card.
    pub(crate) fn is_productivity_page_active(&self) -> bool {
        self.current_presentation() == Presentation::Full
            && self
                .current_widget_id()
                .is_some_and(widgets::island_productivity::is_productivity_page)
    }

    /// Compact capsule content of an island page.
    pub(crate) fn island_chip_spec(&self, id: &str) -> WidgetChipSpec {
        let mut runtime = self.runtime;
        runtime
            .get()
            .island_chip_spec(id, &self.settings, self.is_dark)
    }

    /// Snapshot of island chip `index` for the cross-surface drag ghost. The
    /// chip keeps the exact rect the strip laid out and the island's bare chrome.
    pub(crate) fn widget_ghost_frame(
        &self,
        index: usize,
    ) -> Option<crate::dock::widget_drag_ghost::WidgetGhostFrame> {
        use crate::dock::widget_drag_ghost::{WidgetGhostContent, WidgetGhostFrame};

        let id = self.page_ids.get(index)?;
        let header = self.header_layout();
        let mut runtime = self.runtime;
        let pill = runtime.get().island_system_pill(id, &self.settings);
        let content = match pill {
            Some(pill) => WidgetGhostContent::SystemPill(pill),
            None => WidgetGhostContent::Chip {
                spec: self.island_chip_spec(id),
                vertical: false,
            },
        };
        // The page node is stretched to this rect (single Media/Weather pages
        // fill the capsule), so the snapshot must use the rendered box.
        let size_dips = self
            .group_chip_rects(self.current_page, &header)
            .into_iter()
            .find(|(chip, _)| *chip == index)
            .map_or_else(
                || {
                    (
                        self.chip_widths
                            .get(index)
                            .copied()
                            .unwrap_or(216.0)
                            .max(1.0),
                        header.chip_h.max(1.0),
                    )
                },
                |(_, (left, top, right, bottom))| {
                    ((right - left).max(1.0), (bottom - top).max(1.0))
                },
            );
        Some(WidgetGhostFrame {
            grab_offset_dips: (0.0, 0.0),
            widget_id: crate::widgets::registry::canonical_widget_id(id).to_owned(),
            content,
            size_dips,
            dpi: self.dpi(),
            // `monitor.dpi_scale` is the raw scale here; `dpi()` already folds in
            // the Island scale, so the ratio stays exactly that scale.
            raw_dpi: self.monitor.dpi_scale.max(0.1),
            fit: 1.0,
            is_dark: self.is_dark,
            skin: ChipChrome::Bare.into(),
            border_rgb: self
                .settings
                .widget_border_color
                .as_deref()
                .and_then(design::parse_hex_rgb),
            border_width_dips: self.settings.widget_border_thickness.clamp(0.0, 8.0) as f32,
            settings: self.settings.clone(),
        })
    }

    /// Rebuilds the expanded System & Controls card; resizes the window when its
    /// content height changed.
    pub(crate) fn refresh_system_card(&mut self) {
        let before = self.island.expanded.then(|| self.height_dips());
        let id = self
            .current_widget_id()
            .filter(|_| self.island.expanded)
            .map(str::to_owned);
        self.measured_card = id
            .clone()
            .filter(|id| card_kit::may_be_measured(id))
            .and_then(|id| {
                let mut runtime = self.runtime;
                let inputs = self.detail_inputs(0.0);
                let height = build_detail_model(runtime.get(), &id, &inputs).measured_height?;
                Some((id, height))
            });
        self.system_card = id.and_then(|id| {
            let (spec, card) = self
                .runtime
                .get()
                .island_system_detail(&id, &self.settings)?;
            Some((id, spec, card))
        });
        if let Some(before) = before
            && (self.height_dips() - before).abs() > 0.5
        {
            self.chrome_key.clear();
            self.detail_key.clear();
            self.position_window();
        }
    }

    fn current_atmosphere_scene(&mut self) -> Option<AtmosphereScene> {
        // Atmosphere backdrops are kept only for Media, Twitch, and Kick via
        // `sync_media_ambient`; all other Dynamic Island pages stay neutral.
        None
    }

    /// Synchronizes the GPU-driven organic ambient mesh gradient behind Media
    /// (cover art), live pages (artwork or brand), Weather and Clock,
    /// plus the atmospheric particle/celestial Direct2D layer for Weather & Clock.
    pub(crate) fn sync_media_ambient(&mut self) {
        use crate::widgets::media_ambient::{
            AmbientModeInput, AmbientRenderMode, resolve_ambient_mode,
        };

        // Artwork and atmospheric colours must not cover the system palette.
        if self.system_colors.is_some() {
            if let Some(ambient) = self.media_ambient.as_deref_mut() {
                ambient.hide_and_pause();
            }
            self.stop_atmosphere();
            return;
        }
        let scene = self.current_atmosphere_scene();
        let is_media = self.is_visible && self.is_media_page_active();
        let live = self
            .current_widget_id()
            .filter(|id| {
                self.is_visible
                    && self.current_presentation() != Presentation::Overlay
                    && widgets::LivePlatform::from_widget_id(id).is_some()
            })
            .and_then(|id| self.island_chip_spec(id).live_ambient());
        if !is_media && scene.is_none() && live.is_none() {
            if let Some(ambient) = self.media_ambient.as_deref_mut() {
                ambient.hide_and_pause();
            }
            self.stop_atmosphere();
            return;
        }

        let (palette, animate_mesh) = if let Some(source) = live {
            (Some(source.palette), source.playing)
        } else if is_media {
            let pal = self.runtime.get().media_ambient_palette();
            let playing = self.runtime.get().is_media_playing();
            (pal, playing)
        } else if let Some(AtmosphereScene::Weather {
            kind,
            minutes_of_day,
        }) = scene
        {
            (Some(weather_ambient_palette(kind, minutes_of_day)), true)
        } else if let Some(AtmosphereScene::Clock { minutes_of_day }) = scene {
            (Some(clock_sky_palette(minutes_of_day)), true)
        } else if let Some(AtmosphereScene::Prayer { period }) = scene {
            // The prayer sky uses the dark family whenever the island paints on a
            // dark family surface (Dark, or True Black even under a light theme).
            let dark_family = self.is_dark
                || self.settings.dynamic_island_background == SurfaceBackground::TrueBlack;
            (
                Some(crate::dock::dynamic_island::prayer_ambient_palette(
                    period,
                    dark_family,
                )),
                false,
            )
        } else if let Some(AtmosphereScene::Caffeine { mood }) = scene {
            let dark_family = self.is_dark
                || self.settings.dynamic_island_background == SurfaceBackground::TrueBlack;
            (
                Some(crate::dock::dynamic_island::caffeine_ambient_palette(
                    mood,
                    dark_family,
                )),
                false,
            )
        } else {
            (None, false)
        };

        let os_animations = crate::platform::win32::client_area_animations_enabled();
        let base_mode = if live.is_some() {
            live_ambient_mode(live, &self.settings, true, os_animations)
        } else if is_media {
            resolve_ambient_mode(
                &self.settings,
                AmbientModeInput {
                    has_palette: palette.is_some(),
                    playing: animate_mesh,
                    os_animations,
                    visible: true,
                },
            )
        } else if palette.is_some() {
            let anim_on = os_animations
                && animate_mesh
                && effective_animations_enabled(
                    self.settings.animations_enabled,
                    self.settings.focus_mode,
                );
            if anim_on {
                AmbientRenderMode::Animated {
                    opacity: 0.92,
                    cycle_secs: 20.0,
                }
            } else {
                AmbientRenderMode::Static { opacity: 0.85 }
            }
        } else {
            AmbientRenderMode::Disabled
        };

        let surface_scale = match self.settings.dynamic_island_background {
            SurfaceBackground::Glass | SurfaceBackground::Unknown => {
                if self.is_dark {
                    0.56
                } else {
                    0.38
                }
            }
            SurfaceBackground::Solid => {
                if self.is_dark {
                    0.62
                } else {
                    0.40
                }
            }
            SurfaceBackground::TrueBlack => 0.48,
            SurfaceBackground::None => 0.45,
        };
        // Live foregrounds already apply a contrast veil on both the pill and card.
        let mode = if live.is_some() {
            base_mode
        } else {
            match base_mode {
                AmbientRenderMode::Animated {
                    opacity,
                    cycle_secs,
                } => AmbientRenderMode::Animated {
                    opacity: (opacity * surface_scale).clamp(0.14, 0.64),
                    cycle_secs,
                },
                AmbientRenderMode::Static { opacity } => AmbientRenderMode::Static {
                    opacity: (opacity * surface_scale).clamp(0.14, 0.64),
                },
                AmbientRenderMode::Disabled => AmbientRenderMode::Disabled,
            }
        };
        let dpi = self.dpi();
        let w_px = crate::dock::dcomp::surface_px(self.capsule_width(), dpi) as f32;
        let h_px = crate::dock::dcomp::surface_px(self.height_dips(), dpi) as f32;
        let [left, top, right, bottom, top_radius_px, radius_px] = self.backdrop_clip(w_px, h_px);
        if let Some(ambient) = self.media_ambient.as_deref_mut() {
            ambient.sync_and_position_with_radii(
                &self.dcomp,
                palette,
                mode,
                left,
                top,
                right - left,
                bottom - top,
                top_radius_px,
                radius_px,
            );
        }

        if let Some(sc) = scene {
            // Render once per frame for animated scenes; the static Prayer sky is
            // drawn on a cache miss only (never arms the timer, zero idle redraws).
            self.render_atmosphere_frame(sc);
            self.update_atmosphere_timer(sc.is_animated());
        } else {
            self.stop_atmosphere();
        }
    }

    /// `[left, top, right, bottom, top radius, bottom radius]` in pixels of the sky and
    /// ambient clips: inside the capsule border, flush where a notch has none.
    fn backdrop_clip(&self, w_px: f32, h_px: f32) -> [f32; 6] {
        let dpi = self.dpi();
        let inset = capsule_clip_inset_px(
            self.settings.widget_border_thickness as f32,
            dpi,
            self.settings.dynamic_island_background,
            self.glass_host_active(),
        );
        let radius = (self.corner_radius_dips() * dpi - inset).max(0.0);
        let (top, top_radius) = if self.top_flush() {
            (0.0, 0.0)
        } else {
            (inset, radius)
        };
        [inset, top, w_px - inset, h_px - inset, top_radius, radius]
    }

    pub(crate) fn stop_atmosphere(&mut self) {
        if self.atmosphere_timer {
            unsafe {
                KillTimer(self.hwnd as HWND, TIMER_ATMOSPHERE);
            }
            self.atmosphere_timer = false;
            self.atmosphere.reset_clock();
        }
        self.atmosphere_node.hide();
        let _ = self.atmosphere_node.try_set_content(None);
        self.atmosphere.release_surface();
    }

    pub(crate) fn update_atmosphere_timer(&mut self, active_scene: bool) {
        let wanted = active_scene
            && self.is_visible
            && !self.suspended
            && !self.flyout_open
            && !is_modal_flyout_active()
            && effective_animations_enabled(
                self.settings.animations_enabled,
                self.settings.focus_mode,
            );
        if wanted == self.atmosphere_timer {
            return;
        }
        self.atmosphere_timer = wanted;
        // SAFETY: `self.hwnd` is this island's live window on the owning UI thread.
        unsafe {
            if wanted {
                self.atmosphere.reset_clock();
                SetTimer(
                    self.hwnd as HWND,
                    TIMER_ATMOSPHERE,
                    ATMOSPHERE_INTERVAL_MS,
                    None,
                );
            } else {
                KillTimer(self.hwnd as HWND, TIMER_ATMOSPHERE);
                self.atmosphere.reset_clock();
            }
        }
    }

    fn render_atmosphere_frame(&mut self, scene: AtmosphereScene) {
        let dpi = self.dpi();
        let w = self.capsule_width();
        let h = self.height_dips();
        let w_px = crate::dock::dcomp::surface_px(w, dpi) as f32;
        let h_px = crate::dock::dcomp::surface_px(h, dpi) as f32;
        let [left, top, right, bottom, top_radius_px, radius_px] = self.backdrop_clip(w_px, h_px);
        DcompEngine::update_rounded_clip_rect(
            &self.atmosphere_clip,
            left,
            top,
            right,
            bottom,
            top_radius_px,
            radius_px,
        );
        let dark_family =
            self.is_dark || self.settings.dynamic_island_background == SurfaceBackground::TrueBlack;
        if let Ok(surf) = self
            .atmosphere
            .render_surface(&self.dcomp, scene, w, h, dpi, dark_family)
            && self.atmosphere_node.try_set_content(Some(&surf)).is_ok()
        {
            self.atmosphere_node.set_opacity(1.0);
            self.atmosphere_node.set_transform(1.0, 1.0, 0.0, 0.0);
        }
    }

    pub(crate) fn step_atmosphere(&mut self) {
        if !self.atmosphere_timer || !self.is_visible || is_modal_flyout_active() {
            return;
        }
        let Some(scene) = self.current_atmosphere_scene() else {
            self.stop_atmosphere();
            self.dcomp.commit_if_dirty();
            return;
        };
        let w = self.capsule_width();
        let h = self.height_dips();
        self.atmosphere.step(scene, w, h);
        self.render_atmosphere_frame(scene);
        self.dcomp.commit_if_dirty();
    }

    pub(crate) fn render_all(&mut self) {
        // The resting rect, not the mid-slide one: a drop that lands while the
        // island is still animating in must resolve where the user aimed.
        crate::dock::widget_transfer::set_surface_bounds(
            self.hwnd,
            Some(self.resting_island_rect()),
        );
        if !self.is_visible {
            // Hidden islands do zero rendering work; the keys stay stale until shown.
            return;
        }
        self.refresh_system_card();
        let presentation = self.current_presentation();
        self.sync_presentation_nodes(presentation);
        // One header layout serves the clip, the chrome and the page strip below.
        let header = self.header_layout();
        // Keep the clip and page offsets in lockstep with the layout used for drawing.
        self.update_viewport_clip(&header);
        if self.slide_anim.is_none() && !self.is_dragging {
            self.slide_offset_px =
                -(self.current_page as f32) * header.content_width() * self.dpi();
        }
        self.render_chrome(&header);
        self.sync_media_ambient();
        match presentation {
            Presentation::Full => {
                if self.unified_detail_expanded() {
                    self.viewport_node.hide();
                } else {
                    self.viewport_node.set_transform(1.0, 1.0, 0.0, 0.0);
                    self.render_pages(true, &header);
                }
                self.render_details();
            }
            Presentation::Minimal => {}
            Presentation::Overlay => {
                self.render_overlay();
            }
        }
        // Mirrors the just-painted controls; shares their geometry snapshot.
        self.sync_accessible();
        self.dcomp.commit_if_dirty();
    }
}

impl DynamicIslandWindow {
    pub(crate) fn render_chrome(&mut self, header: &IslandHeaderLayout) -> bool {
        let dpi = self.dpi();
        let animating = self.slide_anim.is_some() || self.is_dragging;
        let mut rects = std::mem::take(&mut self.render_scratch.page_rects);
        self.render_scratch.dividers.clear();
        if !animating && self.layout_mode() == DynamicIslandLayout::Strip {
            let gap = self.strip_gap_dips();
            self.group_chip_rects_into_with_gap(self.current_page, header, gap, &mut rects);
            self.render_scratch
                .dividers
                .extend(rects.windows(2).map(|pair| {
                    let (_, left) = pair[0];
                    let (_, right) = pair[1];
                    (left.2 + right.0) * 0.5
                }));
        }
        self.render_scratch.page_rects = rects;
        let fill_rgb = island_fill_rgb(&self.settings, self.is_dark);
        let system_colors = self.system_colors;
        let border_rgb = self
            .settings
            .widget_border_color
            .as_deref()
            .and_then(design::parse_hex_rgb)
            .unwrap_or_else(|| design::active_palette(self.is_dark).border_rgb);
        let border_width = self.settings.widget_border_thickness.clamp(0.0, 8.0) as f32;
        let glass_host_active = self.glass_host_active();
        let presentation = self.current_presentation();
        let controls_visible = self.controls_visible();
        let show_pin = self.pin_visible();
        let waveform_active = self.waveform_timer && self.waveform_slot_visible();
        let dir = opentaskbar_ui::direction::direction();
        self.wave_rect = if !waveform_active {
            None
        } else if presentation == Presentation::Minimal {
            let right = self.capsule_width() - (self.corner_radius_dips() * 0.55).clamp(10.0, 16.0);
            let h = self.height_dips();
            let (wl, wr) = opentaskbar_ui::direction::mirror_span(
                dir,
                0.0,
                self.capsule_width(),
                right - 22.0,
                right,
            );
            Some((wl, h * 0.24, wr, h * 0.76))
        } else {
            let right = header.content_left - 2.0;
            let (wl, wr) = opentaskbar_ui::direction::mirror_span(
                dir,
                0.0,
                self.capsule_width(),
                right - 22.0,
                right,
            );
            Some((
                wl,
                COMPACT_HEIGHT_DIPS * 0.28,
                wr,
                COMPACT_HEIGHT_DIPS * 0.72,
            ))
        };
        if waveform_active {
            let color = system_colors.map_or_else(
                || design::active_palette(self.is_dark).widget_accent,
                |(text, _)| text,
            );
            if self.wave_color != Some(color)
                && let Ok(surface) = self.dcomp.create_rounded_rect_surface(
                    8,
                    16,
                    4.0,
                    (color.0, color.1, color.2, 0.92),
                )
            {
                for node in &self.wave_nodes {
                    if node.try_set_content(Some(&surface)).is_err() {
                        return false;
                    }
                }
                self.wave_color = Some(color);
            }
        }
        self.position_waveform();
        let minimal = presentation == Presentation::Minimal;
        let lyric_pill = if minimal {
            self.minimal_text.as_deref()
        } else {
            None
        };
        let mut key = std::mem::take(&mut self.render_scratch.chrome_key);
        key.clear();
        let _ = write!(
            key,
            "{presentation:?}|{controls_visible}|{show_pin}|{}|{}|{waveform_active}|{lyric_pill:?}|",
            self.pinned, self.privacy_dots,
        );
        let attached = self.attached_shape();
        let _ = write!(
            key,
            "{:.1}|{:.1}|{dpi}|{}|{:.3}|{:?}|{fill_rgb:?}|{}|{:?}|{:.1}|{header:?}|{}|{}|{:?}|{:?}|{border_rgb:?}|{border_width:.2}|{glass_host_active}|{system_colors:?}|{:?}|{}|{}",
            self.capsule_width(),
            self.height_dips(),
            self.is_dark,
            self.settings.dynamic_island_opacity,
            self.settings.dynamic_island_background,
            self.top_flush(),
            attached.map(|s| (
                s.edge,
                s.shoulder_radius_dips.to_bits(),
                s.outer_radius_dips.to_bits()
            )),
            self.corner_radius_dips(),
            self.current_page,
            self.island.expanded,
            self.hovered_btn,
            self.pressed_btn,
            self.render_scratch.dividers,
            self.maximized,
            self.maximize_keyboard_focus,
        );
        if key == self.chrome_key {
            self.render_scratch.chrome_key = key;
            return false;
        }
        let render = IslandChromeRender {
            width_dips: self.capsule_width(),
            height_dips: self.height_dips(),
            dpi,
            is_dark: self.is_dark,
            system_colors,
            opacity: self.settings.dynamic_island_opacity as f32,
            background: self.settings.dynamic_island_background,
            fill_rgb,
            top_flush: self.top_flush(),
            attached,
            radius_dips: self.corner_radius_dips(),
            layout: header,
            current_page: self.current_page,
            expanded: self.island.expanded,
            maximized: self.maximized,
            hovered_btn: if self.maximize_keyboard_focus {
                Some(IslandButton::Maximize)
            } else {
                self.hovered_btn
            },
            pressed_btn: self.pressed_btn,
            controls_visible,
            border_rgb,
            border_width_dips: border_width,
            glass_host_active,
            dividers_dips: &self.render_scratch.dividers,
            show_pin,
            pinned: self.pinned,
            waveform_active,
            minimal,
            lyric_pill,
            bare: presentation == Presentation::Overlay,
        };
        let rendered = match self
            .dcomp
            .create_island_chrome_surface_into(&mut self.chrome_surface, &render)
        {
            Ok(_) => {
                let surface = self
                    .chrome_surface
                    .as_ref()
                    .map(crate::dock::dcomp::OwnedSurface::surface);
                match surface {
                    Some(surface) => match self.chrome_node.try_set_content(Some(surface)) {
                        Ok(()) => {
                            std::mem::swap(&mut self.chrome_key, &mut key);
                            true
                        }
                        Err(error) => {
                            crate::dock::dcomp::log_graphics_error(
                                "DynamicIsland chrome SetContent failed",
                                &error,
                            );
                            false
                        }
                    },
                    None => false,
                }
            }
            Err(error) => {
                crate::dock::dcomp::log_graphics_error(
                    "DynamicIsland chrome surface creation failed",
                    &error,
                );
                false
            }
        };
        self.render_scratch.chrome_key = key;
        rendered
    }

    /// Writes the resting chip rects (island DIPs, no slide offset) of one page
    /// into `rects`, reusing its capacity across pages and renders.
    pub(crate) fn group_chip_rects_into(
        &self,
        page: usize,
        header: &IslandHeaderLayout,
        rects: &mut Vec<(usize, DipRect)>,
    ) {
        self.group_chip_rects_into_with_gap(page, header, self.strip_gap_dips(), rects);
    }

    /// [`group_chip_rects_into`](Self::group_chip_rects_into) with the strip
    /// gap resolved once by the caller (it is identical for every page, but
    /// resolving it scans the widget density settings).
    pub(crate) fn group_chip_rects_into_with_gap(
        &self,
        page: usize,
        header: &IslandHeaderLayout,
        gap: f32,
        rects: &mut Vec<(usize, DipRect)>,
    ) {
        page_chip_rects_into(
            &self.groups,
            &self.chip_widths,
            &self.page_ids,
            page,
            header,
            gap,
            rects,
        );
    }

    /// Resting chip rects (island DIPs, no slide offset) of one page.
    pub(crate) fn group_chip_rects(
        &self,
        page: usize,
        header: &IslandHeaderLayout,
    ) -> Vec<(usize, DipRect)> {
        let mut rects = Vec::new();
        self.group_chip_rects_into(page, header, &mut rects);
        rects
    }

    /// Positions every page and (re)draws the visible ones. `redraw == false` only
    /// draws pages that were never drawn (adjacent pages entering a slide).
    pub(crate) fn render_pages(&mut self, redraw: bool, header: &IslandHeaderLayout) -> bool {
        if is_modal_flyout_active() {
            return false;
        }
        let dpi = self.dpi();
        let vp_w_px = header.content_width() * dpi;
        let animating = self.slide_anim.is_some() || self.is_dragging;
        let border_rgb = self
            .settings
            .widget_border_color
            .as_deref()
            .and_then(design::parse_hex_rgb);
        let border_width = self.settings.widget_border_thickness.clamp(0.0, 8.0) as f32;
        let transfer_source = crate::dock::widget_transfer::source();
        let transfer_target = crate::dock::widget_transfer::target();
        let target_slot = transfer_target
            .as_ref()
            .filter(|target| {
                target.surface == crate::dock::widget_transfer::WidgetTransferSurface::Island
                    && target.hwnd == self.hwnd
            })
            .and_then(|target| target.insertion_index)
            .and_then(|position| {
                self.groups
                    .get(self.current_page)
                    .and_then(|group| group.get(position.min(group.len().saturating_sub(1))))
                    .copied()
            });
        let mut dirty = false;
        let gap = self.strip_gap_dips();
        let mut key = std::mem::take(&mut self.render_scratch.page_key);
        let mut rects = std::mem::take(&mut self.render_scratch.page_rects);
        for page in 0..self.groups.len() {
            self.group_chip_rects_into_with_gap(page, header, gap, &mut rects);
            let near =
                page == self.current_page || (animating && page.abs_diff(self.current_page) <= 1);
            let page_base_px = (page as f32) * vp_w_px;
            for &(idx, (l, t, r, b)) in &rects {
                if idx >= self.page_nodes.len() {
                    continue;
                }
                let base = (l * dpi + page_base_px, (t * dpi).round());
                self.page_base[idx] = base;
                let pos = ((base.0 + self.slide_offset_px).round(), base.1);
                let transfer_opacity = if transfer_source.as_ref().is_some_and(|source| {
                    source.hwnd == self.hwnd
                        && policy::same_widget_id(&source.widget_id, &self.page_ids[idx])
                }) {
                    0.55
                } else if transfer_target.as_ref().is_some_and(|target| {
                    target.surface == crate::dock::widget_transfer::WidgetTransferSurface::Island
                        && target.hwnd == self.hwnd
                }) {
                    if target_slot == Some(idx) { 0.72 } else { 0.9 }
                } else {
                    1.0
                };
                self.page_nodes[idx].set_opacity(transfer_opacity);
                if !near {
                    if !animating && !self.page_keys[idx].is_empty() {
                        if self.page_nodes[idx].try_set_content(None).is_err() {
                            continue;
                        }
                        self.page_keys[idx].clear();
                        self.page_surfaces[idx] = None;
                        dirty = true;
                    }
                    // Off-screen pages stay parked; they are drawn when they slide in.
                    if self.page_pos[idx] != pos {
                        self.page_nodes[idx].set_transform(1.0, 1.0, pos.0, pos.1);
                        self.page_pos[idx] = pos;
                        dirty = true;
                    }
                    continue;
                }
                if redraw || self.page_keys[idx].is_empty() {
                    let id = &self.page_ids[idx];
                    let (w, h) = (r - l, b - t);
                    if let Some(pill) = self.runtime.get().island_system_pill(id, &self.settings) {
                        key.clear();
                        let _ = write!(key, "{pill:?}|{w:.1}|{h:.1}|{dpi}|{}", self.is_dark);
                        if key != self.page_keys[idx] {
                            match self.dcomp.create_system_pill_surface(
                                &pill,
                                w,
                                h,
                                dpi,
                                self.is_dark,
                            ) {
                                Ok(surf) => {
                                    if let Err(error) =
                                        self.page_nodes[idx].try_set_content(Some(&surf))
                                    {
                                        crate::dock::dcomp::log_graphics_error(
                                            "DynamicIsland system pill SetContent failed",
                                            format_args!("(id={id}): {error}"),
                                        );
                                        continue;
                                    }
                                    self.page_surfaces[idx] = None;
                                    self.page_keys[idx].clone_from(&key);
                                    dirty = true;
                                }
                                Err(error) => {
                                    crate::dock::dcomp::log_graphics_error(
                                        "DynamicIsland system pill paint failed",
                                        format_args!("(id={id}, {w:.1}x{h:.1}): {error}"),
                                    );
                                }
                            }
                        }
                    } else {
                        let spec = self.island_chip_spec(id);
                        // No hover or press background effect on island chips
                        // (maintainer call): hover and press stay tracked in
                        // pointer handling for cursor feedback and click/swipe
                        // dispatch, but the chip surface always renders idle.
                        let interaction = WidgetInteraction::Idle;
                        spec.write_cache_key(&mut key);
                        if spec.can_follow_system_colors() {
                            opentaskbar_ui::chip_spec::write_system_colors_key(
                                &mut key,
                                win32::forced_window_colors(),
                            );
                        }
                        let _ =
                            write!(key, "|{w:.1}|{h:.1}|{dpi}|{}|{interaction:?}", self.is_dark);
                        if key != self.page_keys[idx] {
                            let surface_slot = &mut self.page_surfaces[idx];
                            match self.dcomp.paint_widget_chip_surface(
                                &spec,
                                w,
                                h,
                                dpi,
                                self.is_dark,
                                interaction,
                                border_rgb,
                                border_width,
                                ChipChrome::Bare,
                                &crate::dock::dcomp::ChipPaintData::Live,
                                |engine, sw, sh, paint| {
                                    crate::dock::dcomp::OwnedSurface::draw_into(
                                        surface_slot,
                                        engine,
                                        sw,
                                        sh,
                                        paint,
                                    )
                                },
                            ) {
                                Ok(replaced) => {
                                    if replaced
                                        && let Some(owned) = self.page_surfaces[idx].as_ref()
                                        && let Err(error) = self.page_nodes[idx]
                                            .try_set_content(Some(owned.surface()))
                                    {
                                        crate::dock::dcomp::log_graphics_error(
                                            "DynamicIsland chip SetContent failed",
                                            format_args!("(id={id}): {error}"),
                                        );
                                        continue;
                                    }
                                    self.page_keys[idx].clone_from(&key);
                                    dirty = true;
                                }
                                Err(error) => {
                                    crate::dock::dcomp::log_graphics_error(
                                        "DynamicIsland chip paint failed",
                                        format_args!("(id={id}, {w:.1}x{h:.1}): {error}"),
                                    );
                                }
                            }
                        }
                    }
                }
                if self.page_pos[idx] != pos {
                    self.page_nodes[idx].set_transform(1.0, 1.0, pos.0, pos.1);
                    self.page_pos[idx] = pos;
                    dirty = true;
                }
            }
        }
        self.render_scratch.page_key = key;
        self.render_scratch.page_rects = rects;
        dirty
    }

    pub(crate) fn update_page_positions_only(&mut self) {
        for (idx, node) in self.page_nodes.iter().enumerate() {
            if self.page_keys[idx].is_empty() {
                continue;
            }
            let (x, y) = self.page_base[idx];
            let pos = ((x + self.slide_offset_px).round(), y);
            if self.page_pos[idx] != pos {
                node.set_transform(1.0, 1.0, pos.0, pos.1);
                self.page_pos[idx] = pos;
            }
        }
        self.dcomp.commit_if_dirty();
    }

    /// Expanded System & Controls card, cached by its content and interaction state.
    fn render_system_details(
        &mut self,
        id: String,
        spec: widgets::IslandDetailSpec,
        card: &widgets::island_system::SystemCard,
    ) -> bool {
        self.clock_calendar = None;
        let dpi = self.dpi();
        let bottom_inset = if self.groups.len() > 1 {
            DETAILS_BOTTOM_WITH_DOTS_DIPS
        } else {
            island_geo::DETAILS_PADDING_BOTTOM_DIPS
        };
        let layout = island_system_detail_layout(
            card,
            self.width_dips,
            MEDIA_EXPANDED_HEADER_DIPS,
            self.height_dips(),
            bottom_inset,
        );
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        let digest = {
            use std::hash::{Hash, Hasher};
            // Hash into a fixed-width key instead of formatting the whole card
            // and layout structs into a large heap string on every repaint.
            let debug_hash =
                |value: &dyn std::fmt::Debug, h: &mut std::collections::hash_map::DefaultHasher| {
                    struct HashWriter<'a>(&'a mut std::collections::hash_map::DefaultHasher);
                    impl std::fmt::Write for HashWriter<'_> {
                        fn write_str(&mut self, s: &str) -> std::fmt::Result {
                            self.0.write(s.as_bytes());
                            Ok(())
                        }
                    }
                    let _ = write!(HashWriter(h), "{value:?}");
                };
            debug_hash(card, &mut hasher);
            debug_hash(&spec.actions, &mut hasher);
            debug_hash(&layout, &mut hasher);
            dpi.to_bits().hash(&mut hasher);
            self.is_dark.hash(&mut hasher);
            self.hovered_action.hash(&mut hasher);
            self.pressed_action.hash(&mut hasher);
            hasher.finish()
        };
        let mut key = std::mem::take(&mut self.render_scratch.detail_key);
        key.clear();
        let _ = write!(key, "system|{id}|{digest:016x}");
        let mut dirty = false;
        if key != self.detail_key {
            let state = SystemCardState {
                hovered: self.hovered_action,
                pressed: self.pressed_action,
            };
            match self.dcomp.create_island_system_surface(
                card,
                &spec,
                &layout,
                dpi,
                self.is_dark,
                &state,
            ) {
                Ok(surf) => {
                    if self.details_node.try_set_content(Some(&surf)).is_err() {
                        self.render_scratch.detail_key = key;
                        return false;
                    }
                    let (shift_x, fade) = self.detail_transition_effect(std::time::Instant::now());
                    self.details_node.set_opacity(fade);
                    self.details_node.set_transform(
                        1.0,
                        1.0,
                        (layout.panel.0 * dpi).round() + shift_x,
                        (layout.panel.1 * dpi).round(),
                    );
                    self.details_visible = true;
                    std::mem::swap(&mut self.detail_key, &mut key);
                }
                Err(error) => {
                    crate::dock::dcomp::log_graphics_error(
                        "DynamicIsland detail surface creation failed",
                        format_args!("(id={id}): {error}"),
                    );
                    self.details_node.set_content(None);
                    self.details_node.set_opacity(0.0);
                    self.details_node.hide();
                    self.details_visible = false;
                    self.detail_key.clear();
                }
            }
            dirty = true;
        }
        self.render_scratch.detail_key = key;
        self.detail_page_id = Some(id);
        self.detail_spec = Some(spec);
        self.detail_layout = Some(layout);
        self.detail_pack7 = None;
        dirty
    }

    /// Window geometry and interaction state the expanded card is built from.
    fn detail_inputs(&self, height_dips: f32) -> DetailInputs<'_> {
        DetailInputs {
            settings: &self.settings,
            is_dark: self.is_dark,
            width_dips: self.width_dips,
            height_dips,
            maximized_progress: self.maximize_motion.value,
            header_height_dips: self.header_height_dips(),
            bottom_inset: self.detail_bottom_inset(),
            scroll_offset: self.detail_scroll_offset,
            notch_stats: self.notch_stats_expanded(),
            allow_open_full: true,
            copied_clip: self.copied_clip.map(|(entry, _)| entry),
            media_scrub_ratio: self.media_scrub_ratio,
            hovered_media_bar: self.hovered_media_bar
                || self.detail_layout.as_ref().is_some_and(|layout| {
                    layout.media.is_some() && self.hovered_action == Some(layout.buttons.len())
                }),
            clock: ClockDetailInputs {
                selected_day: self.clock_selected_day,
                note_draft: &self.clock_note_draft,
                note_input_focused: self.clock_note_input_focused,
                hovered_day: self.clock_hovered_day,
                focused_day: if self.clock_note_input_focused {
                    None
                } else {
                    self.focused_clock_day().map(|(_, _, day)| day)
                },
                hovered_drawer_target: self
                    .clock_hovered_drawer_target
                    .or_else(|| self.focused_clock_drawer()),
            },
        }
    }

    /// Expanded live detail card (rebuilt from `island_detail_spec` on every tick, cached
    /// by its content) or the "no widgets" hint.
    pub(crate) fn render_details(&mut self) -> bool {
        if is_modal_flyout_active() {
            return false;
        }
        let dpi = self.dpi();
        if let Some((id, spec, card)) = self.active_system_card().cloned() {
            return self.render_system_details(id, spec, &card);
        }
        if self.island.expanded
            && let Some(id) = self.current_widget_id().map(str::to_owned)
        {
            if self
                .copied_clip
                .is_some_and(|(_, at)| at.elapsed() >= COPIED_FLASH)
            {
                self.copied_clip = None;
            }
            let glass_host_active = self.glass_host_active();
            let inputs = self.detail_inputs(self.height_dips());
            let mut runtime = self.runtime;
            let model = build_detail_model(runtime.get(), &id, &inputs);
            self.clock_calendar = model.clock.as_ref().map(|clock| {
                (
                    clock.year,
                    clock.month,
                    widgets::telemetry::CalendarGridInfo::new(
                        clock.year,
                        clock.month,
                        clock.first_day_of_week,
                    ),
                )
            });
            if model.clock.is_some() {
                self.clock_note_ids.clone_from(&model.clock_note_ids);
            }
            self.detail_scroll_offset = model.clamp_scroll(self.detail_scroll_offset);
            let mut key = std::mem::take(&mut self.render_scratch.detail_key);
            key.clear();
            model.write_cache_key(
                &mut key,
                &id,
                dpi,
                self.is_dark,
                glass_host_active,
                self.hovered_action,
                self.pressed_action,
                self.clock_hovered_drawer_target,
            );
            let mut dirty = false;
            if key != self.detail_key {
                let shown = model.shown_spec();
                let label = loc::t(loc::Key::WidgetOpenDetails);
                let render = model.render(
                    &shown,
                    label,
                    dpi,
                    self.is_dark,
                    self.system_colors,
                    self.hovered_action,
                    self.pressed_action,
                );
                match self
                    .dcomp
                    .create_island_detail_surface_into(&mut self.detail_surface, &render)
                {
                    Ok(_) => {
                        let surface = self
                            .detail_surface
                            .as_ref()
                            .map(crate::dock::dcomp::OwnedSurface::surface);
                        let Some(surface) = surface else {
                            self.render_scratch.detail_key = key;
                            return false;
                        };
                        if self.details_node.try_set_content(Some(surface)).is_err() {
                            self.render_scratch.detail_key = key;
                            return false;
                        }
                        let (shift_x, fade) =
                            self.detail_transition_effect(std::time::Instant::now());
                        self.details_node.set_opacity(fade);
                        self.details_node.set_transform(
                            1.0,
                            1.0,
                            (model.layout.panel.0 * dpi).round() + shift_x,
                            (model.layout.panel.1 * dpi).round(),
                        );
                        self.details_visible = true;
                        std::mem::swap(&mut self.detail_key, &mut key);
                    }
                    Err(error) => {
                        crate::dock::dcomp::log_graphics_error(
                            "DynamicIsland system detail surface creation failed",
                            format_args!("(id={id}): {error}"),
                        );
                        self.details_node.set_content(None);
                        self.details_node.set_opacity(0.0);
                        self.details_node.hide();
                        self.details_visible = false;
                        self.detail_key.clear();
                    }
                }
                dirty = true;
            }
            self.render_scratch.detail_key = key;
            self.detail_page_id = Some(id);
            self.detail_spec = Some(model.spec);
            self.detail_layout = Some(model.layout);
            self.detail_pack7 = model.pack7;
            return dirty;
        }

        self.detail_page_id = None;
        self.clock_calendar = None;
        self.detail_spec = None;
        self.detail_layout = None;
        self.detail_pack7 = None;
        if self.page_ids.is_empty() {
            let mut key = std::mem::take(&mut self.render_scratch.detail_key);
            key.clear();
            let _ = write!(key, "empty|{:.1}|{dpi}|{}", self.width_dips, self.is_dark);
            if key == self.detail_key {
                self.render_scratch.detail_key = key;
                return false;
            }
            let label = loc::t(loc::Key::DynamicIslandEmpty);
            let text_w = (self.width_dips - 28.0).max(80.0);
            let text_h = COMPACT_HEIGHT_DIPS - 10.0;
            if let Ok(text) = self.dcomp.create_widget_text_surface(
                label,
                None,
                text_w,
                text_h,
                dpi,
                self.is_dark,
            ) {
                if self.details_node.try_set_content(Some(&text)).is_err() {
                    self.render_scratch.detail_key = key;
                    return false;
                }
                self.details_node.set_opacity(1.0);
                self.details_node.set_transform(
                    1.0,
                    1.0,
                    (14.0 * dpi).round(),
                    (5.0 * dpi).round(),
                );
                self.details_visible = true;
                std::mem::swap(&mut self.detail_key, &mut key);
            } else {
                self.details_node.set_content(None);
                self.details_node.set_opacity(0.0);
                self.details_node.hide();
                self.details_visible = false;
                self.detail_key.clear();
            }
            self.render_scratch.detail_key = key;
            return true;
        }
        if self.detail_key.as_str() == "hidden" {
            // A morph timer may have re-applied a transform while this node was
            // parked; keep the parked state authoritative.
            self.details_node.set_content(None);
            self.details_node.set_opacity(0.0);
            self.details_node.hide();
            return false;
        }
        self.details_node.set_content(None);
        self.details_node.set_opacity(0.0);
        self.details_node.hide();
        self.details_visible = false;
        "hidden".clone_into(&mut self.detail_key);
        true
    }
}

/// Collapsed width of one island page, measured on the chip the island paints.
pub(crate) fn measured_page_width(
    engine: &DcompEngine,
    runtime: &widgets::WidgetRuntime,
    id: &str,
    settings: &DockSettings,
    is_dark: bool,
) -> f32 {
    if widgets::island_quotes::is_quote_page(id) {
        let spec = runtime.island_chip_spec(id, settings, is_dark);
        return sanitize_width(engine.compact_island_chip_width(&spec).unwrap_or(216.0));
    }
    // A live channel or a playing video sizes its pill to the measured content.
    if widgets::LivePlatform::from_widget_id(id).is_some()
        && let Some(width) = live_page_width(engine, runtime, id, settings, is_dark)
    {
        return sanitize_width(width);
    }
    if let Some(chip) = runtime.productivity_chip(id, settings) {
        if let widgets::island_productivity::ProductivityChip::Awake { countdown, mood } = &chip {
            return sanitize_width(engine.dock_awake_width_for_text(
                *mood,
                countdown,
                COMPACT_HEIGHT_DIPS,
                widgets::island_productivity::compact_width(&chip),
            ));
        }
        return sanitize_width(widgets::island_productivity::compact_width(&chip));
    }
    if let Some(pill) = runtime.island_system_pill(id, settings) {
        return sanitize_width(engine.system_pill_width(&pill));
    }
    let canonical = registry::canonical_widget_id(id);
    if opentaskbar_ui::chip_spec::is_content_sized_count_widget(canonical)
        || !settings.ai_widget_style(id).appearance.is_original()
    {
        let spec = runtime.island_chip_spec(id, settings, is_dark);
        if let Some(width) = engine.dock_count_chip_width(&spec) {
            return sanitize_width(width);
        }
    }
    let width = if resolve_widget_density(settings, id) == WidgetDensityMode::Compact {
        if matches!(
            canonical,
            "clock" | "dayprogress" | "weekprogress" | "monthprogress" | "yearprogress"
        ) {
            let spec = runtime.chip_spec(id, settings, is_dark);
            engine
                .compact_island_chip_width(spec.unstyled())
                .unwrap_or_else(|| runtime.island_width_dips(id, settings))
        } else {
            runtime.island_width_dips_for_density(id, settings, widget_density_for(settings, id))
        }
    } else {
        runtime.island_width_dips(id, settings)
    };
    sanitize_width(width)
}

/// Width of a live channel page, measured on the chip the island paints. The dock look
/// of the widget has other content and must not size it.
pub(crate) fn live_page_width(
    engine: &DcompEngine,
    runtime: &widgets::WidgetRuntime,
    id: &str,
    settings: &DockSettings,
    is_dark: bool,
) -> Option<f32> {
    let spec = runtime.island_chip_spec(id, settings, is_dark);
    engine
        .live_pill_width(&spec)
        .or_else(|| engine.dock_count_chip_width(&spec))
}
