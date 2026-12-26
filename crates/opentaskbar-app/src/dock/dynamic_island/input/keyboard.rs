#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_untyped)]
use crate::dock::dynamic_island::*;
use crate::dock::{hiword_i16, loword_i16};

pub(crate) fn clock_day_key(day: u32, days: u32, key: u16, rtl: bool) -> Option<u32> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_DOWN, VK_UP};
    if !(1..=days).contains(&day) {
        return None;
    }
    let next = match key {
        VK_LEFT if rtl => day.saturating_add(1),
        VK_RIGHT if !rtl => day.saturating_add(1),
        VK_LEFT | VK_RIGHT => day.saturating_sub(1),
        VK_UP => day.saturating_sub(7),
        VK_DOWN => day.saturating_add(7),
        VK_HOME => 1,
        VK_END => days,
        _ => return None,
    };
    Some(next.clamp(1, days))
}

/// The header control follows the detail controls in keyboard traversal.
fn cycle_expanded_focus(
    detail: Option<usize>,
    maximize: bool,
    count: usize,
    backwards: bool,
) -> (Option<usize>, bool) {
    let current = if maximize { Some(count) } else { detail };
    let next = island_key_cycle_index(current, count + 1, backwards);
    (next.filter(|&index| index < count), next == Some(count))
}

impl DynamicIslandWindow {
    pub(crate) fn move_widget_order(&mut self, wid: &str, offset: i32) {
        let moved = policy::move_widget(&self.page_ids, wid, offset);
        if moved == self.page_ids {
            return;
        }
        self.settings
            .dynamic_island_widget_orders
            .insert(self.monitor.settings_id().to_owned(), moved);
        self.save_and_broadcast();
    }

    /// Island-local keys: `Ctrl+1..9` jump to a page, `Ctrl+Left/Right` cycle pages,
    /// `Ctrl+P` toggles the pin, `Esc` dismisses an overlay / collapses / unpins / closes,
    /// `Tab`/`Shift+Tab` traverses actions/slots, `Enter`/`Space` activates or expands,
    /// `Home`/`End` jumps to first/last page, and plain `Left/Right` pages.
    ///
    /// Announces the mirrored accessible element whenever a key changes the page,
    /// the expanded state or the pin, so a screen reader follows keyboard use of
    /// the no-activate island.
    pub(crate) fn handle_key(&mut self, vk: u16) {
        let page = self.current_page;
        let view_mode = self.view_mode();
        let pinned = self.pinned;
        let overlay_button = self.hovered_action;
        let maximize_focus = self.maximize_keyboard_focus;
        let input_focused = self.clock_note_input_focused;
        self.handle_key_inner(vk);
        if self.maximize_keyboard_focus && !maximize_focus {
            self.accessible.announce_focus(
                self.hwnd as HWND,
                AccessibleTarget::Header(IslandButton::Maximize),
            );
        }
        if self.current_page != page
            && let Ok(page) = u8::try_from(self.current_page)
        {
            self.accessible.announce_focus(
                self.hwnd as HWND,
                AccessibleTarget::Header(IslandButton::Dot(page)),
            );
        }
        if self.view_mode() != view_mode {
            let button = if (view_mode == IslandViewMode::Maximized
                || self.view_mode() == IslandViewMode::Maximized)
                && self.header_layout().maximize.is_some()
            {
                IslandButton::Maximize
            } else {
                IslandButton::Expand
            };
            self.accessible
                .announce_focus(self.hwnd as HWND, AccessibleTarget::Header(button));
        }
        if self.pinned != pinned {
            self.accessible.announce_focus(
                self.hwnd as HWND,
                AccessibleTarget::Header(IslandButton::Pin),
            );
        }
        if self.hovered_action != overlay_button
            && let Some(button) = self.hovered_overlay_button()
        {
            self.accessible
                .announce_focus(self.hwnd as HWND, AccessibleTarget::Overlay(button));
        }
        if self.island.expanded
            && self.current_presentation() == Presentation::Full
            && self.hovered_action != overlay_button
            && let Some(kind) = self.focused_system_slider()
        {
            self.accessible
                .announce_focus(self.hwnd as HWND, AccessibleTarget::Slider(kind));
        }
        if self.hovered_action != overlay_button && self.focused_media_seek().is_some() {
            self.accessible
                .announce_focus(self.hwnd as HWND, AccessibleTarget::MediaSeek);
        }
        if self.hovered_action != overlay_button
            && let Some((year, month, day)) = self.focused_clock_day()
        {
            self.accessible.announce_focus(
                self.hwnd as HWND,
                AccessibleTarget::ClockDay(year, month, day),
            );
        }
        let drawer_focus = if self.clock_note_input_focused && !input_focused {
            self.clock_selected_day
                .map(|day| AccessibleTarget::ClockDrawer(day, AccessibleClockAction::Input))
        } else if self.hovered_action != overlay_button {
            self.focused_clock_drawer_accessible()
        } else {
            None
        };
        if let Some(target) = drawer_focus {
            self.accessible.announce_focus(self.hwnd as HWND, target);
        }
        if self.island.expanded
            && self.current_presentation() == Presentation::Full
            && self.hovered_action != overlay_button
            && let Some(index) = self.hovered_action
            && self
                .detail_layout
                .as_ref()
                .is_some_and(|layout| index < layout.buttons.len())
        {
            self.accessible
                .announce_focus(self.hwnd as HWND, AccessibleTarget::Detail(index));
        }
    }

