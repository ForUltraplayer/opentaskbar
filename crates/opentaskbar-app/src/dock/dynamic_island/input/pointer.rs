#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
#![allow(clippy::checked_conversions)]
use crate::dock::dynamic_island::*;
use crate::dock::widget_transfer::{self, WidgetTransferSource, WidgetTransferSurface};
use crate::platform::win32_helpers::decode_wm_char;
use crate::touch::win32::DecodedTouch;
use crate::touch::{TouchEvent, TouchGesture};
use windows_sys::Win32::Foundation::POINT;
use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;

thread_local! {
    /// First half of a surrogate pair typed into the day-note field; one note field has the
    /// keyboard at a time, so the island windows of the UI thread share it.
    static PENDING_NOTE_SURROGATE: std::cell::Cell<Option<u16>> =
        const { std::cell::Cell::new(None) };
}

/// Timeline ratio from a physical-pixel x offset on a bar of `width_px`, using a
/// DIP thumb `radius_dip` scaled to pointer pixels so 0 px and the bar end map to
/// exactly 0.0 and 1.0 regardless of DPI.
pub(crate) fn media_progress_ratio_px(x_px: f32, width_px: f32, radius_dip: f32, dpi: f32) -> f32 {
    let dpi = if dpi.is_finite() && dpi > 0.0 {
        dpi
    } else {
        1.0
    };
    crate::widgets::media_ext::island_slider_ratio_at(x_px, width_px, radius_dip * dpi)
}

impl DynamicIslandWindow {
    /// Converts window-client pixels to capsule-local DIPs.
    pub(crate) fn to_local_dips(&self, mx_px: f32, my_px: f32) -> (f32, f32) {
        let dpi = self.dpi();
        let (ox, oy) = self.origin_dips();
        (mx_px / dpi - ox, my_px / dpi - oy)
    }

    /// Feeds one decoded `WM_TOUCH` contact into the recognizer and dispatches
    /// the gesture. The island's handlers take client pixels, so DIP positions
    /// are scaled back; the recognizer itself works in DIPs.
    pub(crate) fn handle_touch(&mut self, decoded: DecodedTouch) {
        let DecodedTouch { event, at, .. } = decoded;
        let gesture = self.touch.feed(event, at);
        let dpi = self.dpi();
        match event {
            TouchEvent::Down { x, y, .. } => {
                if self.touch.contact_count() == 1 {
                    self.handle_lbutton_down(x * dpi, y * dpi);
                } else {
                    // A second finger enters pan mode: cancel any single-finger
                    // press so its visual cannot linger through the gesture.
                    // Drop the capture the first finger took first, otherwise
                    // it stays owned until some later click.
                    self.release_owned_capture();
                    self.handle_capture_changed();
                }
            }
            TouchEvent::Move { x, y, .. } => {
                // Two-finger pan is unused on the island (it pages with a
                // single-finger swipe); only single-contact moves drive input.
                if matches!(gesture, Some(TouchGesture::PanMoved { .. })) {
                    return;
                }
                self.handle_mouse_move(x * dpi, y * dpi);
            }
            TouchEvent::Up { .. } => match gesture {
                Some(TouchGesture::Tap { x, y } | TouchGesture::DragEnded { x, y }) => {
                    self.handle_lbutton_up(x * dpi, y * dpi);
                }
                // Long-press and two-finger tap are both the right-click path.
                Some(TouchGesture::LongPress { .. } | TouchGesture::TwoFingerTap { .. }) => {
                    self.handle_rbutton_up();
                }
                _ => {}
            },
        }
    }

    pub(crate) fn hit_button(&self, mx: f32, my: f32) -> Option<IslandButton> {
        if self.current_presentation() != Presentation::Full {
            return None;
        }
        let header = self.header_layout();
        if let Some(rect) = header.expand
            && rect_contains(rect, mx, my)
        {
            return Some(IslandButton::Expand);
        }
        if let Some(rect) = header.maximize
            && rect_contains(rect, mx, my)
        {
            return Some(IslandButton::Maximize);
        }
        if self.pin_visible()
            && let Some(rect) = header.pin
            && rect_contains(rect, mx, my)
        {
            return Some(IslandButton::Pin);
        }
        if let Some(rect) = header.prev
            && rect_contains(rect, mx, my)
        {
            return Some(IslandButton::Prev);
        }
        if let Some(rect) = header.next
            && rect_contains(rect, mx, my)
        {
            return Some(IslandButton::Next);
        }
        header.dots.iter().find_map(|(page, (l, t, r, b))| {
            let hit = (l - 2.5, t - 4.0, r + 2.5, b + 4.0);
            (rect_contains(hit, mx, my) && *page <= usize::from(u8::MAX))
                .then_some(IslandButton::Dot(*page as u8))
        })
    }

    /// Chip under the pointer on the current page: `(widget index, rect)`.
    pub(crate) fn hit_chip(&self, mx: f32, my: f32) -> Option<(usize, DipRect)> {
        if self.slide_anim.is_some()
            || self.is_dragging
            || self.current_presentation() != Presentation::Full
            || self.unified_detail_expanded()
        {
            return None;
        }
        let header = self.header_layout();
        if mx < header.content_left || mx > header.content_right {
            return None;
        }
        self.group_chip_rects(self.current_page, &header)
            .into_iter()
            .find(|(_, rect)| rect_contains(*rect, mx, my))
    }

    pub(crate) fn hit_action(&self, mx: f32, my: f32) -> Option<usize> {
        if !self.island.expanded || self.current_presentation() != Presentation::Full {
            return None;
        }
        self.detail_layout
            .as_ref()?
            .buttons
            .iter()
            .position(|rect| rect_contains(*rect, mx, my))
    }

    /// Maps a local DIP X coordinate onto the expanded Media timeline bar regardless
    /// of vertical pointer drift during an active captured drag-scrub.
    pub(crate) fn media_progress_ratio_at_x(&self, mx: f32) -> Option<f32> {
        if !self.media_detail_expanded() {
            return None;
        }
        let bar = self.detail_layout.as_ref()?.media.as_ref()?.progress_bar;
        let width = bar.2 - bar.0;
        if width <= 1.0 {
            return None;
        }
        let radius = crate::widgets::media_ext::island_slider_thumb_radius(0.0);
        Some(media_progress_ratio_px(mx - bar.0, width, radius, 1.0))
    }

    /// True when the active SMTC session supports seeking and has a valid finite duration.
    pub(crate) fn can_scrub_media(&mut self) -> bool {
        let snap = self.runtime.get().media_snapshot();
        let dur = snap.effective_duration_secs_f64();
        !snap.title.is_empty()
            && snap.can_seek
            && snap.timeline_status.is_ready()
            && dur.is_finite()
            && dur > 0.0
    }

    /// Click target for the expanded Media card's timeline bar, returning the
    /// normalized seek ratio in `[0.0, 1.0]`.
    pub(crate) fn hit_media_progress_ratio(&self, mx: f32, my: f32) -> Option<f32> {
        if !self.media_detail_expanded() {
            return None;
        }
        let bar = self.detail_layout.as_ref()?.media.as_ref()?.progress_bar;
        let width = bar.2 - bar.0;
        if width <= 1.0 {
            return None;
        }
        let hit = (bar.0 - 4.0, bar.1 - 8.0, bar.2 + 4.0, bar.3 + 8.0);
        rect_contains(hit, mx, my).then(|| {
            // `mx`, `my` and `bar` are all DIPs (see `to_local_dips`), so the DIP thumb
            // inset is used as-is with a unit scale; scaling by the pointer DPI would
            // over-inset the thumb and skew the seek target at 150-200% DPI.
            let radius = crate::widgets::media_ext::island_slider_thumb_radius(0.0);
            media_progress_ratio_px(mx - bar.0, width, radius, 1.0)
        })
    }

