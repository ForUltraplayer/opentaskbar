//! Dock editing shares the ordinary content drag, spring and VSync paths.
//! Only the pending long press owns a timer. Settled edit chrome is static and
//! the window never changes size while a pointer gesture is down.
use super::*;
use crate::widgets::telemetry::EmailAccountSnapshot;
use layout::{ContentCell, ContentItem, DockAxis, ScalarSpringParams};
mod chrome;
use chrome::Visuals;

const HOLD: Duration = Duration::from_millis(550);
const REMOVE: Duration = Duration::from_millis(220);
const BADGE_RADIUS: f32 = 7.0;
const BADGE_HIT_RADIUS: f32 = 11.0;
/// Below this inward headroom an overhanging badge would be clipped.
const BADGE_MIN_OVERHANG: f32 = 4.0;
/// Inward lift of a dragged widget or tray group, identical in both modes.
pub(super) const EDIT_LIFT_DIPS: f32 = 3.0;
const DONE_FULL_SPAN: f32 = 112.0;
const DONE_COMPACT_SPAN: f32 = 44.0;
const SPRING_EDIT_CHROME: ScalarSpringParams = ScalarSpringParams {
    omega: 20.0,
    zeta: 1.0,
    min_bound: 0.0,
    max_bound: 1.0,
    pos_eps: 0.002,
    vel_eps: 0.01,
};
const SPRING_EDIT_RESERVE: ScalarSpringParams = ScalarSpringParams {
    omega: 22.0,
    zeta: 0.92,
    min_bound: 0.0,
    max_bound: 1.05,
    pos_eps: 0.002,
    vel_eps: 0.01,
};

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Mode {
    #[default]
    Off,
    Latched,
}

/// Edit mode is entered only by an explicit gesture: a long press or the
/// dock menu. Nothing outside the dock can switch it on.
#[derive(Default)]
struct Session {
    mode: Mode,
    hold: Option<Instant>,
}

impl Session {
    fn latch_if_due(&mut self, now: Instant) -> bool {
        if self
            .hold
            .is_some_and(|at| now.saturating_duration_since(at) >= HOLD)
        {
            self.latch();
            true
        } else {
            false
        }
    }

    fn latch(&mut self) {
        self.hold = None;
        self.mode = Mode::Latched;
    }

    fn dismiss(&mut self) {
        self.mode = Mode::Off;
        self.hold = None;
    }
}

/// A critically damped (or lightly underdamped) spring channel. Reversals keep
/// their velocity, so a quick enter/exit never kinks.
#[derive(Default, Clone, Copy)]
struct Channel {
    value: f32,
    velocity: f32,
}

impl Channel {
    fn step(&mut self, target: f32, dt: f32, params: ScalarSpringParams, animate: bool) {
        if animate {
            step_scalar_spring(&mut self.value, &mut self.velocity, target, dt, params);
        } else {
            *self = Self {
                value: target,
                velocity: 0.0,
            };
        }
    }

    fn settled_at(self, target: f32) -> bool {
        self.value == target && self.velocity == 0.0
    }

    fn unit(self) -> f32 {
        self.value.clamp(0.0, 1.0)
    }
}

/// The Done slot never appears mid-gesture. Once shown it stays for the session.
fn reserve_target(active: bool, gesture_down: bool, current: f32) -> f32 {
    match (active, gesture_down) {
        (false, _) => 0.0,
        (true, true) => current,
        (true, false) => 1.0,
    }
}

/// Done grows the pill. It falls back to a compact check when the full
/// capsule cannot fit, or the dock cannot grow along its main axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct DoneLayout {
    pub(super) span: f32,
    pub(super) compact: bool,
}

impl Default for DoneLayout {
    fn default() -> Self {
        Self::FULL
    }
}

impl DoneLayout {
    const FULL: Self = Self {
        span: DONE_FULL_SPAN,
        compact: false,
    };
    const COMPACT: Self = Self {
        span: DONE_COMPACT_SPAN,
        compact: true,
    };

    fn choose(base_pill: f32, max_pill: f32, vertical: bool, full_width: bool) -> Self {
        if vertical || full_width || base_pill + DONE_FULL_SPAN > max_pill {
            Self::COMPACT
        } else {
            Self::FULL
        }
    }
}

