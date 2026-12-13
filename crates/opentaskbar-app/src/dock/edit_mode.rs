//! Dock editing shares the ordinary content drag, spring and VSync paths.
//! Only the pending long press owns a timer. Stationary edit chrome is static.
use super::*;
use layout::{ContentCell, ContentItem, DockAxis};
mod chrome;
use chrome::{Visuals, done_span};

const HOLD: Duration = Duration::from_millis(450);
const TRANSITION: Duration = Duration::from_millis(190);
const REMOVE: Duration = Duration::from_millis(220);
const BADGE_RADIUS: f32 = 8.5;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Mode {
    #[default]
    Off,
    Settings,
    Latched,
}

#[derive(Default)]
struct Session {
    mode: Mode,
    window: Option<usize>,
    hold: Option<Instant>,
}

impl Session {
    fn settings_changed(&mut self, window: Option<usize>) {
        // Dismissing applies to this particular Settings session, even if a
        // delayed duplicate open notification arrives.
        if self.window != window {
            self.window = window;
            if self.mode != Mode::Latched {
                self.mode = if window.is_some() {
                    Mode::Settings
                } else {
                    Mode::Off
                };
            }
        }
    }

    fn latch_if_due(&mut self, now: Instant) -> bool {
        if self
            .hold
            .is_some_and(|at| now.saturating_duration_since(at) >= HOLD)
        {
            self.hold = None;
            self.mode = Mode::Latched;
            true
        } else {
            false
        }
    }

    fn dismiss(&mut self) {
        self.mode = Mode::Off;
        self.hold = None;
    }
}

#[derive(Clone, Copy)]
struct Removal {
    id: &'static str,
    start: Instant,
    progress: f32,
}

impl Removal {
    fn advance(&mut self, now: Instant, animate: bool) -> bool {
        self.progress = if animate {
            eased(now, self.start, REMOVE)
        } else {
            1.0
        };
        self.progress >= 1.0
    }

    fn pose(self) -> (f32, f32) {
        (1.0 - 0.35 * self.progress, 1.0 - self.progress)
    }

    fn gap(self, size: f32, spacing: f32) -> f32 {
        (size + spacing) * self.progress
    }
}