    fn handle_key_inner(&mut self, vk: u16) {
        if self.clock_note_input_focused {
            if vk == VK_ESCAPE {
                self.close_clock_notes_drawer();
            } else if vk == VK_TAB {
                self.set_clock_note_input_focused(false);
                if let Some(start) = self.clock_drawer_start() {
                    // SAFETY: plain key state query on the UI thread.
                    let shift = unsafe { GetKeyState(i32::from(VK_SHIFT)) } < 0;
                    self.hovered_action = Some(start + if shift { 0 } else { 2 });
                }
                self.render_all();
            } else if vk == VK_RETURN {
                self.commit_clock_note();
            } else if vk == VK_BACK && self.clock_note_draft.pop().is_some() {
                self.render_all();
            }
            return;
        }
        if vk == VK_ESCAPE {
            self.handle_escape();
            return;
        }
        // SAFETY: plain key state queries.
        let ctrl = unsafe { GetKeyState(i32::from(VK_CONTROL)) } < 0;
        let shift = unsafe { GetKeyState(i32::from(VK_SHIFT)) } < 0;
        if ctrl {
            if self.current_presentation() == Presentation::Overlay {
                return;
            }
            if let Some(page) = ctrl_digit_page(vk) {
                if page < self.groups.len() && page != self.current_page {
                    self.set_current_page(page, true);
                }
            } else if vk == VK_LEFT || vk == VK_RIGHT {
                let delta = if vk == VK_LEFT { -1 } else { 1 };
                let target = cycle_page_index(self.current_page, self.groups.len(), delta);
                if target != self.current_page {
                    self.set_current_page(target, true);
                }
            } else if vk == u16::from(b'P') {
                self.toggle_pin();
            } else if vk == u16::from(b'M') && has_expandable_content(self.current_widget_id()) {
                let maximize = self.view_mode() != IslandViewMode::Maximized;
                self.set_maximized(maximize);
            }
            return;
        }
        if self.current_presentation() == Presentation::Full
            && (self.adjust_focused_system_slider(vk)
                || self.adjust_focused_media_seek(vk)
                || self.adjust_focused_clock_day(vk))
        {
            return;
        }
        match self.current_presentation() {
            Presentation::Minimal => {
                if vk == VK_RETURN || vk == VK_SPACE {
                    self.set_revealed(true);
                }
            }
            Presentation::Overlay => {
                if vk == VK_TAB {
                    let count = self.overlay_button_count();
                    self.hovered_action = island_key_cycle_index(self.hovered_action, count, shift);
                    self.hovered_overlay_btn = self.hovered_overlay_button();
                    self.render_all();
                } else if vk == VK_RETURN || vk == VK_SPACE {
                    if let Some(btn) = self.hovered_overlay_button() {
                        self.dispatch_overlay_button(btn);
                    } else {
                        self.activate_overlay_body();
                    }
                }
            }
            Presentation::Full => {
                use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_DOWN, VK_UP};
                if self.island.expanded
                    && matches!(vk, VK_DOWN | VK_UP)
                    && let Some((_, max_scroll)) = self
                        .detail_layout
                        .as_ref()
                        .and_then(|layout| layout.quote_viewport)
                {
                    let step = if vk == VK_DOWN { 48.0 } else { -48.0 };
                    self.detail_scroll_offset =
                        island_detail_scroll_offset(self.detail_scroll_offset, max_scroll, step);
                    self.render_all();
                } else if vk == VK_LEFT {
                    self.move_page(-1);
                } else if vk == VK_RIGHT {
                    self.move_page(1);
                } else if vk == VK_HOME && !self.groups.is_empty() && self.current_page != 0 {
                    self.set_current_page(0, true);
                } else if vk == VK_END && self.groups.len() > 1 {
                    let last = self.groups.len() - 1;
                    if self.current_page != last {
                        self.set_current_page(last, true);
                    }
                } else if vk == VK_TAB {
                    let detail_btn_count = self.detail_layout.as_ref().map_or(0, |layout| {
                        layout.buttons.len()
                            + layout
                                .system
                                .as_ref()
                                .map_or(0, |system| system.sliders.len())
                    });
                    let detail_btn_count = detail_btn_count
                        + usize::from(self.media_seek_value().is_some())
                        + self
                            .clock_calendar
                            .map_or(0, |(_, _, grid)| grid.days_in_month as usize)
                        + self.clock_drawer_control_count();
                    if self.island.expanded && self.header_layout().maximize.is_some() {
                        (self.hovered_action, self.maximize_keyboard_focus) = cycle_expanded_focus(
                            self.hovered_action,
                            self.maximize_keyboard_focus,
                            detail_btn_count,
                            shift,
                        );
                        self.render_all();
                    } else if self.island.expanded && detail_btn_count > 0 {
                        self.hovered_action =
                            island_key_cycle_index(self.hovered_action, detail_btn_count, shift);
                        self.render_all();
                    } else if let Some(group) = self.groups.get(self.current_page)
                        && group.len() > 1
                    {
                        if let Some(next_slot) =
                            island_key_cycle_index(Some(self.focus_slot), group.len(), shift)
                        {
                            self.focus_slot = next_slot;
                            self.detail_key.clear();
                            self.render_all();
                        }
                    } else if self.groups.len() > 1 {
                        self.move_page(if shift { -1 } else { 1 });
                    }
                } else if vk == VK_RETURN || vk == VK_SPACE {
                    if self.maximize_keyboard_focus && self.header_layout().maximize.is_some() {
                        self.activate_island_button(IslandButton::Maximize);
                        return;
                    }
                    if let Some(target) = self.focused_clock_drawer() {
                        match target {
                            ClockDrawerTarget::Close => self.close_clock_notes_drawer(),
                            ClockDrawerTarget::Input => {
                                self.set_clock_note_input_focused(true);
                                self.render_all();
                            }
                            ClockDrawerTarget::Add => self.commit_clock_note(),
                            ClockDrawerTarget::DeleteNote(index) => {
                                if let Some(start) = self.clock_drawer_start() {
                                    self.hovered_action = Some(start + 2);
                                }
                                self.delete_clock_note(index);
                            }
                        }
                        return;
                    }
                    if let Some(day) = self.focused_clock_day() {
                        self.toggle_clock_selected_day(day);
                        return;
                    }
                    if self.focused_system_slider().is_some() || self.focused_media_seek().is_some()
                    {
                        return;
                    }
                    let detail_btn_count = self
                        .detail_layout
                        .as_ref()
                        .map_or(0, |layout| layout.buttons.len());
                    if self.island.expanded
                        && let Some(action) = self.hovered_action
                        && action < detail_btn_count
                    {
                        self.dispatch_detail_button(action);
                    } else if has_expandable_content(self.page_ids.first().map(String::as_str)) {
                        let expanded = self.island.expanded;
                        self.set_expanded(!expanded);
                    }
                }
            }
        }
    }

    pub(crate) fn focused_clock_day(&self) -> Option<(i32, u32, u32)> {
        if !self.island.expanded || self.current_presentation() != Presentation::Full {
            return None;
        }
        let (year, month, grid) = self.clock_calendar?;
        let first = self.detail_layout.as_ref()?.buttons.len();
        let index = self.hovered_action?.checked_sub(first)?;
        let day = u32::try_from(index).ok()?.checked_add(1)?;
        (day <= grid.days_in_month).then_some((year, month, day))
    }

    fn clock_drawer_start(&self) -> Option<usize> {
        if !self.island.expanded || self.current_presentation() != Presentation::Full {
            return None;
        }
        self.clock_selected_day?;
        let (_, _, grid) = self.clock_calendar?;
        let layout = self.detail_layout.as_ref()?;
        layout.clock.as_ref()?.notes_drawer.as_ref()?;
        Some(layout.buttons.len() + grid.days_in_month as usize)
    }

    fn clock_drawer_control_count(&self) -> usize {
        if self.clock_drawer_start().is_none() {
            return 0;
        }
        let visible = self
            .detail_layout
            .as_ref()
            .and_then(|layout| layout.clock.as_ref())
            .and_then(|clock| clock.notes_drawer.as_ref())
            .map_or(0, |drawer| {
                drawer.note_chips.len().min(self.clock_note_ids.len())
            });
        3 + visible
    }

    pub(crate) fn focused_clock_drawer(&self) -> Option<ClockDrawerTarget> {
        let index = self
            .hovered_action?
            .checked_sub(self.clock_drawer_start()?)?;
        if index >= self.clock_drawer_control_count() {
            return None;
        }
        Some(match index {
            0 => ClockDrawerTarget::Close,
            1 => ClockDrawerTarget::Input,
            2 => ClockDrawerTarget::Add,
            _ => ClockDrawerTarget::DeleteNote(index - 3),
        })
    }

    fn focused_clock_drawer_accessible(&self) -> Option<AccessibleTarget> {
        let day = self.clock_selected_day?;
        let action = match self.focused_clock_drawer()? {
            ClockDrawerTarget::Close => AccessibleClockAction::Close,
            ClockDrawerTarget::Input => AccessibleClockAction::Input,
            ClockDrawerTarget::Add => AccessibleClockAction::Add,
            ClockDrawerTarget::DeleteNote(index) => {
                AccessibleClockAction::Delete(*self.clock_note_ids.get(index)?)
            }
        };
        Some(AccessibleTarget::ClockDrawer(day, action))
    }

    fn adjust_focused_clock_day(&mut self, key: u16) -> bool {
        let Some((_, _, day)) = self.focused_clock_day() else {
            return false;
        };
        let Some((_, _, grid)) = self.clock_calendar else {
            return false;
        };
        let Some(next) = clock_day_key(
            day,
            grid.days_in_month,
            key,
            opentaskbar_ui::direction::direction().is_rtl(),
        ) else {
            return false;
        };
        if next != day
            && let Some(layout) = self.detail_layout.as_ref()
        {
            self.hovered_action = Some(layout.buttons.len() + (next - 1) as usize);
            self.render_all();
        }
        true
    }

    fn focused_media_seek(&mut self) -> Option<u8> {
        let layout = self.detail_layout.as_ref()?;
        layout.media.as_ref()?;
        if self.hovered_action != Some(layout.buttons.len()) {
            return None;
        }
        self.media_seek_value()
    }

    fn adjust_focused_media_seek(&mut self, key: u16) -> bool {
        let Some(current) = self.focused_media_seek() else {
            return false;
        };
        let rtl = opentaskbar_ui::direction::direction().is_rtl();
        let Some(next) = super::system::slider_key_percent(current, key, rtl) else {
            return false;
        };
        if next != current {
            self.seek_media_to_ratio(f32::from(next) / 100.0);
            self.render_all();
        }
        true
    }

    pub(crate) fn overlay_button_count(&self) -> usize {
        let Some(overlay) = self.active_overlay.as_deref() else {
            return 0;
        };
        island_overlay_layout(overlay.kind(), overlay.has_progress(), self.width_dips)
            .buttons
            .len()
    }

    pub(crate) fn hovered_overlay_button(&self) -> Option<IslandOverlayButton> {
        let idx = self.hovered_action?;
        let overlay = self.active_overlay.as_deref()?;
        island_overlay_layout(overlay.kind(), overlay.has_progress(), self.width_dips)
            .buttons
            .get(idx)
            .map(|(btn, _)| *btn)
    }

    pub(crate) fn handle_escape(&mut self) {
        if crate::dock::widget_transfer::active()
            && crate::dock::widget_transfer::source().is_some_and(|source| source.hwnd == self.hwnd)
        {
            crate::dock::widget_transfer::cancel();
            crate::dock::drag_input::cancel(self.hwnd);
            self.handle_capture_changed();
            // `handle_capture_changed` clears the visual press state. Release
            // the native capture after the state is safe to re-enter.
            self.release_owned_capture();
            self.render_all();
            return;
        }
        if self.active_overlay.is_some() {
            self.finish_overlay();
            return;
        }
        if self.clock_selected_day.is_some() {
            self.close_clock_notes_drawer();
            return;
        }
        if self.view_mode() == IslandViewMode::Maximized {
            self.set_maximized(false);
            return;
        }
        // Escape collapses the in-place details panel (shared state machine).
        if self.island.pre_process_input(IslandInput::Escape) == InputDisposition::Consumed {
            self.restore_expanded_focus();
            self.hovered_action = None;
            self.pressed_action = None;
            self.media_scrub_ratio = None;
            self.hovered_media_bar = false;
            self.apply_glass_config();
            self.relayout();
            self.position_window();
            self.render_all();
            self.update_fast_tick();
            return;
        }
        if self.pinned {
            self.toggle_pin();
        } else if self.revealed {
            self.set_revealed(false);
        }
    }

    pub(crate) fn destroy(mut self) {
        crate::dock::unregister_island_wheel_hwnd(self.hwnd);
        crate::dock::widget_transfer::unregister_surface(self.hwnd);
        crate::dock::drag_input::cancel(self.hwnd);
        unsafe {
            KillTimer(self.hwnd as HWND, TIMER_VISIBILITY);
            for id in PAUSABLE_TIMERS {
                KillTimer(self.hwnd as HWND, id);
            }
            set_window_long_ptr(self.hwnd as HWND, GWLP_USERDATA, 0);
        }
        // With USERDATA cleared, child teardown notifications can no longer
        // re-enter the island window procedure with a borrowed state.
        self.accessible.clear();
        // Release the glass host and the DirectComposition target before the
        // HWND they are bound to. DWM can keep a destroyed window's target
        // association long enough that the next island on a recycled handle
        // fails `CreateTargetForHwnd` with WINDOW_ALREADY_COMPOSED.
        self.spatial_glass = None;
        self.dcomp.detach_target();
        unsafe {
            DestroyWindow(self.hwnd as HWND);
        }
    }
}