/// Any dock item that displays a remove ("−") badge in edit mode.
/// The Done button is deliberately excluded and never receives a badge.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) enum RemovableItem {
    Widget(String),
    PinnedApp {
        slot_index: usize,
        key: String,
        pin_target: String,
        running: bool,
    },
    /// An app-group tile: removing it dissolves the group while keeping its
    /// apps pinned on the dock.
    Group {
        slot_index: usize,
        group_id: String,
        name: String,
    },
    Stack {
        path: String,
    },
    Shell(ShellButton),
    Tray,
    RecycleBin,
}

impl RemovableItem {
    /// Whether removing this item collapses its cell on the dock during the
    /// 220 ms removal animation. A pinned app that is also running stays on
    /// the dock as a running-only icon, so only its badge fades out.
    fn collapses_cell(&self) -> bool {
        !matches!(self, Self::PinnedApp { running: true, .. })
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) enum RemovalCommit {
    None,
    SettingsMutated,
    AlreadySaved,
}

#[derive(Clone)]
struct Removal {
    item: RemovableItem,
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

    fn pose(&self) -> (f32, f32) {
        (1.0 - 0.35 * self.progress, 1.0 - self.progress)
    }

    fn gap(&self, size: f32, spacing: f32) -> f32 {
        (size + spacing) * self.progress
    }
}

fn eased(now: Instant, start: Instant, duration: Duration) -> f32 {
    let t = (now.saturating_duration_since(start).as_secs_f32() / duration.as_secs_f32()).min(1.0);
    t * t * (3.0 - 2.0 * t)
}

#[derive(Clone, PartialEq, Eq, Debug)]
enum Control {
    Done,
    Remove(RemovableItem),
    /// Empty pill or a shell button: releasing here leaves edit mode.
    Empty,
}

#[derive(Clone)]
struct Press {
    control: Control,
    x: f32,
    y: f32,
}

impl Press {
    /// Travel turns a control press into a no-op. It never becomes a drag.
    fn cancelled_by(&self, x: f32, y: f32) -> bool {
        (x - self.x).hypot(y - self.y) >= DRAG_THRESHOLD_PX
    }
}

#[derive(Default)]
pub(super) struct EditMode {
    session: Session,
    chrome: Channel,
    reserve: Channel,
    reserve_goal: f32,
    layout: DoneLayout,
    last_step: Option<Instant>,
    entry_foreground: usize,
    removal: Option<Removal>,
    pressed: Option<Press>,
    hovered: Option<ContentItem>,
    hovered_removable: Option<RemovableItem>,
    hovered_control: Option<Control>,
    visuals: Option<Visuals>,
    shadows: chrome::Shadows,
    pub(super) tray_slide: f32,
    pub(super) tray_velocity: f32,
}

impl EditMode {
    pub(super) fn active(&self) -> bool {
        self.session.mode != Mode::Off
    }

    fn chrome_target(&self) -> f32 {
        if self.active() { 1.0 } else { 0.0 }
    }

    pub(super) fn moving(&self) -> bool {
        !self.chrome.settled_at(self.chrome_target())
            || !self.reserve.settled_at(self.reserve_goal)
            || self.removal.as_ref().is_some_and(|r| r.progress < 1.0)
    }

    /// Main-axis span the Done slot currently takes from the grown pill.
    pub(super) fn reserve_dips(&self) -> f32 {
        self.reserve.unit() * self.layout.span
    }

    pub(super) fn removal_pose(&self, id: &str) -> Option<(f32, f32)> {
        self.removal
            .as_ref()
            .filter(|r| matches!(&r.item, RemovableItem::Widget(wid) if wid == id))
            .map(Removal::pose)
    }

    pub(super) fn app_removal_pose(&self, key: &str) -> Option<(f32, f32)> {
        self.removal
            .as_ref()
            .filter(|r| {
                matches!(
                    &r.item,
                    RemovableItem::PinnedApp {
                        key: rem_key,
                        running: false,
                        ..
                    } if rem_key == key
                )
            })
            .map(Removal::pose)
    }

    pub(super) fn stack_removal_pose(&self, path: &str) -> Option<(f32, f32)> {
        self.removal
            .as_ref()
            .filter(|r| {
                matches!(
                    &r.item,
                    RemovableItem::Stack { path: rem_path }
                        if rem_path.eq_ignore_ascii_case(path)
                )
            })
            .map(Removal::pose)
    }