fn eased(now: Instant, start: Instant, duration: Duration) -> f32 {
    let t = (now.saturating_duration_since(start).as_secs_f32() / duration.as_secs_f32()).min(1.0);
    t * t * (3.0 - 2.0 * t)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Control {
    Done,
    Remove(&'static str),
}

#[derive(Default)]
pub(super) struct EditMode {
    session: Session,
    transition: Option<(Instant, f32)>,
    progress: f32,
    removal: Option<Removal>,
    pressed: Option<Control>,
    visuals: Option<Visuals>,
    pub(super) tray_slide: f32,
    pub(super) tray_velocity: f32,
}

impl EditMode {
    pub(super) fn active(&self) -> bool {
        self.session.mode != Mode::Off
    }

    pub(super) fn moving(&self) -> bool {
        self.transition.is_some() || self.removal.is_some_and(|r| r.progress < 1.0)
    }

    pub(super) fn reserve(&self, vertical: bool) -> f32 {
        self.progress * done_span(vertical)
    }

    pub(super) fn removal_pose(&self, id: &str) -> Option<(f32, f32)> {
        self.removal.filter(|r| r.id == id).map(Removal::pose)
    }

    fn advance(&mut self, now: Instant, animate: bool) -> bool {
        let Some((start, from)) = self.transition else {
            return false;
        };
        let t = if animate {
            eased(now, start, TRANSITION)
        } else {
            1.0
        };
        let target = if self.active() { 1.0 } else { 0.0 };
        if t >= 1.0 {
            self.progress = target;
            self.transition = None;
            true
        } else {
            self.progress = from + (target - from) * t;
            false
        }
    }

    fn control_at(&self, x: f32, y: f32) -> Option<Control> {
        if !self.active() {
            return None;
        }
        let visuals = self.visuals.as_ref()?;
        if DockState::hit_rect(Some(visuals.done_rect), x, y) {
            return Some(Control::Done);
        }
        if !Self::inside_strip(visuals, x, y) {
            return None;
        }
        visuals.items.iter().find_map(|item| {
            let (id, badge) = item.badge_hit?;
            badge.contains(x, y).then_some(Control::Remove(id))
        })
    }

    fn inside_strip(visuals: &Visuals, x: f32, y: f32) -> bool {
        let (axis, left, right) = visuals.viewport;
        (left..=right).contains(&axis.main_coordinate(x, y))
    }

    pub(super) fn control_pressed(&self) -> bool {
        self.pressed.is_some()
    }

    pub(super) fn hits_control(&self, x: f32, y: f32) -> bool {
        self.control_at(x, y).is_some()
    }
}

pub(super) fn save_widget_order(settings: &mut DockSettings, order: &[String]) {
    let mut ids = Vec::new();
    for id in order
        .iter()
        .filter_map(|token| token.strip_prefix("widget:"))
        .chain(settings.widget_order.iter().map(String::as_str))
    {
        if !ids
            .iter()
            .any(|entry: &String| layout::widget_order_matches(entry, id))
        {
            ids.push(settings::canonical_widget_setting_id(id));
        }
    }
    settings.widget_order = ids;
}

fn remove_widget(settings: &mut DockSettings, id: &str) {
    if settings.remove_currency_instance(id)
        || settings.remove_weather_instance(id)
        || settings.remove_prayer_instance(id)
    {
        return;
    }
    // Removing an extra Git Status / GitHub Activity chip drops only that
    // repository/username; the plain chip still toggles the whole widget.
    if settings.remove_git_status_instance(id) || settings.remove_github_activity_instance(id) {
        return;
    }
    // Removing a per-city World Clock chip drops that city from the watchlist
    // instead of disabling the whole widget (the primary chip still toggles it).
    let (base, instance) = crate::widgets::island_productivity::split_instance(id);
    if let Some(city) = instance
        && crate::widgets::registry::canonical_widget_id(base) == "worldclock"
    {
        settings.worldclock_cities.retain(|c| c != city);
        return;
    }
    // Removing a per-account Email chip (`email:<n>`) disconnects that account
    // instead of disabling the whole Email widget (the plain chip still
    // toggles it). The index matches the combined display order (Outlook
    // accounts first, then Gmail).
    if let Some(index) = crate::widgets::email_page_account_index(id)
        && crate::widgets::telemetry::disconnect_email_account_at_index(
            index,
            &settings.email_client_id(),
            &settings.google_email_client_id(),
        )
    {
        settings.mark_email_credentials_changed();
        return;
    }
    settings.set_widget_enabled(id, false);
}

impl DockState {
    pub(super) fn needs_escape_hook(&self) -> bool {
        self.edit.active() || self.any_drag_active()
    }

    pub(super) fn sync_settings_presence(&mut self) {
        let window = settings_ui::window_chrome::find_settings_window().map(|hwnd| hwnd as usize);
        let active = self.edit.active();
        self.edit.session.settings_changed(window);
        if self.edit.active() != active {
            self.cancel_active_drag();
            self.transition_edit_mode(Instant::now());
        }
    }

    // A crashed Settings process cannot send its destruction notification.
    // Reuse the existing shell poll only while that HWND owns edit mode.
    pub(super) fn check_settings_window_lifetime(&mut self) {
        if self.edit.session.mode == Mode::Settings
            && let Some(window) = self.edit.session.window
            // SAFETY: IsWindow accepts a potentially stale window handle.
            && unsafe { IsWindow(window as HWND) } == 0
        {
            self.sync_settings_presence();
        }
    }

    pub(super) fn dismiss_edit_mode(&mut self) -> bool {
        if !self.edit.active() {
            return false;
        }
        self.cancel_active_drag();
        self.cancel_edit_press();
        self.edit.session.dismiss();
        self.transition_edit_mode(Instant::now());
        true
    }

    fn transition_edit_mode(&mut self, now: Instant) {
        self.edit.transition = Some((now, self.edit.progress));
        self.hover_rest_sm = None;
        if self.edit.active() {
            self.hide_preview_now();
            self.cancel_widget_hover();
            self.hovered_idx = None;
            self.hovered_widget = None;
            self.hover_mouse_x = None;
            self.hovered_stack = None;
            self.stack_hover_x = None;
            self.hovered_shell = None;
            self.hovered_resize = None;
            self.hovered_tray = false;
            self.hovered_tray_pin = None;
            self.hovered_bin = false;
            self.hovered_widget_sub = None;
            self.set_target_hidden(false);
            let before = self.last_window_rect;
            self.sync_window_bounds();
            // A centered HWND can move under a stationary captured pointer
            // when space for Done is allocated. Keep the original press in
            // screen coordinates so the synthetic mouse move cannot reorder.
            if let (Some(old), Some(new), Some(order)) = (
                before,
                self.last_window_rect,
                self.content_order_drag.as_mut(),
            ) {
                let delta = if layout::is_vertical(effective_edge(&self.settings)) {
                    old.1 - new.1
                } else {
                    old.0 - new.0
                } as f32
                    / self.dpi;
                order.pointer_x += delta;
                if let Some(drag) = &mut self.widget_drag {
                    drag.origin_x += delta;
                }
                if let Some(drag) = &mut self.stack_drag {
                    drag.origin_x += delta;
                }
                if let Some(drag) = &mut self.tray_drag {
                    drag.origin_x += delta;
                }
                if let Some(drag) = &mut self.drag {
                    drag.start_x += delta;
                }
            }
        }
        self.evaluate_auto_hide();
        self.sync_input_region();
        self.ensure_animation();
    }

    pub(super) fn arm_edit_hold(&mut self) {
        if self.edit.session.mode == Mode::Latched {
            return;
        }
        self.edit.session.hold = Some(Instant::now());
        self.schedule_hold(HOLD);
    }

    fn schedule_hold(&mut self, delay: Duration) {
        // SAFETY: window-owned timer, no callback or borrowed state.
        if unsafe {
            SetTimer(
                self.hwnd as HWND,
                TIMER_EDIT_HOLD,
                delay.as_millis().max(1) as u32,
                None,
            )
        } == 0
        {
            self.edit.session.hold = None;
            opentaskbar_core::log::warn("Could not arm dock edit hold");
        }
    }

    pub(super) fn disarm_edit_hold(&mut self) {
        if self.edit.session.hold.take().is_some() {
            // SAFETY: only cancels this dock's own timer.
            unsafe {
                KillTimer(self.hwnd as HWND, TIMER_EDIT_HOLD);
            }
        }
    }

    pub(super) fn cancel_edit_press(&mut self) {
        self.disarm_edit_hold();
        self.edit.pressed = None;
    }

    pub(super) fn check_edit_hold(&mut self, now: Instant) {
        let Some(start) = self.edit.session.hold else {
            return;
        };
        if self.content_order_drag.is_none() || self.drag_in_motion() {
            self.disarm_edit_hold();
        } else if self.edit.session.latch_if_due(now) {
            // SAFETY: the one-shot hold completed on its owning UI thread.
            unsafe {
                KillTimer(self.hwnd as HWND, TIMER_EDIT_HOLD);
            }
            if self.edit.progress < 1.0 {
                self.transition_edit_mode(now);
            }
        } else {
            self.schedule_hold(HOLD.saturating_sub(now.saturating_duration_since(start)));
        }
    }

    fn drag_in_motion(&self) -> bool {
        self.widget_drag.is_some_and(|d| d.active)
            || self.stack_drag.is_some_and(|d| d.active)
            || self.tray_drag.is_some_and(|d| d.active)
            || self.drag.is_some_and(|d| d.active)
    }

    pub(super) fn edit_down(&mut self, x: f32, y: f32) -> bool {
        if !self.edit.active() {
            return false;
        }
        self.edit.pressed = self.edit.control_at(x, y);
        if self.edit.pressed.is_some() || self.edit.removal.is_some() {
            return true;
        }
        if let Some(next) = self.hit_scroll_button(x, y) {
            self.pressed_scroll = Some(next);
            return true;
        }
        // The grip and the body share the same captured drag. In particular
        // a tray pin moves its entire section instead of unpinning the app.
        let Some((item, center)) = self
            .edit
            .visuals
            .as_ref()
            .filter(|v| EditMode::inside_strip(v, x, y))
            .and_then(|v| {
                v.items.iter().find_map(|cell| {
                    let (item, rect) = cell.hit?;
                    let axis = layout::axis_for_edge(effective_edge(&self.settings));
                    let (l, r) = axis.main_span(rect);
                    Self::hit_rect(Some(rect), x, y).then_some((item, (l + r) * 0.5))
                })
            })
        else {
            return true;
        };
        let main = layout::axis_for_edge(effective_edge(&self.settings)).main_coordinate(x, y);
        let grab_offset_x = main - center;
        match item {
            ContentItem::Widget(from_index) => {
                self.widget_drag = Some(WidgetDragState {
                    from_index,
                    origin_x: main,
                    current_x: main,
                    grab_offset_x,
                    active: false,
                });
            }
            ContentItem::Stack(from_index) => {
                self.stack_drag = Some(StackDragState {
                    from_index,
                    origin_x: main,
                    current_x: main,
                    grab_offset_x,
                    active: false,
                });
            }
            ContentItem::Tray => {
                self.tray_drag = Some(TrayDragState {
                    origin_x: main,
                    current_x: main,
                    grab_offset_x,
                    active: false,
                });
            }
            ContentItem::App(idx) => {
                self.drag = Some(DragState {
                    idx,
                    start_x: main,
                    current_x: main,
                    grab_offset_x,
                    active: false,
                    merge_target: None,
                    merge_candidate: None,
                });
            }
            ContentItem::Start => return true,
        }
        self.begin_content_order_drag(item, main);
        true
    }

    pub(super) fn edit_up(&mut self, x: f32, y: f32) -> bool {
        if self.edit.session.hold.is_some() {
            self.check_edit_hold(Instant::now());
            self.disarm_edit_hold();
        }
        if !self.edit.active() || self.drag_in_motion() || self.pressed_scroll.is_some() {
            return false;
        }
        let pressed = self.edit.pressed.take();
        self.cancel_widget_or_stack_drag();
        release_capture(CAP_LEFT);
        if let Some(action) = pressed
            && self.edit.control_at(x, y) == Some(action)
        {
            match action {
                Control::Done => {
                    self.dismiss_edit_mode();
                }
                Control::Remove(id) if self.edit.removal.is_none() => {
                    self.edit.removal = Some(Removal {
                        id,
                        start: Instant::now(),
                        progress: 0.0,
                    });
                }
                Control::Remove(_) => {}
            }
        }
        self.ensure_animation();
        self.update_visuals();
        true
    }

    pub(super) fn step_edit_mode(&mut self, now: Instant) -> bool {
        if !self.edit.moving() {
            return false;
        }
        let animate = self.animations_effective();
        if self.edit.advance(now, animate) && !self.edit.active() {
            self.clear_edit_visuals();
            self.sync_window_bounds();
            self.sync_input_region();
        }
        if let Some(removal) = &mut self.edit.removal
            && removal.progress < 1.0
            && removal.advance(now, animate)
        {
            // Keep the final, invisible pose until the UI message commits the
            // settings change. Never perform filesystem I/O in a VSync frame.
            self.defer_settings_reload();
            if !self.settings_reload_pending {
                self.edit.removal = None;
                opentaskbar_core::log::warn("Could not queue dock widget removal");
            }
        }
        self.edit.moving()
    }
}
impl DockState {
    pub(super) fn edit_window_reserve(&self) -> f32 {
        if self.edit.active() || self.edit.progress > 0.0 {
            done_span(layout::is_vertical(effective_edge(&self.settings)))
        } else {
            0.0
        }
    }

    pub(super) fn commit_widget_removal(&mut self) -> bool {
        if let Some(r) = self.edit.removal
            && r.progress >= 1.0
        {
            self.edit.removal = None;
            if self.size_settle_pending {
                self.cancel_size_settle();
            }
            remove_widget(&mut self.settings, r.id);
            return true;
        }
        false
    }

    pub(super) fn removal_gap(&self, before: f32, spacing: f32) -> f32 {
        let Some(r) = self.edit.removal else {
            return 0.0;
        };
        let Some(w) = self.widget_visuals.iter().find(|w| w.id == r.id) else {
            return 0.0;
        };
        let lead = if self.widget_visuals.len() == 1 {
            before
        } else {
            0.0
        };
        r.gap(self.widget_main_size(w), spacing + lead)
    }

    pub(super) fn close_widget_gap(&self, cells: &mut [ContentCell]) {
        let Some(r) = self.edit.removal else { return };
        let mut delta = 0.0;
        for cell in cells {
            let (l, rgt) = cell.axis.main_span(cell.rect);
            let (top, bottom) = cell.axis.cross_span(cell.rect);
            if let ContentItem::Widget(index) = cell.item
                && self.widget_visuals[index].id == r.id
            {
                delta = r.gap(rgt - l, widget_gap(&self.settings));
            } else if delta > 0.0 {
                cell.rect = cell.axis.rect(l - delta, top, rgt - delta, bottom);
            }
        }
    }
}

pub(super) fn dragged_widget_rect(
    axis: DockAxis,
    rect: DipRect,
    drag: WidgetDragState,
    sm: &ScrollMetrics,
    editing: bool,
) -> DipRect {
    let (l, r) = axis.main_span(rect);
    let (t, b) = axis.cross_span(rect);
    let width = r - l;
    let start = (drag.current_x - drag.grab_offset_x - width * 0.5)
        .clamp(sm.vp_left, (sm.vp_right - width).max(sm.vp_left));
    let lift = if editing { 2.0 } else { 0.0 };
    axis.rect(start, t - lift, start + width, b - lift)
}

#[derive(Clone, Copy)]
struct Badge {
    x: f32,
    y: f32,
    radius: f32,
}

impl Badge {
    fn new(rect: DipRect, scale: f32, dpi: f32) -> Self {
        let radius = BADGE_RADIUS * scale;
        // Snap the surface origin just once. Hit testing uses this same
        // center, including the part of the circle outside the widget.
        let snap = |v: f32| ((v + 2.0 - radius) * dpi).round() / dpi + radius;
        Self {
            x: snap(rect.0),
            y: snap(rect.1),
            radius,
        }
    }

    fn contains(self, x: f32, y: f32) -> bool {
        self.radius > 0.0 && (x - self.x).hypot(y - self.y) <= self.radius + 2.0
    }
}

#[cfg(test)]
mod tests;