pub fn register_island_class() {
    let class_name = wide("OpenTaskBarDynamicIsland");
    let hinstance = unsafe { GetModuleHandleW(std::ptr::null()) };
    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(island_wnd_proc),
        hInstance: hinstance,
        hCursor: unsafe { LoadCursorW(std::ptr::null_mut(), IDC_ARROW) },
        lpszClassName: class_name.as_ptr(),
        ..unsafe { std::mem::zeroed() }
    };
    unsafe {
        RegisterClassExW(&wc);
    }
}

pub unsafe extern "system" fn island_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let Some(_wnd_guard) = IslandWndProcGuard::try_enter() else {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    };
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut DynamicIslandWindow;
    if ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let state = unsafe { &mut *ptr };
    match msg {
        crate::dock::drag_input::DRAG_ABORT => {
            if wparam == crate::dock::drag_input::generation() {
                state.handle_capture_changed();
                state.release_owned_capture();
            }
            0
        }
        crate::dock::drag_input::DRAG_TARGET => {
            let Some(point) = crate::dock::widget_transfer::target_point(hwnd as usize, wparam)
            else {
                return 0;
            };
            if crate::dock::widget_transfer::target().is_some_and(|target| {
                target.surface == crate::dock::widget_transfer::WidgetTransferSurface::Island
                    && target.hwnd == hwnd as usize
            }) {
                crate::dock::widget_transfer::set_island_insertion_index(
                    state.island_transfer_insertion_index(point),
                    &state.page_ids,
                );
            }
            state.render_all();
            0
        }
        crate::dock::drag_input::DRAG_MOVE
        | crate::dock::drag_input::DRAG_UP
        | crate::dock::drag_input::DRAG_COMMIT => {
            let transfer_active = crate::dock::widget_transfer::active()
                && crate::dock::widget_transfer::source()
                    .is_some_and(|source| source.hwnd == hwnd as usize);
            // A chip press arms the hook before the movement threshold is
            // crossed. Preserve the ordinary click/swipe release when no
            // cross-surface session was started; only movement requires an
            // active transfer source on this HWND.
            if msg == crate::dock::drag_input::DRAG_MOVE && !transfer_active && !state.pointer_down
            {
                // A target notification is visual-only. It is also used once
                // after finish/cancel to restore the target island's opacity.
                state.render_all();
                return 0;
            }
            if msg != crate::dock::drag_input::DRAG_MOVE && !transfer_active && !state.pointer_down
            {
                return 0;
            }
            let point = if msg == crate::dock::drag_input::DRAG_MOVE {
                crate::dock::drag_input::take_move(hwnd as usize, wparam)
            } else {
                crate::dock::drag_input::take_up(hwnd as usize, wparam, lparam)
            };
            if let Some(point) = point {
                let mut local = point;
                // SAFETY: the message targets this live island HWND and the
                // point is a physical screen coordinate from the mouse hook.
                if unsafe { ScreenToClient(hwnd, &raw mut local) } != 0 {
                    let mx = local.x as f32;
                    let my = local.y as f32;
                    if msg != crate::dock::drag_input::DRAG_MOVE {
                        crate::dock::drag_input::with_drop_point(point, || {
                            if msg == crate::dock::drag_input::DRAG_UP {
                                state.handle_mouse_move(mx, my);
                            }
                            if msg == crate::dock::drag_input::DRAG_UP
                                && crate::dock::drag_input::defer_cross_surface_drop(
                                    hwnd as usize,
                                    point,
                                )
                            {
                                return;
                            }
                            state.handle_lbutton_up(mx, my);
                            crate::dock::drag_input::cancel(hwnd as usize);
                        });
                    } else {
                        state.handle_mouse_move(mx, my);
                    }
                } else if msg != crate::dock::drag_input::DRAG_MOVE {
                    state.handle_capture_changed();
                }
            }
            0
        }
        WM_MOUSEACTIVATE => {
            let result = if state.clock_selected_day.is_some()
                && (state.clock_note_input_focused
                    || state.clock_hovered_drawer_target == Some(ClockDrawerTarget::Input)
                    || state.clock_hovered_day.is_some())
            {
                MA_ACTIVATE as isize
            } else {
                MA_NOACTIVATE as isize
            };
            crate::dock::input_trace::mouse_activate("island", hwnd, result);
            result
        }
        WM_NCHITTEST => {
            if state.input_passthrough || state.target_hidden {
                return HTTRANSPARENT as LRESULT;
            }
            if win32::is_screen_capture_overlay_active(&state.monitor) {
                state.set_input_passthrough(true);
                return HTTRANSPARENT as LRESULT;
            }
            // Only the visible capsule takes input. The HWND also covers the
            // Floating shadow margin and, while auto-hiding, the strip the
            // content already slid out of; claiming those would swallow clicks
            // meant for the app underneath.
            let x = loword_i16(lparam) as i32;
            let y = hiword_i16(lparam) as i32;
            if let Some(shape) = state.attached_shape() {
                let mut rc = windows_sys::Win32::Foundation::RECT::default();
                // SAFETY: `hwnd` is this island's live window handle.
                if unsafe {
                    windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect(hwnd, &mut rc)
                } != 0
                {
                    let dpi = state.dpi();
                    let offset_y = (state.hide_progress * state.hide_slide_px()).round();
                    let local_x = (x - rc.left) as f32 / dpi;
                    let local_y = ((y - rc.top) as f32 + offset_y) / dpi;
                    if !shape.contains_point(local_x, local_y) {
                        return HTTRANSPARENT as LRESULT;
                    }
                    return HTCLIENT as LRESULT;
                }
            }
            let visible = state.visible_island_rect();
            if x < visible.left || x >= visible.right || y < visible.top || y >= visible.bottom {
                return HTTRANSPARENT as LRESULT;
            }
            HTCLIENT as LRESULT
        }
        WM_SETCURSOR => {
            if state.clock_hovered_drawer_target == Some(ClockDrawerTarget::Input) {
                unsafe {
                    SetCursor(LoadCursorW(std::ptr::null_mut(), IDC_IBEAM));
                }
                return 1;
            }
            if state.hovered_btn.is_some()
                || state.hovered_action.is_some()
                || state.hovered_chip.is_some()
                || state.hovered_overlay_btn.is_some()
                || state.hovered_media_bar
                || state.clock_hovered_day.is_some()
                || state.clock_hovered_drawer_target.is_some()
            {
                unsafe {
                    SetCursor(LoadCursorW(std::ptr::null_mut(), IDC_HAND));
                }
                return 1;
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        windows_sys::Win32::UI::WindowsAndMessaging::WM_CANCELMODE => {
            state.handle_capture_changed();
            state.release_owned_capture();
            0
        }
        WM_CAPTURECHANGED => {
            state.handle_capture_changed();
            0
        }
        WM_MOUSEMOVE => {
            if crate::dock::drag_input::is_armed(hwnd as usize) {
                return 0;
            }
            if is_modal_flyout_active() || state.input_passthrough {
                return 0;
            }
            if win32::is_screen_capture_overlay_active(&state.monitor) {
                state.set_input_passthrough(true);
                return 0;
            }
            state.handle_mouse_move(loword_i16(lparam), hiword_i16(lparam));
            0
        }
        WM_MOUSELEAVE => {
            if is_modal_flyout_active() {
                return 0;
            }
            state.handle_mouse_leave();
            0
        }
        WM_LBUTTONDOWN => {
            crate::dock::input_trace::button("island", "down", hwnd, lparam, None, None);
            if is_modal_flyout_active() || state.input_passthrough {
                return 0;
            }
            if win32::is_screen_capture_overlay_active(&state.monitor) {
                state.set_input_passthrough(true);
                return 0;
            }
            state.handle_lbutton_down(loword_i16(lparam), hiword_i16(lparam));
            0
        }
        WM_LBUTTONUP => {
            if !state.pointer_down || crate::dock::drag_input::release_pending(hwnd as usize) {
                return 0;
            }
            crate::dock::input_trace::button("island", "up", hwnd, lparam, None, None);
            crate::dock::drag_input::cancel(hwnd as usize);
            if is_modal_flyout_active() || state.input_passthrough {
                return 0;
            }
            state.handle_lbutton_up(loword_i16(lparam), hiword_i16(lparam));
            0
        }
        WM_MBUTTONUP => {
            if is_modal_flyout_active() || state.input_passthrough {
                return 0;
            }
            state.handle_mbutton_up(loword_i16(lparam), hiword_i16(lparam));
            0
        }
        WM_RBUTTONUP => {
            if is_modal_flyout_active() || state.input_passthrough {
                return 0;
            }
            state.handle_rbutton_up();
            0
        }
        WM_TOUCH => {
            if is_modal_flyout_active() || state.input_passthrough {
                // The default procedure closes the touch handle for unhandled input.
                return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
            }
            let events =
                unsafe { crate::touch::win32::decode_wm_touch(hwnd, wparam, lparam, state.dpi()) };
            for decoded in events {
                state.handle_touch(decoded);
            }
            0
        }
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            if is_modal_flyout_active() || state.input_passthrough {
                return 0;
            }
            let horizontal = msg == WM_MOUSEHWHEEL;
            let delta = ((wparam >> 16) & 0xffff) as i16;
            let shift = (wparam & MK_SHIFT) != 0;
            if state
                .wheel_dedup
                .accept(WheelSource::Window, delta, horizontal, Instant::now())
            {
                state.handle_wheel(delta, horizontal, shift);
            }
            0
        }
        WM_APP_ISLAND_WHEEL_ROUTE => {
            if is_modal_flyout_active() || state.input_passthrough {
                return 0;
            }
            // Same payload as the dock route: bit 0 = horizontal, the rest = delta.
            let horizontal = (wparam & 1) != 0;
            let delta = (wparam >> 1) as u32 as i16;
            let (x, y) = crate::dock::layout::unpack_cursor_point(lparam);
            let visible = state.visible_island_rect();
            let inside =
                x >= visible.left && x < visible.right && y >= visible.top && y < visible.bottom;
            if inside
                && state.is_visible
                && state
                    .wheel_dedup
                    .accept(WheelSource::Hook, delta, horizontal, Instant::now())
            {
                let shift = unsafe { GetKeyState(i32::from(VK_SHIFT)) } < 0;
                state.handle_wheel(delta, horizontal, shift);
            }
            0
        }
        WM_KEYDOWN => {
            if is_modal_flyout_active() {
                return 0;
            }
            state.handle_key(wparam as u16);
            0
        }
        WM_CHAR => {
            if is_modal_flyout_active() {
                return 0;
            }
            state.handle_char(wparam as u32);
            0
        }
        WM_APP_ISLAND_ACCESSIBLE_INVOKE => {
            state.invoke_accessible(wparam);
            0
        }
        WM_APP_ISLAND_ACCESSIBLE_VALUE => {
            state.set_accessible_slider(wparam, lparam);
            0
        }
        WM_APP_ISLAND_ACCESSIBLE_NOTE => {
            state.set_accessible_note(wparam);
            0
        }
        WM_KILLFOCUS => {
            if state.clock_note_input_focused {
                state.set_clock_note_input_focused(false);
                state.render_all();
                state.arm_auto_close();
            }
            0
        }
        WM_TIMER => {
            if state.suspended {
                // Events delivered while suspended may arm a timer; none of them may tick.
                unsafe {
                    KillTimer(hwnd, wparam);
                }
                return 0;
            }
            if is_modal_flyout_active() || state.flyout_open {
                state.pause_modal_timers();
                return 0;
            }
            if state.modal_paused {
                state.resume_modal_timers();
                return 0;
            }
            match wparam {
                TIMER_VISIBILITY => state.refresh_visibility(),
                TIMER_WIDGETS => state.fast_tick(),
                TIMER_HIDE_ANIM => state.step_hide_animation(),
                TIMER_ANIM => state.step_slide_animation(),
                TIMER_OVERLAY => state.on_overlay_timer(),
                TIMER_HOVER_EXPAND => state.on_hover_expand_timer(),
                TIMER_AUTO_CLOSE => state.on_auto_close_timer(),
                TIMER_WAVEFORM => state.step_waveform(),
                TIMER_TRANSITION => state.step_transition(),
                TIMER_ATMOSPHERE => state.step_atmosphere(),
                _ => {}
            }
            0
        }
        windows_sys::Win32::UI::WindowsAndMessaging::WM_SETTINGCHANGE
        | windows_sys::Win32::UI::WindowsAndMessaging::WM_SYSCOLORCHANGE
        | windows_sys::Win32::UI::WindowsAndMessaging::WM_THEMECHANGED => {
            let system_colors = win32::forced_window_colors();
            if state.system_colors != system_colors {
                state.system_colors = system_colors;
                state.apply_glass_config();
                state.sync_glass_rect();
                state.chrome_key.clear();
                state.detail_key.clear();
                state.page_keys.iter_mut().for_each(String::clear);
                state.render_all();
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_DROPFILES => {
            if is_modal_flyout_active() {
                // Still release the HDROP; the drop is ignored while a flyout is modal.
                let _ = win32::extract_dropped_files(wparam);
                return 0;
            }
            state.handle_drop_files(wparam);
            0
        }
        WM_DESTROY => 0,
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

// ---- expanded-details policy / state machine ------------------------------
// `DynamicIslandPolicy`, `TimedWidgetTile.DetailsRequested`, `GetDetails()`.
// Kept alongside the native Win32 island host above so both renderers share one API.
// Island visibility uses `opentaskbar_core::settings::DynamicIslandVisibilityMode`
// directly; the old local `IslandVisibility` enum duplicated it and was only
// used by a private copy of `should_show`.

#[cfg(test)]
mod focus_tests {
    use super::cycle_expanded_focus;

    #[test]
    fn maximize_is_reachable_in_both_tab_directions() {
        assert_eq!(cycle_expanded_focus(None, false, 0, false), (None, true));
        assert_eq!(cycle_expanded_focus(None, true, 0, true), (None, true));
        assert_eq!(cycle_expanded_focus(Some(2), false, 3, false), (None, true));
        assert_eq!(cycle_expanded_focus(None, true, 3, false), (Some(0), false));
        assert_eq!(cycle_expanded_focus(Some(0), false, 3, true), (None, true));
        assert_eq!(cycle_expanded_focus(None, true, 3, true), (Some(2), false));
        assert_eq!(
            cycle_expanded_focus(Some(9), false, 3, false),
            (Some(0), false)
        );
    }
}