    pub(super) fn shell_removal_pose(&self, kind: ShellButton) -> Option<(f32, f32)> {
        self.removal
            .as_ref()
            .filter(|r| r.item == RemovableItem::Shell(kind))
            .map(Removal::pose)
    }

    pub(super) fn tray_removal_pose(&self) -> Option<(f32, f32)> {
        self.removal
            .as_ref()
            .filter(|r| r.item == RemovableItem::Tray)
            .map(Removal::pose)
    }

    pub(super) fn recycle_bin_removal_pose(&self) -> Option<(f32, f32)> {
        self.removal
            .as_ref()
            .filter(|r| r.item == RemovableItem::RecycleBin)
            .map(Removal::pose)
    }

    fn step(&mut self, dt: f32, animate: bool) {
        let chrome = self.chrome_target();
        self.chrome.step(chrome, dt, SPRING_EDIT_CHROME, animate);
        self.reserve
            .step(self.reserve_goal, dt, SPRING_EDIT_RESERVE, animate);
    }

    fn control_at(&self, x: f32, y: f32) -> Option<Control> {
        if !self.active() {
            return None;
        }
        let visuals = self.visuals.as_ref()?;
        if self.reserve.value > 0.5 && DockState::hit_rect(Some(visuals.done_rect), x, y) {
            return Some(Control::Done);
        }
        if !Self::inside_strip(visuals, x, y) {
            return None;
        }
        visuals.items.iter().find_map(|item| {
            let (target, badge, _) = item.badge_hit.as_ref()?;
            badge
                .contains(x, y)
                .then(|| Control::Remove(target.clone()))
        })
    }

    fn item_at(&self, x: f32, y: f32) -> Option<(ContentItem, DipRect)> {
        let visuals = self.visuals.as_ref()?;
        if !Self::inside_strip(visuals, x, y) {
            return None;
        }
        visuals
            .items
            .iter()
            .filter_map(|cell| cell.hit)
            .find(|&(_, rect)| DockState::hit_rect(Some(rect), x, y))
    }