    /// Seeks the active SMTC session off the UI thread so WinRT never blocks input.
    pub(crate) fn seek_media_to_ratio(&mut self, ratio: f32) {
        let snap = self.runtime.get().media_snapshot();
        let dur = snap.effective_duration_secs_f64();
        if snap.title.is_empty()
            || !snap.can_seek
            || !snap.timeline_status.is_ready()
            || !dur.is_finite()
            || dur <= 0.0
        {
            return;
        }
        let target_secs = (f64::from(ratio.clamp(0.0, 1.0)) * dur).clamp(0.0, dur);
        // Anchor locally so a stale provider echo cannot snap the bar back, and coalesce the
        // WinRT seek onto a worker (latest target wins; never blocks input).
        let runtime = self.runtime.get();
        let now = runtime.now_secs();
        if self.preview_mode {
            return;
        }
        crate::widgets::media_ext::confirm_seek(&mut runtime.media_timeline, target_secs, now);
        runtime.seek_media_coalesced(target_secs);
    }

    pub(crate) fn open_flyout_for(&mut self, wid: &str) {
        if has_real_widget_flyout(wid) {
            self.open_flyout_unchecked(wid);
        }
    }

    /// Opens the flyout `wid` below the island, including the helper flyouts
    /// (`quicknetworkwifi`, `quicknetworkbt`) that are not widgets themselves.
    pub(crate) fn open_flyout_unchecked(&mut self, wid: &str) {
        if self.preview_mode || self.flyout_open || is_modal_flyout_active() {
            return;
        }
        let dpi = self.dpi();
        let visible = self.visible_island_rect();
        let (anchor_x, anchor_y) = island_flyout_anchor(
            visible.left,
            visible.right - visible.left,
            visible.bottom,
            dpi,
        );
        self.flyout_open = true;
        self.pause_modal_timers();
        // Remember the app to switch before the flyout itself takes foreground;
        // keyboard-layout rows must target that app, not our popup.
        let foreground =
            unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() } as HWND;
        if !foreground.is_null() && foreground as usize != self.hwnd {
            let mut pid = 0u32;
            unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(
                    foreground, &mut pid,
                );
            }
            if pid != 0 && pid != std::process::id() {
                self.runtime
                    .get()
                    .set_keyboard_target_hwnd(foreground as usize);
            }
        }
        // Dispatches to the real `widgets::WidgetRuntime::open_widget_flyout_on_edge`
        // implementation (calendar, mixer, stats, AI quotas, custom widgets, ...).
        // `FlyoutEdge::Top` opens the popup downward, directly below the island.
        let changed = {
            let _modal_guard = ModalFlyoutGuard::enter();
            self.runtime.get().open_widget_flyout_on_edge(
                wid,
                self.hwnd,
                self.is_dark,
                anchor_x,
                anchor_y,
                crate::ui::flyout::FlyoutEdge::Top,
                &mut self.settings,
            )
        };
        self.flyout_open = false;
        self.resume_modal_timers();
        if changed {
            self.save_and_broadcast();
        } else {
            self.render_all();
            self.update_fast_tick();
        }
    }

    /// Visible capsule rect in physical screen pixels: the window rect minus the
    /// Floating margin and the auto-hide slide (the content slides, the HWND stays).
    pub(crate) fn visible_island_rect(&self) -> windows::Win32::Foundation::RECT {
        let dpi = self.dpi();
        let (win_w, win_h) = self.window_size_px();
        let (ox, oy) = self.origin_dips();
        let mut rc = windows_sys::Win32::Foundation::RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        // SAFETY: `self.hwnd` is this island's live window handle.
        let ok = unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect(self.hwnd as HWND, &mut rc)
        } != 0;
        if !ok || rc.right <= rc.left || rc.bottom <= rc.top {
            rc.left = self.monitor.left + (self.monitor.width() - win_w) / 2;
            rc.top = self.monitor.top;
            rc.right = rc.left + win_w;
            rc.bottom = rc.top + win_h;
        }
        let left = rc.left + (ox * dpi).round() as i32;
        let top = rc.top + (oy * dpi).round() as i32;
        let right = left + (self.capsule_width() * dpi).ceil() as i32;
        let bottom = top + (self.height_dips() * dpi).ceil() as i32;
        let offset_y = (self.hide_progress * self.hide_slide_px()).round() as i32;
        windows::Win32::Foundation::RECT {
            left,
            top: top - offset_y,
            right,
            bottom: (bottom - offset_y).max(top - offset_y),
        }
    }

    /// Un-hidden version of `visible_island_rect()`: the real HWND position
    /// (so the configured island position is honoured) with the auto-hide slide added back.
    pub(crate) fn resting_island_rect(&self) -> windows::Win32::Foundation::RECT {
        let rect = self.visible_island_rect();
        let offset = (self.hide_progress * self.hide_slide_px()).round() as i32;
        windows::Win32::Foundation::RECT {
            left: rect.left,
            top: rect.top + offset,
            right: rect.right,
            bottom: rect.bottom + offset,
        }
    }

    /// Context menus open below the visible island (`MenuEdge::Top`).
    pub(crate) fn island_menu_anchor(&self) -> Option<crate::ui::menu::MenuAnchor> {
        Some(crate::ui::menu::MenuAnchor {
            visible_rect: self.visible_island_rect(),
            edge: Some(crate::ui::menu::MenuEdge::Top),
        })
    }

    /// Wheel over the island: horizontal wheel or `Shift`+wheel pages; otherwise
    /// Audio/Media adjust the volume unless the Audio wheel is turned off, and
    /// Keyboard cycles the input layout.
    pub(crate) fn handle_wheel(&mut self, delta: i16, horizontal: bool, shift: bool) {
        if delta == 0 {
            return;
        }
        if horizontal {
            self.wheel_page(if delta > 0 { 1 } else { -1 });
            return;
        }
        if shift {
            self.wheel_page(if delta > 0 { -1 } else { 1 });
            return;
        }
        let Some(wid) = self.current_widget_id().map(str::to_owned) else {
            return;
        };
        match registry::canonical_widget_id(&wid) {
            "audio" | "media" if widgets::audio_wheel_volume_enabled(&self.settings) => {
                self.runtime.get().adjust_volume_wheel(
                    i32::from(delta),
                    widgets::volume_wheel_step(&self.settings),
                );
                if self.settings.hud_volume_enabled()
                    && let Some((pct, muted)) = self.runtime.get().audio_volume_snapshot()
                {
                    let event = make_volume_hud_event(pct, muted, &self.settings);
                    self.push_overlay(IslandOverlay::Hud(event));
                }
                self.render_all();
            }
            "brightness" if self.settings.brightness_wheel_enabled() => {
                let updated = self.runtime.get().adjust_brightness_wheel(
                    i32::from(delta),
                    Some(self.monitor.device_name.as_str()),
                    &self.settings,
                );
                if self.settings.hud_brightness_enabled()
                    && let Some(pct) = updated
                {
                    let event = make_brightness_hud_event(pct, &self.settings);
                    self.push_overlay(IslandOverlay::Hud(event));
                }
                self.render_all();
            }
            "keyboard" => {
                let foreground =
                    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() }
                        as usize;
                if foreground != 0 && foreground != self.hwnd {
                    self.runtime.get().set_keyboard_target_hwnd(foreground);
                }
                self.runtime.get().cycle_keyboard_layout(delta < 0);
                self.runtime.get().tick(&self.settings);
                self.render_all();
            }
            _ => {}
        }
    }

    /// Persists island-originated edits through the same locked 3-way merge
    /// the dock uses: the island snapshot is merged onto the latest file
    /// (concurrent Settings edits survive), and a file that has become
    /// unreadable aborts the write instead of being replaced by defaults.
    /// (N1: previously this wrote the whole in-memory snapshot directly,
    /// silently swallowing concurrent Settings changes and, if the file was
    /// rejected, erasing the recoverable original.)
    pub(crate) fn save_and_broadcast(&mut self) -> bool {
        if self.preview_mode {
            self.settings_baseline = self.settings.clone();
            return false;
        }
        let baseline = self.settings_baseline.clone();
        let edited = self.settings.clone();
        let result = settings::update_settings(&settings::settings_path(), |loaded| match loaded {
            Ok(latest) => settings::merge_edited_settings(&baseline, &edited, latest)
                .map(Some)
                .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err)),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Some(edited.clone())),
            Err(err) => Err(std::io::Error::new(
                err.kind(),
                format!("settings file became unreadable; refusing to overwrite it ({err})"),
            )),
        });
        let merged = match result {
            Ok(Some(merged)) => merged,
            Ok(None) => return false,
            Err(err) => {
                opentaskbar_core::log::error(format!("DynamicIsland settings save failed: {err}"));
                return false;
            }
        };
        self.settings = merged.clone();
        self.settings_baseline = merged;
        // SAFETY: `PostMessageW` is always asynchronous, even to same-thread
        // dock windows; `SendNotifyMessageW` would synchronously re-enter
        // `reload_settings_live` while `&mut DynamicIslandWindow` is still live.
        unsafe {
            if self.reload_msg != 0 {
                windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
                    windows_sys::Win32::UI::WindowsAndMessaging::HWND_BROADCAST,
                    self.reload_msg,
                    0,
                    0,
                );
            }
        }
        true
    }

    pub(crate) fn handle_mouse_move(&mut self, mx_px: f32, my_px: f32) {
        let had_maximize_focus = std::mem::take(&mut self.maximize_keyboard_focus);
        if !self.tracking_mouse {
            self.tracking_mouse = true;
            let mut tme = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.hwnd as HWND,
                dwHoverTime: 0,
            };
            unsafe {
                TrackMouseEvent(&mut tme);
            }
        }

        let dpi = self.dpi();
        let (mx, my) = self.to_local_dips(mx_px, my_px);
        if let Some(ref mut glass) = self.spatial_glass {
            glass.set_pointer(mx_px, my_px);
        }
        if !self.pointer_inside {
            self.pointer_inside = true;
            self.on_pointer_enter();
        }

        if widget_transfer::active()
            && widget_transfer::source().is_some_and(|source| {
                source.hwnd == self.hwnd && source.surface == WidgetTransferSurface::Island
            })
        {
            let mut point = POINT::default();
            // SAFETY: GetCursorPos writes the current physical screen point to a local value.
            if unsafe { GetCursorPos(&raw mut point) } != 0 {
                let target = widget_transfer::update_point(point, Some(&self.dcomp));
                widget_transfer::notify_target();
                if let Some(target) = target
                    && target.surface == WidgetTransferSurface::Island
                    && target.hwnd == self.hwnd
                {
                    widget_transfer::set_island_insertion_index(
                        self.island_transfer_insertion_index(point),
                        &self.page_ids,
                    );
                }
            }
            self.render_all();
            return;
        }

        match self.current_presentation() {
            Presentation::Overlay => {
                let next = self.hit_overlay_button(mx, my);
                if next != self.hovered_overlay_btn {
                    self.hovered_overlay_btn = next;
                    self.render_all();
                }
                return;
            }
            Presentation::Minimal => return,
            Presentation::Full => {}
        }

        if let Some((kind, track)) = self.slider_drag {
            self.apply_system_slider(kind, island_slider_ratio(track, mx));
            return;
        }

        if self.media_scrub_ratio.is_some() {
            if let Some(ratio) = self.media_progress_ratio_at_x(mx) {
                self.media_scrub_ratio = Some(ratio);
                self.hovered_media_bar = true;
                self.render_all();
            }
            return;
        }

        if self.is_dragging {
            let dx_px = mx_px - self.drag_start_x;
            let vp_w_px = self.viewport_width_px();
            let base = -(self.drag_start_page as f32) * vp_w_px;
            let at_edge = (self.drag_start_page == 0 && dx_px > 0.0)
                || (self.drag_start_page + 1 >= self.groups.len() && dx_px < 0.0);
            let resisted = if at_edge { dx_px * 0.22 } else { dx_px };
            self.slide_offset_px = base + resisted.clamp(-vp_w_px, vp_w_px);
            self.update_page_positions_only();
            return;
        }

        if self.pointer_down
            && self.pressed_chip.is_some()
            && (mx_px - self.drag_start_x).abs() > 8.0 * dpi
        {
            let Some(idx) = self.pressed_chip else {
                return;
            };
            let Some(widget_id) = self.page_ids.get(idx).cloned() else {
                return;
            };
            let ghost = self.widget_ghost_frame(idx);
            let mut point = POINT::default();
            // SAFETY: GetCursorPos writes the current physical screen point to a local value.
            if unsafe { GetCursorPos(&raw mut point) } != 0
                && ghost.is_some_and(|frame| {
                    widget_transfer::begin(
                        WidgetTransferSource {
                            widget_id,
                            surface: WidgetTransferSurface::Island,
                            hwnd: self.hwnd,
                            display_key: self.monitor.settings_id().to_owned(),
                        },
                        point,
                        &self.dcomp,
                        frame,
                    )
                })
            {
                self.pressed_chip = None;
                self.hovered_chip = None;
                self.render_all();
            } else {
                self.pressed_chip = None;
                self.pointer_down = false;
                crate::dock::drag_input::cancel(self.hwnd);
                // SAFETY: this gesture owns the island's pointer capture.
                self.release_owned_capture();
                self.render_all();
            }
            return;
        }

        if self.pointer_down
            && self.pressed_btn.is_none()
            && self.pressed_action.is_none()
            && self.pressed_chip.is_none()
            && self.hit_media_progress_ratio(mx, my).is_none()
            && self.groups.len() > 1
            && (mx_px - self.drag_start_x).abs() > 6.0 * dpi
        {
            self.is_dragging = true;
            self.slide_anim = None;
            unsafe {
                KillTimer(self.hwnd as HWND, TIMER_ANIM);
            }
            self.pressed_chip = None;
            self.hovered_chip = None;
            self.chrome_key.clear();
            self.render_all();
            return;
        }

        let next_btn = self.hit_button(mx, my);
        let next_action = self
            .hit_action(mx, my)
            .or_else(|| self.hit_system_slider_action(mx, my));
        let next_media_bar = self.hit_media_progress_ratio(mx, my).is_some();
        let next_clock_day = self.hit_clock_day(mx, my).map(|(_, _, d)| d);
        let next_clock_drawer = self.hit_clock_drawer(mx, my);
        let chip_hit = if next_btn.is_none()
            && next_action.is_none()
            && next_clock_day.is_none()
            && next_clock_drawer.is_none()
        {
            self.hit_chip(mx, my)
        } else {
            None
        };
        let next_chip = chip_hit.map(|(idx, _)| idx);
        let next_sub = chip_hit.and_then(|(idx, rect)| {
            let id = self.page_ids.get(idx)?;
            chip_sub_zone(id, mx - rect.0, (rect.2 - rect.0).max(1.0), rect.3 - rect.1)
        });
        if had_maximize_focus
            || next_btn != self.hovered_btn
            || next_action != self.hovered_action
            || next_chip != self.hovered_chip
            || next_sub != self.hovered_widget_sub
            || next_media_bar != self.hovered_media_bar
            || next_clock_day != self.clock_hovered_day
            || next_clock_drawer != self.clock_hovered_drawer_target
        {
            self.hovered_btn = next_btn;
            self.hovered_action = next_action;
            self.hovered_chip = next_chip;
            self.hovered_widget_sub = next_sub;
            self.hovered_media_bar = next_media_bar;
            self.clock_hovered_day = next_clock_day;
            self.clock_hovered_drawer_target = next_clock_drawer;
            // Strip: while compact, focus follows the hovered chip for hover-expand and
            // the context menu; once expanded, focus stays locked until clicked.
            if !self.island.expanded
                && let Some(idx) = next_chip
                && let Some(slot) = self
                    .groups
                    .get(self.current_page)
                    .and_then(|g| g.iter().position(|i| *i == idx))
            {
                self.focus_slot = slot;
            }
            self.render_all();
            self.sync_chip_tooltip();
        }
    }

    /// Shows the hovered compact capsule's tooltip (World Clock city and offset) below it.
    pub(crate) fn sync_chip_tooltip(&mut self) {
        let wanted = self
            .hovered_chip
            .filter(|_| !self.island.expanded && self.pointer_inside && !is_modal_flyout_active())
            .and_then(|idx| {
                let id = self.page_ids.get(idx)?;
                let WidgetChipSpec::IslandProductivity(chip) = self.island_chip_spec(id) else {
                    return None;
                };
                let text = chip.tooltip()?.to_owned();
                let header = self.header_layout();
                let (_, rect) = self
                    .group_chip_rects(self.current_page, &header)
                    .into_iter()
                    .find(|(index, _)| *index == idx)?;
                Some((text, rect))
            });
        let Some((text, rect)) = wanted else {
            if let Some(tooltip) = self.chip_tooltip.as_mut() {
                tooltip.hide();
            }
            return;
        };
        let Some((window_x, window_y, _, _)) = self.window_bounds else {
            return;
        };
        let dpi = self.dpi();
        let (origin_x, origin_y) = self.origin_dips();
        let center_x = window_x + (((rect.0 + rect.2) * 0.5 + origin_x) * dpi).round() as i32;
        let top = window_y + ((self.height_dips() + origin_y + 6.0) * dpi).round() as i32;
        if self.chip_tooltip.is_none() {
            self.chip_tooltip = super::super::tooltip::ChipTooltip::create(self.hwnd);
        }
        if let Some(tooltip) = self.chip_tooltip.as_mut() {
            tooltip.show(&text, center_x, top);
        }
    }

    pub(crate) fn handle_mouse_leave(&mut self) {
        if let Some(ref mut glass) = self.spatial_glass {
            glass.clear_pointer();
        }
        self.tracking_mouse = false;
        if self.pointer_inside {
            self.pointer_inside = false;
            // SAFETY: `self.hwnd` is this island's live window.
            unsafe {
                KillTimer(self.hwnd as HWND, TIMER_HOVER_EXPAND);
            }
            self.hovered_overlay_btn = None;
            self.chrome_key.clear();
            self.overlay_key.clear();
            if self.hovered_media_bar {
                self.hovered_media_bar = false;
            }
            self.render_all();
            self.update_waveform_timer();
            self.arm_auto_close();
        }
        if self.hovered_btn.is_some()
            || self.hovered_chip.is_some()
            || self.hovered_action.is_some()
            || self.hovered_media_bar
            || self.clock_hovered_day.is_some()
            || self.clock_hovered_drawer_target.is_some()
        {
            self.hovered_btn = None;
            self.hovered_chip = None;
            self.hovered_widget_sub = None;
            self.hovered_action = None;
            self.hovered_media_bar = false;
            self.clock_hovered_day = None;
            self.clock_hovered_drawer_target = None;
            self.render_all();
        }
        self.sync_chip_tooltip();
        if self.settings.dynamic_island_auto_hide {
            self.refresh_visibility();
        }
        self.retune_visibility_timer();
    }

    pub(crate) fn handle_lbutton_down(&mut self, mx_px: f32, my_px: f32) {
        if std::mem::take(&mut self.maximize_keyboard_focus) {
            self.chrome_key.clear();
        }
        let (mx, my) = self.to_local_dips(mx_px, my_px);
        if let Some(ref mut glass) = self.spatial_glass {
            glass.set_pointer(mx_px, my_px);
        }
        self.pointer_down = true;
        unsafe {
            SetCapture(self.hwnd as HWND);
        }
        match self.current_presentation() {
            Presentation::Overlay => {
                self.pressed_overlay_btn = self.hit_overlay_button(mx, my);
                self.drag_start_x = 0.0;
                self.render_all();
                return;
            }
            Presentation::Minimal => {
                self.drag_start_x = 0.0;
                return;
            }
            Presentation::Full => {}
        }
        if let Some(btn) = self.hit_button(mx, my) {
            self.pressed_btn = Some(btn);
            self.drag_start_x = 0.0;
            self.render_all();
            return;
        }
        if let Some(action) = self.hit_action(mx, my) {
            self.pressed_action = Some(action);
            self.drag_start_x = 0.0;
            self.render_all();
            return;
        }
        if let Some(target) = self.hit_clock_drawer(mx, my) {
            self.drag_start_x = 0.0;
            match target {
                ClockDrawerTarget::Close => self.close_clock_notes_drawer(),
                ClockDrawerTarget::Input => {
                    self.set_clock_note_input_focused(true);
                    self.render_all();
                }
                ClockDrawerTarget::Add => self.commit_clock_note(),
                ClockDrawerTarget::DeleteNote(idx) => self.delete_clock_note(idx),
            }
            return;
        }
        if let Some(day) = self.hit_clock_day(mx, my) {
            self.drag_start_x = 0.0;
            self.toggle_clock_selected_day(day);
            return;
        }
        if self.clock_note_input_focused {
            self.set_clock_note_input_focused(false);
            self.render_all();
        }
        if let Some((kind, track)) = self.hit_system_slider(mx, my) {
            self.begin_slider_drag(kind, track, mx);
            return;
        }
        match self.hit_quick_pill(mx, my) {
            Some(QuickPillHit::Opacity(track)) => {
                self.begin_slider_drag(widgets::island_system::SystemSlider::Opacity, track, mx);
                return;
            }
            Some(QuickPillHit::Action(action)) => {
                self.pressed_quick = Some(action);
                self.drag_start_x = 0.0;
                return;
            }
            None => {}
        }
        if let Some(ratio) = self.hit_media_progress_ratio(mx, my) {
            self.drag_start_x = 0.0;
            if self.can_scrub_media() {
                self.media_scrub_ratio = Some(ratio);
                self.hovered_media_bar = true;
                self.render_all();
            }
            return;
        }
        self.drag_start_x = mx_px;
        self.drag_start_page = self.current_page;
        if let Some((idx, _)) = self.hit_chip(mx, my) {
            self.pressed_chip = Some(idx);
            crate::dock::drag_input::arm(self.hwnd);
            self.render_all();
        }
    }

    pub(crate) fn release_owned_capture(&self) {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetCapture;
        // SAFETY: only the surface currently holding thread capture may drop it.
        unsafe {
            if GetCapture() == self.hwnd as HWND {
                ReleaseCapture();
            }
        }
    }

    pub(crate) fn handle_capture_changed(&mut self) {
        crate::dock::drag_input::cancel(self.hwnd);
        if widget_transfer::active()
            && widget_transfer::source().is_some_and(|source| source.hwnd == self.hwnd)
        {
            widget_transfer::cancel();
        }
        let was_dragging = self.is_dragging;
        let was_scrubbing = self.media_scrub_ratio.take().is_some();
        let was_sliding = self.finish_slider_drag(None);
        self.pressed_quick = None;
        let had_pressed = self.pressed_btn.is_some()
            || self.pressed_chip.is_some()
            || self.pressed_action.is_some();
        self.pointer_down = false;
        self.is_dragging = false;
        self.drag_start_x = 0.0;
        self.pressed_btn = None;
        self.pressed_chip = None;
        self.pressed_action = None;
        let had_pressed = had_pressed || self.pressed_overlay_btn.take().is_some();
        if was_dragging {
            self.slide_offset_px = -(self.current_page as f32) * self.viewport_width_px();
            self.chrome_key.clear();
        }
        if was_scrubbing {
            self.hovered_media_bar = false;
        }
        if (was_dragging || was_scrubbing || was_sliding || had_pressed)
            && !is_modal_flyout_active()
        {
            self.render_all();
        }
    }

    pub(crate) fn handle_lbutton_up(&mut self, mx_px: f32, my_px: f32) {
        let transfer_active = widget_transfer::active()
            && widget_transfer::source().is_some_and(|source| source.hwnd == self.hwnd);
        self.pointer_down = false;
        let dpi = self.dpi();
        let (mx, my) = self.to_local_dips(mx_px, my_px);
        if let Some(ref mut glass) = self.spatial_glass {
            glass.set_pointer(mx_px, my_px);
        }

        if transfer_active {
            let dropped = if let Some(point) = crate::dock::drag_input::drop_point().or_else(|| {
                let mut point = POINT::default();
                // SAFETY: GetCursorPos writes the current physical screen point to a local value.
                (unsafe { GetCursorPos(&raw mut point) } != 0).then_some(point)
            }) {
                if let Some(target) = widget_transfer::target_at(point)
                    && target.surface == WidgetTransferSurface::Island
                    && target.hwnd == self.hwnd
                {
                    widget_transfer::set_island_insertion_index(
                        self.island_transfer_insertion_index(point),
                        &self.page_ids,
                    );
                }
                widget_transfer::finish(point)
            } else {
                widget_transfer::cancel();
                None
            };
            crate::dock::drag_input::cancel(self.hwnd);
            let previous_settings = self.settings.clone();
            if let Some(drop) = dropped
                && widget_transfer::apply_drop(&mut self.settings, &self.settings_baseline, &drop)
            {
                if !self.save_and_broadcast() {
                    self.settings = previous_settings;
                    self.render_all();
                }
            } else {
                self.render_all();
            }
            // The transfer session is committed or cancelled above, so the
            // synchronous capture-change callback cannot discard it now.
            self.release_owned_capture();
            self.pressed_chip = None;
            self.drag_start_x = 0.0;
            return;
        }
        self.release_owned_capture();
        match self.current_presentation() {
            Presentation::Overlay => {
                let pressed = self.pressed_overlay_btn.take();
                let hit = self.hit_overlay_button(mx, my);
                match (pressed, hit) {
                    (Some(button), Some(over)) if button == over => {
                        self.dispatch_overlay_button(button);
                    }
                    (None, None) => self.activate_overlay_body(),
                    _ => self.render_all(),
                }
                return;
            }
            Presentation::Minimal => {
                // A click opens the slim capsule to the Full island.
                self.set_revealed(true);
                return;
            }
            Presentation::Full => {}
        }

        if self.finish_slider_drag(Some(mx)) {
            self.drag_start_x = 0.0;
            return;
        }
        if let Some(action) = self.pressed_quick.take() {
            self.drag_start_x = 0.0;
            if self.hit_quick_pill(mx, my) == Some(QuickPillHit::Action(action)) {
                self.dispatch_quick_pill_action(action);
            }
            return;
        }

        if let Some(scrub_ratio) = self.media_scrub_ratio.take() {
            let final_ratio = self.media_progress_ratio_at_x(mx).unwrap_or(scrub_ratio);
            self.hovered_media_bar = self.hit_media_progress_ratio(mx, my).is_some();
            self.drag_start_x = 0.0;
            self.seek_media_to_ratio(final_ratio);
            self.render_all();
            return;
        }

        if self.is_dragging {
            self.is_dragging = false;
            let dx_px = mx_px - self.drag_start_x;
            let threshold = (36.0 * dpi).max(self.viewport_width_px() * 0.18);
            self.drag_start_x = 0.0;
            self.pressed_chip = None;
            let target = if dx_px <= -threshold {
                (self.drag_start_page + 1).min(self.groups.len().saturating_sub(1))
            } else if dx_px >= threshold {
                self.drag_start_page.saturating_sub(1)
            } else {
                self.drag_start_page
            };
            self.set_current_page(target, true);
            return;
        }
        self.drag_start_x = 0.0;

        if let Some(btn) = self.pressed_btn.take() {
            self.render_all();
            if self.hit_button(mx, my) == Some(btn) {
                self.activate_island_button(btn);
            }
            return;
        }

        if let Some(action) = self.pressed_action.take() {
            self.render_all();
            if self.hit_action(mx, my) == Some(action) {
                self.dispatch_detail_button(action);
            }
            return;
        }

        // Unified detail cards (Media/Clock/Weather/Prayer) draw their own
        // header and hide the compact chip, so `hit_chip` is disabled while
        // expanded and re-clicking the widget could never collapse. Treat a
        // click on the detail header's chip band as clicking the chip again:
        // collapse back to compact (buttons/scrub already handled above).
        if self.unified_detail_expanded() {
            let header = self.header_layout();
            let in_chip_band = my >= header.chip_top
                && my <= header.chip_top + header.chip_h
                && mx >= header.content_left
                && mx <= header.content_right;
            if in_chip_band {
                self.set_expanded(false);
                return;
            }
        }

        if self.page_ids.is_empty() {
            settings_ui::spawn_settings_window();
            return;
        }

        let Some(pressed) = self.pressed_chip.take() else {
            return;
        };
        self.render_all();
        let Some((idx, (l, t, r, b))) = self.hit_chip(mx, my) else {
            return;
        };
        if idx != pressed {
            return;
        }
        let Some(wid) = self.page_ids.get(idx).cloned() else {
            return;
        };
        // System & Controls capsules have no inline sub-controls besides the
        // Quick Settings ones handled on press; a click opens their card.
        if widgets::island_system::is_system_widget(registry::canonical_widget_id(&wid)) {
            self.expand_or_toggle_chip(idx);
            return;
        }
        if self.preview_mode {
            // Preview Studio uses synthetic fixtures; never invoke real media,
            // SMTC session switches, or capture/OS actions from sample chips.
            self.expand_or_toggle_chip(idx);
            return;
        }
        let rel_x = mx - l;
        let width = (r - l).max(1.0);
        // N6: the album art switches between SMTC sessions (Spotify, browser, ...).
        if media_album_art_hit(&wid, rel_x, b - t) {
            cycle_media_session_async();
            self.render_all();
            return;
        }
        // Media transport: the Island draws its buttons elsewhere than the Dock chip, so the
        // Dock's offsets in `handle_direct_click` must not pick the command here.
        let is_media = registry::canonical_widget_id(&wid) == "media";
        if is_media {
            let has_media = !self.runtime.get().media_snapshot().title.is_empty();
            if let Some(command) = island_media_chip_command(rel_x, width, b - t, has_media) {
                self.runtime.get().dispatch_media_command(command);
                self.render_all();
                self.update_fast_tick();
                return;
            }
        }
        let on_control = !is_media
            && chip_sub_zone(&wid, rel_x, width, b - t).is_some_and(|zone| {
                // Timers: only the trailing play/pause zone is a control.
                !matches!(
                    registry::canonical_widget_id(&wid),
                    "focus" | "stopwatch" | "countdown"
                ) || zone == 1
            });
        // Clicking the already-expanded slot collapses first, before any
        // direct-click side effect (transport toggles stay reachable via
        // their sub-zones, which set `on_control` above).
        if !on_control && self.island.expanded {
            let same_slot = self
                .groups
                .get(self.current_page)
                .and_then(|group| group.iter().position(|&i| i == idx))
                .is_some_and(|clicked| {
                    clicked
                        == self
                            .focus_slot
                            .min(self.groups[self.current_page].len().saturating_sub(1))
                });
            if same_slot {
                self.set_expanded(false);
                return;
            }
        }
        let outcome =
            self.runtime
                .get()
                .handle_direct_click(&wid, rel_x, width, &mut self.settings);
        match outcome {
            widgets::DirectClickOutcome::SettingsChanged => {
                self.save_and_broadcast();
            }
            widgets::DirectClickOutcome::Handled => {
                // Inline sub-controls (Media transport, Timer play/pause, QuickSettings
                // direct toggles) and explicit app-launch overrides stay inline; clicking
                // a widget chip body expands the Dynamic Island inline instead of popping
                // a separate flyout window.
                self.render_all();
                self.update_fast_tick();
                if island_handled_click_expands(
                    &wid,
                    on_control,
                    widgets::telemetry::chip_click_opens_claude(&wid, &self.settings),
                ) {
                    self.expand_or_toggle_chip(idx);
                }
            }
            widgets::DirectClickOutcome::Failed => {
                self.render_all();
                self.update_fast_tick();
            }
            widgets::DirectClickOutcome::OpenFlyout
            | widgets::DirectClickOutcome::OpenNetworkFlyout(_) => {
                self.expand_or_toggle_chip(idx);
            }
        }
    }

    pub(crate) fn island_transfer_insertion_index(&self, point: POINT) -> usize {
        let Some((window_x, _, _, _)) = self.window_bounds else {
            return self.page_ids.len();
        };
        let dpi = self.dpi();
        let (origin_x, _) = self.origin_dips();
        let mx = ((point.x - window_x) as f32 / dpi) - origin_x;
        let header = self.header_layout();
        let rects = self.group_chip_rects(self.current_page, &header);
        let rtl = opentaskbar_ui::direction::direction().is_rtl();
        rects
            .iter()
            .find(|(_, rect)| {
                let mid = (rect.0 + rect.2) * 0.5;
                if rtl { mx > mid } else { mx < mid }
            })
            .map(|(index, _)| *index)
            .or_else(|| rects.last().map(|(index, _)| index + 1))
            .unwrap_or(self.page_ids.len())
    }

    /// Expands the Dynamic Island inline on the clicked chip, switches the active
    /// inline detail card when clicking another chip in Strip mode, or collapses
    /// when clicking the chip that is already expanded.
    pub(crate) fn expand_or_toggle_chip(&mut self, idx: usize) {
        let Some(group) = self.groups.get(self.current_page) else {
            return;
        };
        let Some(clicked_slot) = group.iter().position(|&i| i == idx) else {
            return;
        };
        let current_slot = self.focus_slot.min(group.len().saturating_sub(1));
        match island_chip_expand_action(self.island.expanded, current_slot, clicked_slot) {
            IslandChipExpandAction::ExpandSlot(slot) => {
                self.focus_slot = slot;
                self.set_expanded(true);
            }
            IslandChipExpandAction::Collapse => {
                self.set_expanded(false);
            }
            IslandChipExpandAction::SwitchSlot(slot) => {
                self.focus_slot = slot;
                self.expanded_focus_id = self.page_ids.get(idx).cloned();
                self.detail_scroll_offset = 0.0;
                self.hovered_action = None;
                self.pressed_action = None;
                self.media_scrub_ratio = None;
                self.hovered_media_bar = false;
                self.detail_key.clear();
                self.chrome_key.clear();
                self.apply_glass_config();
                self.relayout();
                self.position_window();
                self.start_detail_transition((slot as i32 - current_slot as i32).signum());
                if !self.unified_detail_expanded() {
                    self.viewport_node.set_opacity(1.0);
                }
                self.render_all();
                self.update_fast_tick();
            }
        }
    }

    /// Quick action or "open full flyout" button of the expanded detail card.
    pub(crate) fn dispatch_detail_button(&mut self, index: usize) {
        let (Some(spec), Some(page_id)) = (self.detail_spec.clone(), self.detail_page_id.clone())
        else {
            return;
        };
        let index = if let Some(detail) = &spec.productivity {
            let targets = detail.targets();
            if let Some(&target) = targets.get(index) {
                self.dispatch_productivity_target(&page_id, &spec.title, target);
                return;
            }
            // Buttons after the list's own targets are the spec's actions.
            index - targets.len()
        } else {
            index
        };
        let index = if let Some(dev) = &spec.dev {
            let mut links = dev.body.github_links();
            if let Some((_, url)) = links.nth(index) {
                if !self.preview_mode {
                    crate::platform::pins::launch(url.to_owned());
                }
                return;
            }
            index - dev.body.github_links().count()
        } else {
            index
        };
        // Generic cards show at most three actions before the full-flyout button;
        // System & Controls and Pack 7 cards lay out every action.
        let is_pack7 = matches!(
            registry::canonical_widget_id(&page_id),
            "email" | "todo" | "filedrop" | "keyboard" | "screenshot"
        );
        let is_github_columns = matches!(
            spec.dev.as_ref().map(|dev| &dev.body),
            Some(widgets::IslandDevBody::GitHubColumns { .. })
        );
        let action_cap = if self.active_system_card().is_some() || is_pack7 || is_github_columns {
            spec.actions.len()
        } else {
            3
        };
        if let Some(action) = spec.actions.get(index).filter(|_| index < action_cap) {
            if action.id == "open_flyout" {
                self.open_flyout_for(&page_id);
                return;
            }
            if registry::canonical_widget_id(&page_id) == "currency" && action.id == "amount" {
                let value = {
                    let _modal_guard = ModalFlyoutGuard::enter();
                    crate::ui::prompt::ask_name(
                        self.hwnd,
                        self.is_dark,
                        &spec.title,
                        &spec.title,
                        &action.label,
                    )
                    .and_then(|text| widgets::island_quotes::parse_amount(&text))
                };
                if let Some(value) = value {
                    self.runtime.get().converter_amount = value;
                    self.render_all();
                }
                return;
            }
            if registry::canonical_widget_id(&page_id) == "currency" && action.id == "unit" {
                let runtime = self.runtime.get();
                runtime.converter_base = runtime.converter_base.wrapping_add(1);
                self.render_all();
                return;
            }
            if self.dispatch_window_action(&action.id) {
                return;
            }
            if action.id == "open_flyout" {
                self.open_flyout_for(&page_id);
                return;
            }
            if registry::canonical_widget_id(&page_id) == "brightness" && action.id == "toggle_link"
            {
                let next = !self.settings.brightness_unison();
                self.settings.set_brightness_unison(next);
                self.detail_key.clear();
                if self.preview_mode {
                    self.render_all();
                } else {
                    self.save_and_broadcast();
                }
                return;
            }
            let handled = self.runtime.get().handle_island_detail_action(
                &page_id,
                &action.id,
                &self.settings,
            );
            if handled {
                self.runtime.get().tick(&self.settings);
                self.detail_key.clear();
                self.render_all();
                self.update_fast_tick();
            }
        } else if spec.has_full_flyout {
            self.open_flyout_for(if registry::canonical_widget_id(&page_id) == "markets" {
                "stockmarket"
            } else {
                &page_id
            });
        }
    }

    /// A control of an expanded productivity card (notes, clips, Keep Awake).
    fn dispatch_productivity_target(
        &mut self,
        page_id: &str,
        title: &str,
        target: widgets::island_productivity::ProductivityTarget,
    ) {
        use widgets::island_productivity::ProductivityTarget;
        let now = self.runtime.get().now_instant();
        match target {
            ProductivityTarget::OpenNotes => {
                self.open_flyout_for(page_id);
                return;
            }
            ProductivityTarget::AddNote => {
                let typed = {
                    let _modal_guard = ModalFlyoutGuard::enter();
                    crate::ui::prompt::ask_name(
                        self.hwnd,
                        self.is_dark,
                        title,
                        loc::t(loc::Key::StickyNoteNew),
                        "",
                    )
                };
                if let Some(text) = typed {
                    self.runtime.get().add_sticky_note(&text);
                }
            }
            ProductivityTarget::CopyClip(index) => {
                if self.preview_mode {
                    return;
                }
                let Some((entry, content)) = self.runtime.get().island_clip(index) else {
                    return;
                };
                // SAFETY: `self.hwnd` is this dock window, owned by the calling UI thread.
                if unsafe {
                    crate::dock::clipboard_history::write_clipboard_entry(self.hwnd as _, &content)
                } {
                    self.copied_clip = Some((entry, now));
                }
            }
            ProductivityTarget::AwakeToggle => {
                self.runtime.get().awake.toggle(&self.settings, now);
            }
            ProductivityTarget::AwakePreset(minutes) => {
                let keep_display = self.settings.awake_keep_display;
                self.runtime
                    .get()
                    .awake
                    .activate(minutes, keep_display, now);
            }
            ProductivityTarget::AwakeKeepDisplay => {
                self.settings.awake_keep_display = !self.settings.awake_keep_display;
                // Apply the new scope to a running session right away.
                let _ = self.runtime.get().awake.tick(&self.settings, now);
                self.detail_key.clear();
                self.save_and_broadcast();
                return;
            }
        }
        self.runtime.get().tooltip_text = None;
        self.detail_key.clear();
        self.render_all();
        self.update_fast_tick();
    }

    pub(crate) fn handle_rbutton_up(&mut self) {
        // The context menu owns pointer interaction until it closes. Remove
        // the hover tooltip immediately so it cannot remain beside the menu.
        if let Some(tooltip) = self.chip_tooltip.as_mut() {
            tooltip.hide();
        }
        match self.current_presentation() {
            Presentation::Overlay => {
                self.finish_overlay();
                return;
            }
            Presentation::Minimal => {
                self.set_revealed(true);
                return;
            }
            Presentation::Full => {}
        }
        let Some(wid) = self.current_widget_id().map(str::to_owned) else {
            settings_ui::spawn_settings_window();
            return;
        };
        let [reset_label, launcher_sound, display_label, focus_label] = loc::t([
            loc::Key::Reset,
            loc::Key::LauncherSound,
            loc::Key::DisplayOpenSettings,
            loc::Key::FocusMode,
        ]);
        let sound_label = loc::t(loc::Key::RadioSettings.arg(launcher_sound));
        let secondary_label = match registry::canonical_widget_id(&wid) {
            "stopwatch" | "countdown" | "focus" => Some(reset_label),
            "audio" => Some(sound_label.as_str()),
            "brightness" => Some(display_label),
            "quicksettings" => Some(focus_label),
            _ => None,
        };
        let position = self
            .page_ids
            .iter()
            .position(|id| island_widget_matches(id, &wid));
        let can_earlier = position.is_some_and(|pos| pos > 0);
        let can_later = position.is_some_and(|pos| pos + 1 < self.page_ids.len());

        let action = {
            let _modal_guard = ModalFlyoutGuard::enter();
            win32::show_widget_context_menu(
                self.hwnd,
                self.is_dark,
                &wid,
                secondary_label,
                &self.all_monitors,
                Some(self.island.expanded),
                can_earlier,
                can_later,
                &self.settings,
                self.island_menu_anchor(),
                &crate::platform::widget_settings_menu_label(&wid),
            )
        };
        match action {
            WidgetContextAction::ScreenshotInstant => {
                let _ = crate::widgets::widget_screenshot::handle_screenshot_flyout_action(
                    crate::widgets::widget_screenshot::SCREENSHOT_ACTION_INSTANT,
                );
            }
            WidgetContextAction::ScreenshotRecord => {
                let _ = crate::widgets::widget_screenshot::handle_screenshot_flyout_action(
                    crate::widgets::widget_screenshot::SCREENSHOT_ACTION_RECORD,
                );
            }
            WidgetContextAction::ScreenshotSnip => {
                let _ = crate::widgets::widget_screenshot::handle_screenshot_flyout_action(
                    crate::widgets::widget_screenshot::SCREENSHOT_ACTION_SNIP,
                );
            }
            WidgetContextAction::PlaceAllDisplays => {
                crate::dock::dynamic_island::set_widget_context_placement(
                    &mut self.settings,
                    &wid,
                    opentaskbar_core::dynamic_island::WidgetPlacementTarget::All,
                );
                self.save_and_broadcast();
            }
            WidgetContextAction::PlaceOnDisplay(idx) => {
                if let Some(mon) = self.all_monitors.get(idx) {
                    crate::dock::dynamic_island::set_widget_context_placement(
                        &mut self.settings,
                        &wid,
                        opentaskbar_core::dynamic_island::WidgetPlacementTarget::Display(
                            mon.settings_id().to_owned(),
                        ),
                    );
                    self.save_and_broadcast();
                }
            }
            WidgetContextAction::MoveToTaskbar => {
                crate::dock::dynamic_island::set_widget_context_placement(
                    &mut self.settings,
                    &wid,
                    opentaskbar_core::dynamic_island::WidgetPlacementTarget::Disabled,
                );
                self.save_and_broadcast();
            }
            WidgetContextAction::MoveEarlier => self.move_widget_order(&wid, -1),
            WidgetContextAction::MoveLater => self.move_widget_order(&wid, 1),
            WidgetContextAction::ToggleIslandDetails => self.set_expanded(!self.island.expanded),
            WidgetContextAction::ToggleIslandPin => self.toggle_pin(),
            WidgetContextAction::Remove => {
                self.settings.set_widget_enabled(&wid, false);
                self.save_and_broadcast();
            }
            WidgetContextAction::Secondary => {
                let outcome = self
                    .runtime
                    .get()
                    .handle_secondary_click(&wid, &mut self.settings);
                match outcome {
                    Some(widgets::DirectClickOutcome::SettingsChanged) => {
                        self.save_and_broadcast();
                    }
                    Some(_) => {
                        self.render_all();
                        self.update_fast_tick();
                    }
                    None => {}
                }
            }
            WidgetContextAction::OpenSettings => {
                crate::dock::spawn_settings_for_widget(&wid);
            }
            WidgetContextAction::Dock(_) | WidgetContextAction::None => {}
        }
    }

    pub(crate) fn hit_clock_day(&self, mx: f32, my: f32) -> Option<(i32, u32, u32)> {
        if !self.island.expanded
            || self.current_presentation() != Presentation::Full
            || self.current_widget_id().map(registry::canonical_widget_id) != Some("clock")
        {
            return None;
        }
        let clock_layout = self.detail_layout.as_ref()?.clock.as_ref()?;
        let (year, month, grid) = self.clock_calendar?;
        let day = hit_clock_calendar_day(
            clock_layout.cal_grid,
            grid,
            opentaskbar_ui::direction::direction().is_rtl(),
            mx,
            my,
        )?;
        Some((year, month, day))
    }

    pub(crate) fn hit_clock_drawer(&self, mx: f32, my: f32) -> Option<ClockDrawerTarget> {
        if !self.island.expanded
            || self.current_presentation() != Presentation::Full
            || self.current_widget_id().map(registry::canonical_widget_id) != Some("clock")
        {
            return None;
        }
        let drawer = self
            .detail_layout
            .as_ref()?
            .clock
            .as_ref()?
            .notes_drawer
            .as_ref()?;
        if rect_contains(drawer.close_btn, mx, my) {
            return Some(ClockDrawerTarget::Close);
        }
        if rect_contains(drawer.add_btn, mx, my) {
            return Some(ClockDrawerTarget::Add);
        }
        if rect_contains(drawer.input_rect, mx, my) {
            return Some(ClockDrawerTarget::Input);
        }
        for (idx, &(_, del_rect)) in drawer.note_chips.iter().enumerate() {
            if rect_contains(del_rect, mx, my) {
                return Some(ClockDrawerTarget::DeleteNote(idx));
            }
        }
        None
    }

    pub(crate) fn set_clock_note_input_focused(&mut self, focused: bool) {
        if self.clock_note_input_focused == focused {
            return;
        }
        self.clock_note_input_focused = focused;
        let hwnd = self.hwnd as HWND;
        // SAFETY: `self.hwnd` is this island's live window on the UI thread.
        unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            let next_ex = if focused {
                ex & !WS_EX_NOACTIVATE
            } else {
                ex | WS_EX_NOACTIVATE
            };
            if next_ex != ex {
                set_window_long_ptr(hwnd, GWL_EXSTYLE, next_ex as isize);
            }
            if focused {
                let _ = SetForegroundWindow(hwnd);
                let _ = SetFocus(hwnd);
            }
        }
    }

    pub(crate) fn toggle_clock_selected_day(&mut self, day: (i32, u32, u32)) {
        if self.clock_selected_day == Some(day) {
            self.close_clock_notes_drawer();
            return;
        }
        self.clock_selected_day = Some(day);
        self.clock_note_draft.clear();
        self.set_clock_note_input_focused(true);
        self.position_window();
        self.apply_glass_config();
        self.chrome_key.clear();
        self.detail_key.clear();
        self.render_all();
    }

    pub(crate) fn close_clock_notes_drawer(&mut self) {
        let was_open = self.clock_selected_day.take().is_some();
        self.clock_note_draft.clear();
        self.clock_hovered_drawer_target = None;
        self.clock_note_ids.clear();
        self.set_clock_note_input_focused(false);
        if was_open {
            self.position_window();
            self.apply_glass_config();
            self.chrome_key.clear();
            self.detail_key.clear();
            self.render_all();
            self.arm_auto_close();
        }
    }

    pub(crate) fn handle_char(&mut self, code_unit: u32) {
        if !self.clock_note_input_focused || self.clock_selected_day.is_none() {
            return;
        }
        let Some(ch) = PENDING_NOTE_SURROGATE.with(|pending| {
            let mut high = pending.get();
            let decoded = decode_wm_char(&mut high, code_unit);
            pending.set(high);
            decoded
        }) else {
            return;
        };
        if ch.is_control() || self.clock_note_draft.chars().count() >= CLOCK_NOTE_MAX_CHARS {
            return;
        }
        self.clock_note_draft.push(ch);
        self.render_all();
    }

    pub(crate) fn commit_clock_note(&mut self) {
        let Some(day) = self.clock_selected_day else {
            return;
        };
        let text = self.clock_note_draft.trim().to_owned();
        if text.is_empty() {
            return;
        }
        if let Ok(save_res) = self.runtime.get().reminders.add_note(day, &text) {
            if let Err(err) = save_res {
                opentaskbar_core::log::warn(format!(
                    "Could not persist Dynamic Island calendar note: {err}"
                ));
            }
            self.clock_note_draft.clear();
            self.detail_key.clear();
            self.render_all();
        }
    }

    pub(crate) fn delete_clock_note(&mut self, idx: usize) {
        let Some(&id) = self.clock_note_ids.get(idx) else {
            return;
        };
        if let Err(err) = self.runtime.get().reminders.remove(id) {
            opentaskbar_core::log::warn(format!(
                "Could not remove Dynamic Island calendar note: {err}"
            ));
        }
        self.detail_key.clear();
        self.render_all();
    }

    /// Middle-click quick action on a Dynamic Island chip (e.g. output mute on Audio,
    /// play/pause on Media, manual refresh on Weather/Prayer).
    pub(crate) fn handle_mbutton_up(&mut self, x_px: f32, y_px: f32) {
        if self.current_presentation() != Presentation::Full {
            return;
        }
        let (mx, my) = self.to_local_dips(x_px, y_px);
        let target_wid = self
            .hit_chip(mx, my)
            .and_then(|(idx, _)| self.page_ids.get(idx).cloned())
            .or_else(|| self.current_widget_id().map(str::to_owned));
        let Some(wid) = target_wid else {
            return;
        };
        if self.runtime.get().handle_middle_click(&wid, &self.settings) {
            self.render_all();
            self.sync_media_ambient();
            self.update_fast_tick();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::media_progress_ratio_px;
    use crate::widgets::media_ext::island_slider_thumb_radius;

    #[test]
    fn media_thumb_inset_maps_bar_ends_exactly_at_150_percent_dpi() {
        let dpi = 1.5;
        let radius = island_slider_thumb_radius(0.0);
        let width_px = 300.0;
        assert_eq!(media_progress_ratio_px(0.0, width_px, radius, dpi), 0.0);
        assert_eq!(
            media_progress_ratio_px(width_px, width_px, radius, dpi),
            1.0
        );
        // Out-of-range and degenerate inputs stay clamped/finite.
        assert_eq!(
            media_progress_ratio_px(width_px + 50.0, width_px, radius, dpi),
            1.0
        );
        assert_eq!(media_progress_ratio_px(-20.0, width_px, radius, dpi), 0.0);
        assert_eq!(media_progress_ratio_px(0.0, width_px, radius, 1.0), 0.0);
        assert_eq!(media_progress_ratio_px(0.0, 1.0, radius, dpi), 0.0);
        // An invalid DPI degrades to identity instead of an infinite inset.
        assert_eq!(
            media_progress_ratio_px(width_px, width_px, radius, 0.0),
            1.0
        );
        assert_eq!(
            media_progress_ratio_px(width_px, width_px, radius, f32::NAN),
            1.0
        );
    }
}