    fn removable_at(&self, x: f32, y: f32) -> Option<RemovableItem> {
        let visuals = self.visuals.as_ref()?;
        if !Self::inside_strip(visuals, x, y) {
            return None;
        }
        visuals.items.iter().find_map(|cell| {
            let (target, rect) = cell.removable_rect.as_ref()?;
            DockState::hit_rect(Some(*rect), x, y).then(|| target.clone())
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

    /// The hand cursor marks only what can be moved or pressed.
    pub(super) fn hand_cursor(&self) -> bool {
        self.active() && (self.hovered.is_some() || self.hovered_control.is_some())
    }

    /// Hover label for the remove badge, or for the compact Done control.
    pub(super) fn tooltip(&self) -> Option<(String, f32)> {
        let visuals = self.visuals.as_ref()?;
        let (axis, ..) = visuals.viewport;
        match self.hovered_control.as_ref()? {
            Control::Remove(target) => {
                let (_, badge, label) = visuals
                    .items
                    .iter()
                    .filter_map(|item| item.badge_hit.as_ref())
                    .find(|(badge_target, _, _)| badge_target == target)?;
                let text = match target {
                    RemovableItem::Group { name, .. } => {
                        loc::t(loc::Key::DockEditUngroupItem.args(&[name]))
                    }
                    _ => remove_badge_accessible_name(label),
                };
                Some((text, axis.main_coordinate(badge.x, badge.y)))
            }
            Control::Done if self.layout.compact => {
                let (l, r) = axis.main_span(visuals.done_rect);
                Some((loc::t(loc::Key::DockEditDone).to_owned(), (l + r) * 0.5))
            }
            Control::Done | Control::Empty => None,
        }
    }
}

pub(super) fn remove_badge_accessible_name(item_name: &str) -> String {
    loc::t(loc::Key::DockEditRemoveItem.args(&[item_name]))
}

pub(super) fn widget_accessible_name(id: &str) -> String {
    let base = crate::widgets::island_productivity::split_instance(id).0;
    let canonical = crate::widgets::registry::canonical_widget_id(base);
    widgets::registry::widget_descriptor(canonical)
        .or_else(|| widgets::registry::widget_descriptor(base))
        .map(|wd| loc::t(wd.name_key.as_ref()).to_owned())
        .unwrap_or_else(|| id.to_owned())
}

pub(super) fn app_slot_removable(slot: &DockSlot, slot_index: usize) -> Option<RemovableItem> {
    if slot.is_exiting() || !slot.pinned {
        return None;
    }
    if slot.group_index.is_some() {
        if slot.group_id.trim().is_empty() {
            return None;
        }
        return Some(RemovableItem::Group {
            slot_index,
            group_id: slot.group_id.clone(),
            name: slot.label.clone(),
        });
    }
    let pin_target = slot_pin_target(slot, pins::chrome_pin_target)?;
    Some(RemovableItem::PinnedApp {
        slot_index,
        key: slot.key.clone(),
        pin_target,
        running: !slot.windows.is_empty(),
    })
}

pub(super) fn apply_item_removal(
    settings: &mut DockSettings,
    email_accounts: &[EmailAccountSnapshot],
    item: &RemovableItem,
) -> bool {
    match item {
        RemovableItem::Widget(id) => {
            remove_widget(settings, email_accounts, id);
            true
        }
        RemovableItem::PinnedApp { pin_target, .. } => {
            settings
                .user_pinned_apps
                .retain(|entry| !pin_specs_match(entry, pin_target));
            if !settings
                .user_unpinned_apps
                .iter()
                .any(|entry| pin_specs_match(entry, pin_target))
            {
                settings.user_unpinned_apps.push(pin_target.clone());
            }
            true
        }
        RemovableItem::Group { group_id, .. } => {
            opentaskbar_core::settings::ungroup(settings, group_id)
        }
        RemovableItem::Stack { path } => {
            let before = settings.stack_folders.len();
            settings
                .stack_folders
                .retain(|entry| !entry.eq_ignore_ascii_case(path));
            settings.stack_folders.len() != before
        }
        RemovableItem::Shell(ShellButton::Start) => {
            settings.show_start_button = false;
            true
        }
        RemovableItem::Shell(ShellButton::Search) => {
            settings.show_search_button = false;
            true
        }
        RemovableItem::Shell(ShellButton::TaskView) => {
            settings.show_task_view_button = false;
            true
        }
        RemovableItem::Shell(ShellButton::NotificationCenter) => {
            settings.show_notification_center_button = false;
            true
        }
        RemovableItem::Tray => {
            settings.show_tray_button = false;
            true
        }
        RemovableItem::RecycleBin => {
            settings.show_recycle_bin = false;
            true
        }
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

/// Removes one chip from the settings. An instance chip drops only its own
/// entry; any other chip turns its widget off.
pub(super) fn remove_widget(
    settings: &mut DockSettings,
    email_accounts: &[EmailAccountSnapshot],
    id: &str,
) {
    if settings.remove_currency_instance(id)
        || settings.remove_crypto_instance(id)
        || settings.remove_stock_market_instance(id)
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
    // A per-account Email chip (`email:<n>`) only leaves the dock. Disconnecting the
    // account is left to Settings, so its credentials are never touched here.
    if crate::widgets::hide_email_chip(settings, email_accounts, id) {
        return;
    }
    // Settings know the numbered email chips only as the one Email widget.
    let widget = if crate::widgets::is_email_widget_id(id) {
        "email"
    } else {
        id
    };
    settings.set_widget_enabled(widget, false);
}

/// The foreground window when it belongs to another process, otherwise 0.
fn external_foreground() -> usize {
    // SAFETY: GetForegroundWindow has no preconditions; a stale handle yields pid 0.
    unsafe {
        let foreground = GetForegroundWindow();
        let mut pid = 0u32;
        GetWindowThreadProcessId(foreground, &raw mut pid);
        if pid == 0 || pid == std::process::id() {
            0
        } else {
            foreground as usize
        }
    }
}

impl DockState {
    /// Connected accounts in the order of the `email:<n>` chips.
    pub(super) fn email_accounts(&self) -> std::sync::Arc<[EmailAccountSnapshot]> {
        crate::widgets::email_activity_display_from_shared(&self.widget_runtime.email_activity)
            .accounts
    }

    pub(super) fn needs_escape_hook(&self) -> bool {
        self.edit.active() || self.any_drag_active()
    }

    /// True while any pointer gesture owns the dock. Geometry stays frozen.
    fn gesture_down(&self) -> bool {
        self.content_order_drag.is_some()
            || self.edit.pressed.is_some()
            || self.pressed_scroll.is_some()
    }

    /// Explicit entry from the dock menu.
    pub(super) fn enter_edit_mode(&mut self) {
        if self.edit.active() {
            return;
        }
        self.cancel_active_drag();
        self.edit.session.latch();
        self.transition_edit_mode();
    }

    pub(super) fn dismiss_edit_mode(&mut self) -> bool {
        if !self.edit.active() {
            return false;
        }
        self.edit.session.dismiss();
        self.cancel_active_drag();
        self.cancel_edit_press();
        self.edit.hovered = None;
        self.edit.hovered_removable = None;
        self.edit.hovered_control = None;
        self.transition_edit_mode();
        true
    }

    /// Clicking another window, or the desktop, ends the session.
    pub(super) fn check_edit_focus(&mut self) {
        if !self.edit.active() || self.gesture_down() {
            return;
        }
        // Dock menus and Settings never end the session. Entering from a menu
        // adopts the app that regains focus once the menu closes.
        let foreground = external_foreground();
        if foreground == 0 || foreground == self.edit.entry_foreground {
            return;
        }
        if self.edit.entry_foreground == 0 {
            self.edit.entry_foreground = foreground;
        } else {
            self.dismiss_edit_mode();
        }
    }

    fn transition_edit_mode(&mut self) {
        self.hover_rest_sm = None;
        if self.edit.active() {
            self.edit.entry_foreground = external_foreground();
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
        }
        if self.has_hidden_chips() {
            // Edit mode lists the chips a visibility rule hides; leaving it hides them again.
            let _ = self.refresh_widgets_interaction();
        }
        self.sync_edit_reserve();
        if !self.edit.active() && self.edit.chrome.settled_at(0.0) {
            self.clear_edit_visuals();
        }
        self.evaluate_auto_hide();
        self.sync_input_region();
        self.ensure_animation();
        self.update_visuals();
    }

    /// Re-evaluates the Done slot. The window grows before the slot springs in,
    /// and only after the pointer is released.
    pub(super) fn sync_edit_reserve(&mut self) {
        let goal = reserve_target(
            self.edit.active(),
            self.gesture_down(),
            self.edit.reserve_goal,
        );
        if goal == self.edit.reserve_goal {
            return;
        }
        self.edit.reserve_goal = goal;
        // Growth precedes the spring; shrinking waits until it settles, unless
        // the slot never opened.
        if goal > 0.0 || self.edit.reserve.settled_at(0.0) {
            self.sync_window_bounds();
            self.sync_input_region();
        }
        self.ensure_animation();
    }

    pub(super) fn choose_done_layout(&mut self) {
        let base = self
            .effective
            .width_dips
            .or(self.settings.dock_custom_width_dips)
            .unwrap_or_else(|| self.rest_content_width_at(Instant::now()));
        self.edit.layout = DoneLayout::choose(
            base,
            (self.mon_w_dips() - 16.0).max(200.0),
            layout::is_vertical(effective_edge(&self.settings)),
            layout::themed_full_width_active(&self.settings),
        );
    }

    pub(super) fn arm_edit_hold(&mut self, item: ContentItem) {
        if self.edit.active() || item == ContentItem::Start {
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
            // A short swell on the held app confirms the latch.
            if let Some(slot) = self.pressed_idx.and_then(|idx| self.slots.get_mut(idx)) {
                slot.press_vel = slot.press_vel.max(3.0);
            }
            self.transition_edit_mode();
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
        if self.edit.removal.is_some() {
            return true;
        }
        if let Some(control) = self.edit.control_at(x, y) {
            self.edit.pressed = Some(Press { control, x, y });
            self.update_visuals();
            return true;
        }
        if let Some(next) = self.hit_scroll_button(x, y) {
            self.pressed_scroll = Some(next);
            return true;
        }
        // The whole item is the handle. A tray pin moves its entire section.
        let Some((item, rect)) = self
            .edit
            .item_at(x, y)
            .filter(|(item, _)| *item != ContentItem::Start)
        else {
            self.edit.pressed = Some(Press {
                control: Control::Empty,
                x,
                y,
            });
            return true;
        };
        let axis = layout::axis_for_edge(effective_edge(&self.settings));
        let (pill_left, _, pill_w, _) = self.live_pill_geometry();
        let (l, r) = axis.main_span(rect);
        let (l, r) = axis.phys_main_span((pill_left, pill_left + pill_w), l, r);
        let main = self.logical_main_coordinate(axis, x, y);
        let grab_offset_x = main - (l + r) * 0.5;
        match item {
            ContentItem::Widget(from_index) => {
                self.widget_drag = Some(WidgetDragState {
                    from_index,
                    origin_x: main,
                    origin_cross: if layout::is_vertical(effective_edge(&self.settings)) {
                        x
                    } else {
                        y
                    },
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
                self.pressed_idx = Some(idx);
                self.drag = Some(DragState {
                    idx,
                    start_x: main,
                    start_cross: if layout::is_vertical(effective_edge(&self.settings)) {
                        x
                    } else {
                        y
                    },
                    current_x: main,
                    grab_offset_x,
                    active: false,
                    ghost_external: false,
                    shift_at_press: false,
                    merge_target: None,
                    merge_candidate: None,
                });
            }
            ContentItem::Start => {}
        }
        self.begin_content_order_drag(item, main);
        self.ensure_animation();
        self.update_visuals();
        true
    }

    /// Pointer motion with no item drag in flight: hover and press cancel.
    pub(super) fn edit_move(&mut self, x: f32, y: f32) {
        let mut changed = false;
        if let Some(press) = self.edit.pressed.as_ref()
            && press.cancelled_by(x, y)
        {
            self.edit.pressed = None;
            changed = true;
        }
        let hovered = self.edit.item_at(x, y).map(|(item, _)| item);
        let hovered_removable = self.edit.removable_at(x, y);
        let control = self.edit.control_at(x, y);
        if hovered != self.edit.hovered
            || hovered_removable != self.edit.hovered_removable
            || control != self.edit.hovered_control
        {
            self.edit.hovered = hovered;
            self.edit.hovered_removable = hovered_removable;
            self.edit.hovered_control = control;
            changed = true;
        }
        if changed {
            self.update_visuals();
        }
    }

    pub(super) fn edit_mouse_leave(&mut self) {
        if self.edit.hovered.take().is_some()
            | self.edit.hovered_removable.take().is_some()
            | self.edit.hovered_control.take().is_some()
        {
            self.update_visuals();
        }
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
        self.release_capture(CAP_LEFT);
        match pressed.map(|press| press.control) {
            Some(Control::Empty) => {
                self.dismiss_edit_mode();
            }
            Some(control) if self.edit.control_at(x, y).as_ref() == Some(&control) => match control
            {
                Control::Done => {
                    self.dismiss_edit_mode();
                }
                Control::Remove(item) if self.edit.removal.is_none() => {
                    self.edit.removal = Some(Removal {
                        item,
                        start: Instant::now(),
                        progress: 0.0,
                    });
                }
                Control::Remove(_) | Control::Empty => {}
            },
            _ => {}
        }
        self.sync_edit_reserve();
        self.ensure_animation();
        self.update_visuals();
        true
    }

    pub(super) fn step_edit_mode(&mut self, now: Instant) -> bool {
        if !self.edit.moving() {
            self.edit.last_step = None;
            return false;
        }
        let dt = self.edit.last_step.map_or(1.0 / 60.0, |last| {
            now.saturating_duration_since(last).as_secs_f32()
        });
        self.edit.last_step = Some(now);
        let animate = self.animations_effective();
        self.edit.step(dt, animate);
        if !self.edit.active() && self.edit.chrome.value == 0.0 && self.edit.reserve.value == 0.0 {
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
    /// Window span held for Done: the full slot from the moment it starts to
    /// grow until it has fully collapsed again.
    pub(super) fn edit_window_reserve(&self) -> f32 {
        if self.edit.reserve_goal > 0.0 || self.edit.reserve.value > 0.0 {
            self.edit.layout.span
        } else {
            0.0
        }
    }

    pub(super) fn commit_widget_removal(&mut self) -> RemovalCommit {
        let Some(r) = self.edit.removal.as_ref().filter(|r| r.progress >= 1.0) else {
            return RemovalCommit::None;
        };
        let item = r.item.clone();
        self.edit.removal = None;
        if self.size_settle_pending {
            self.cancel_size_settle();
        }
        match item {
            RemovableItem::PinnedApp {
                slot_index,
                key,
                pin_target,
                ..
            } => {
                let resolved_idx = self
                    .slots
                    .iter()
                    .position(|slot| slot.key == key)
                    .unwrap_or(slot_index);
                self.set_dock_pin(resolved_idx, &pin_target, false);
                RemovalCommit::AlreadySaved
            }
            other => {
                let accounts = self.email_accounts();
                if apply_item_removal(&mut self.settings, &accounts, &other) {
                    RemovalCommit::SettingsMutated
                } else {
                    RemovalCommit::None
                }
            }
        }
    }

    pub(super) fn removal_gap(&self, before: f32, spacing: f32) -> f32 {
        let Some(r) = self.edit.removal.as_ref() else {
            return 0.0;
        };
        let RemovableItem::Widget(id) = &r.item else {
            return 0.0;
        };
        let Some(w) = self.widget_visuals.iter().find(|w| w.id == *id) else {
            return 0.0;
        };
        removal_gap_for(
            r,
            self.widget_main_size(w),
            spacing,
            before,
            self.widget_visuals.len(),
        )
    }

    pub(super) fn app_or_stack_removal_gap(&self) -> f32 {
        let Some(r) = self.edit.removal.as_ref() else {
            return 0.0;
        };
        let base = self.size_profile().cell;
        match &r.item {
            RemovableItem::PinnedApp { running: false, .. } => r.gap(base, self.slot_gap()),
            RemovableItem::Group { .. } => r.gap(base, self.slot_gap()),
            RemovableItem::Stack { .. } => r.gap(base, self.widget_gap()),
            _ => 0.0,
        }
    }

    pub(super) fn close_widget_gap(&self, cells: &mut [ContentCell]) {
        let Some(r) = self.edit.removal.as_ref() else {
            return;
        };
        if !r.item.collapses_cell() {
            return;
        }
        let mut delta = 0.0;
        for cell in cells {
            let (l, rgt) = cell.axis.main_span(cell.rect);
            let (top, bottom) = cell.axis.cross_span(cell.rect);
            let matches_removed = match (&r.item, cell.item) {
                (RemovableItem::Widget(id), ContentItem::Widget(index)) => {
                    self.widget_visuals[index].id == *id
                }
                (RemovableItem::PinnedApp { key, .. }, ContentItem::App(index)) => {
                    self.slots.get(index).is_some_and(|slot| slot.key == *key)
                }
                (
                    RemovableItem::Group {
                        slot_index,
                        group_id,
                        ..
                    },
                    ContentItem::App(index),
                ) => {
                    index == *slot_index
                        || self
                            .slots
                            .get(index)
                            .is_some_and(|slot| slot.group_id.eq_ignore_ascii_case(group_id))
                }
                (RemovableItem::Stack { path }, ContentItem::Stack(index)) => self
                    .stack_visuals
                    .get(index)
                    .is_some_and(|stack| stack.path.eq_ignore_ascii_case(path)),
                (RemovableItem::Tray, ContentItem::Tray) => true,
                _ => false,
            };
            if matches_removed {
                let spacing = match cell.item {
                    ContentItem::App(_) => self.slot_gap(),
                    _ => self.widget_gap(),
                };
                delta = r.gap(rgt - l, spacing);
            } else if delta > 0.0 {
                cell.rect = cell.axis.rect(l - delta, top, rgt - delta, bottom);
            }
        }
    }

    pub(super) fn close_widget_gap_placed(&self, cells: &mut [layout::PlacedCell]) {
        let Some(r) = self.edit.removal.as_ref() else {
            return;
        };
        let mut delta = 0.0;
        for cell in cells {
            let (l, rgt) = cell.axis.main_span(cell.rect);
            let (top, bottom) = cell.axis.cross_span(cell.rect);
            let matches_removed = match (&r.item, cell.item) {
                (RemovableItem::Widget(id), ContentItem::Widget(index)) => {
                    self.widget_visuals[index].id == *id
                }
                (RemovableItem::PinnedApp { key, .. }, ContentItem::App(index)) => {
                    self.slots.get(index).is_some_and(|slot| slot.key == *key)
                }
                (
                    RemovableItem::Group {
                        slot_index,
                        group_id,
                        ..
                    },
                    ContentItem::App(index),
                ) => {
                    index == *slot_index
                        || self
                            .slots
                            .get(index)
                            .is_some_and(|slot| slot.group_id.eq_ignore_ascii_case(group_id))
                }
                (RemovableItem::Stack { path }, ContentItem::Stack(index)) => self
                    .stack_visuals
                    .get(index)
                    .is_some_and(|stack| stack.path.eq_ignore_ascii_case(path)),
                (RemovableItem::Tray, ContentItem::Tray) => true,
                _ => false,
            };
            if matches_removed {
                let spacing = match cell.item {
                    ContentItem::App(_) => self.slot_gap(),
                    _ => self.widget_gap(),
                };
                delta = r.gap(rgt - l, spacing);
            } else if delta > 0.0 {
                cell.rect = cell.axis.rect(l - delta, top, rgt - delta, bottom);
            }
        }
    }
}

/// The last widget also takes the lead gap before the widget section with it.
fn removal_gap_for(r: &Removal, size: f32, spacing: f32, before: f32, widgets: usize) -> f32 {
    let lead = if widgets == 1 { before } else { 0.0 };
    r.gap(size, spacing + lead)
}

/// A lifted widget centered on its displayed main-axis `center` and raised
/// inward by `lift` (`0.0` resting to `1.0` fully lifted), in every mode.
pub(super) fn dragged_widget_rect(
    axis: DockAxis,
    edge: DockEdge,
    rect: DipRect,
    center: f32,
    lift: f32,
    sm: &ScrollMetrics,
) -> DipRect {
    let (l, r) = axis.main_span(rect);
    let (t, b) = axis.cross_span(rect);
    let width = r - l;
    let start = (center - width * 0.5).clamp(sm.vp_left, (sm.vp_right - width).max(sm.vp_left));
    let lift = EDIT_LIFT_DIPS * lift * layout::bounce_direction(edge);
    axis.rect(start, t + lift, start + width, b + lift)
}

/// Remove badge on the item's leading, inward corner. It overhangs by 1 DIP
/// on both axes when the window has inward headroom, and otherwise sits fully
/// inside the corner and appears only on hover.
#[derive(Clone, Copy, Debug)]
struct Badge {
    x: f32,
    y: f32,
    radius: f32,
    hover_only: bool,
}

impl Badge {
    #[cfg(test)]
    fn new(rect: DipRect, edge: DockEdge, overhang: f32, scale: f32, dpi: f32) -> Self {
        Self::new_for_dir(rect, edge, overhang, scale, dpi, false)
    }

    fn new_for_dir(
        rect: DipRect,
        edge: DockEdge,
        overhang: f32,
        scale: f32,
        dpi: f32,
        rtl_horizontal: bool,
    ) -> Self {
        let axis = layout::axis_for_edge(edge);
        let (main_start, main_end) = axis.main_span(rect);
        let (cross_start, cross_end) = axis.cross_span(rect);
        let inward = layout::bounce_direction(edge);
        let inward_edge = if inward < 0.0 { cross_start } else { cross_end };
        let hover_only = overhang < BADGE_MIN_OVERHANG;
        // Seat the remove badge tightly inside the top-right (LTR) or top-left
        // (RTL) corner of its own card so it never clips the dock edge or
        // overlaps widget text (e.g. percentages).
        let radius = BADGE_RADIUS * 0.85 * scale;
        let inset = radius + 1.0;
        let main = if rtl_horizontal && axis == layout::DockAxis::Horizontal {
            (main_start + inset).min(main_end - radius)
        } else {
            (main_end - inset).max(main_start + radius)
        };
        let cross = inward_edge - inward * inset;
        let (cx, cy) = axis.point(main, cross);
        // Snap the surface origin just once. Hit testing uses this same center.
        let snap = |v: f32| ((v - radius) * dpi).round() / dpi + radius;
        Self {
            x: snap(cx),
            y: snap(cy),
            radius,
            hover_only,
        }
    }

    fn contains(self, x: f32, y: f32) -> bool {
        self.radius > 0.0 && (x - self.x).hypot(y - self.y) <= BADGE_HIT_RADIUS
    }
}

#[cfg(test)]
mod tests;
