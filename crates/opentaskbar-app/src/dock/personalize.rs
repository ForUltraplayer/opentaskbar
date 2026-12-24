//! Dock side of the opt-in chip personalization: conditional visibility, rotating groups,
//! hover expansion and per-widget glass.
//!
//! Nothing here runs on its own clock while the features are unused. Rules are checked on
//! the existing widget poll, and a rotation or an expansion is one deadline in the dock's
//! shared wake scheduler. A turn repaints one chip; it does not animate frame by frame.
use super::wake_scheduler::WakeSource;
use super::*;
use opentaskbar_core::settings::{
    RuleBattery, VisibilityInputs, WidgetGroup, rotated_chip, rotation_slots,
};
use opentaskbar_ui::chip_look::TailAction;
use std::cell::RefCell;
use std::collections::BTreeSet;

/// Pointer rest before a chip expands, so sweeping across the dock moves nothing.
const EXPAND_DELAY: Duration = Duration::from_millis(280);
/// Grace before it collapses, so crossing the gap to a neighbour does not flicker.
const COLLAPSE_DELAY: Duration = Duration::from_millis(120);
/// How soon a turn that was due during an interaction is tried again.
const ROTATION_RETRY: Duration = Duration::from_secs(2);
/// Smallest room an expanded chip keeps for itself. A dock too crowded for it drops the
/// details, so the chip's own controls stay usable.
const BODY_MIN_DIPS: f32 = 48.0;
/// One notch of a mouse wheel (`WHEEL_DELTA`).
const WHEEL_NOTCH: i32 = 120;

/// What this dock currently does with the user's personalization. Never saved.
#[derive(Default)]
pub(crate) struct PersonalState {
    /// Chips a visibility rule hides right now.
    hidden: BTreeSet<String>,
    /// The rules ran at least once, so a chip that is not in `hidden` was really visible.
    rules_checked: bool,
    /// Shown member per rotating group; `None` shows the first one.
    shown: Vec<Option<String>>,
    groups: Vec<GroupState>,
    /// Order token of each group's place while at least two of its members are live.
    /// Written whenever the strip is listed.
    places: RefCell<Vec<Option<String>>>,
    /// Chip the pointer or the keyboard focus wants expanded; `None` collapses.
    expand_target: Option<String>,
    /// Chip without room to expand: its details are in its tooltip instead.
    detail_tip: Option<String>,
    /// The pointer is over a control of the hovered chip.
    over_control: bool,
    /// Hover zone of the button the keyboard reached inside the focused chip.
    button: Option<u8>,
    wheel_remainder: i32,
}

#[derive(Clone, Copy, Default)]
struct GroupState {
    next_at: Option<Instant>,
    /// Widest member so far. The group keeps it, so the dock stays still between turns.
    width: f32,
}

impl PersonalState {
    /// New settings: groups start over only when they changed, sizes always.
    pub(crate) fn settings_changed(&mut self, groups_changed: bool) {
        if groups_changed {
            self.shown.clear();
            self.groups.clear();
        }
        for group in &mut self.groups {
            group.width = 0.0;
        }
        self.rules_checked = false;
    }

    /// Notes whether the pointer is over a chip's own control. Returns whether that changed.
    pub(crate) fn set_over_control(&mut self, over_control: bool) -> bool {
        std::mem::replace(&mut self.over_control, over_control) != over_control
    }

    /// Whether the tooltip of chip `id` lists the details the chip has no room for.
    pub(crate) fn details_in_tooltip(&self, id: &str) -> bool {
        self.detail_tip.as_deref() == Some(id)
    }

    fn fit_groups(&mut self, count: usize) {
        self.shown.resize(count, None);
        self.groups.resize(count, GroupState::default());
    }
}

/// Button the arrow key `vk` reaches from `focused`, among `buttons` from left to right.
/// `None` leaves the key to the dock, so an arrow past the last button goes to the next chip.
fn button_after_key(buttons: &[u8], focused: Option<u8>, vk: u16) -> Option<u8> {
    let at = focused.and_then(|zone| buttons.iter().position(|button| *button == zone));
    let next = match (vk, at) {
        (VK_DOWN, None) => 0,
        (VK_DOWN, Some(at)) => at,
        (VK_LEFT, Some(at)) => at.checked_sub(1)?,
        (VK_RIGHT, Some(at)) => at + 1,
        _ => return None,
    };
    buttons.get(next).copied()
}

/// Width of the chip itself when `tail` of its `width` belongs to expanded details. The
/// painter and the hit tests share it.
pub(crate) fn chip_body_width(width: f32, tail: f32) -> f32 {
    let body = width - tail;
    if tail > 0.0 && body >= BODY_MIN_DIPS {
        body
    } else {
        width
    }
}

/// Saved-order token of a widget chip.
pub(crate) fn widget_order_token(id: &str) -> String {
    format!("widget:{}", settings::canonical_widget_order_id(id))
}

/// The fill the user chose for a chip. High contrast keeps the system colours.
pub(crate) fn chip_glass(id: &str, settings: &DockSettings) -> Option<dcomp::ChipGlass> {
    let glass = settings.widget_personal(id)?.glass.as_ref()?;
    if win32::forced_colors_enabled() {
        return None;
    }
    dcomp::ChipGlass::from_settings(glass)
}

/// Light or dark variant of a chip, following its own fill when it has one.
pub(crate) fn chip_is_dark(id: &str, settings: &DockSettings, dock_is_dark: bool) -> bool {
    chip_glass(id, settings).map_or(dock_is_dark, |glass| glass.is_dark(dock_is_dark))
}

/// Spec of a dock chip with the user's layout, expansion and glass applied.
pub(crate) fn dock_spec_for(
    runtime: &WidgetRuntime,
    id: &str,
    settings: &DockSettings,
    dock_is_dark: bool,
) -> dcomp::WidgetChipSpec {
    let is_dark = chip_is_dark(id, settings, dock_is_dark);
    if layout::is_vertical(effective_edge(settings)) {
        // A cell of a vertical dock has room for one value and keeps its own summary.
        runtime.chip_spec(id, settings, is_dark)
    } else {
        runtime.dock_chip_spec(id, settings, is_dark)
    }
}

/// Whether a chip can take over another chip's visual. Chips that own extra layers or
/// animation state need the regular rebuild.
fn shares_plain_visual(id: &str) -> bool {
    !matches!(
        registry::canonical_widget_id(id),
        "media" | "awake" | "powermode" | "bluetoothbattery"
    ) && widgets::LivePlatform::from_widget_id(id).is_none()
}

/// When a group shows its next member; a manual group never does.
fn next_turn(now: Instant, group: &WidgetGroup) -> Option<Instant> {
    (group.interval_seconds > 0)
        .then(|| now + Duration::from_secs(u64::from(group.interval_seconds)))
}

/// Adds a wheel delta to the unfinished notch. A change of direction starts over, so a
/// small overshoot on a precision wheel never turns the group back.
fn wheel_turn(remainder: i32, delta: i16) -> (i32, i32) {
    let delta = i32::from(delta);
    let total = if remainder.signum() * delta.signum() < 0 {
        delta
    } else {
        remainder + delta
    };
    (total / WHEEL_NOTCH, total % WHEEL_NOTCH)
}

/// A PC without a battery counts as full and plugged in, so its battery rules are decided.
fn rule_battery() -> RuleBattery {
    let battery = widgets::telemetry::sample_battery();
    RuleBattery {
        percent: u8::try_from(battery.percent).unwrap_or(100).min(100),
        plugged_in: battery.on_ac || !battery.has_battery,
    }
}

fn local_minute_of_day() -> u16 {
    let mut now = windows_sys::Win32::Foundation::SYSTEMTIME::default();
    // SAFETY: GetLocalTime fills the SYSTEMTIME on the stack.
    unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&raw mut now) };
    now.wHour * 60 + now.wMinute
}

impl DockState {
    pub(crate) fn dock_spec(&self, id: &str) -> dcomp::WidgetChipSpec {
        dock_spec_for(&self.widget_runtime, id, &self.settings, self.is_dark)
    }

    /// Applies the visibility rules and reduces every rotating group to its shown member.
    /// Edit mode lists hidden chips too: they could not be moved or removed otherwise.
    pub(super) fn personalized_widgets(
        &self,
        mut chips: Vec<widgets::WidgetDescriptorHandle>,
    ) -> Vec<widgets::WidgetDescriptorHandle> {
        if !self.edit.active() {
            self.drop_hidden(&mut chips);
        }
        let mut places = self.personal.places.borrow_mut();
        places.clear();
        let groups = &self.settings.personalization.groups;
        if groups.is_empty() {
            return chips;
        }
        places.resize(groups.len(), None);
        let ids: Vec<&str> = chips.iter().map(|chip| chip.id.as_ref()).collect();
        rotation_slots(&ids, groups, &self.personal.shown)
            .into_iter()
            .map(|slot| {
                if let Some(group) = slot.group {
                    places[group] = Some(widget_order_token(ids[slot.anchor]));
                }
                chips[slot.chip].clone()
            })
            .collect()
    }

    fn drop_hidden(&self, chips: &mut Vec<widgets::WidgetDescriptorHandle>) {
        if !self.personal.hidden.is_empty() {
            chips.retain(|chip| {
                let id: &str = chip.id.as_ref();
                !self.personal.hidden.contains(id)
            });
        }
    }

    /// Rotating group and saved place of each listed chip; empty without a rotating group.
    pub(super) fn rotation_places(
        &self,
        active: &[widgets::WidgetDescriptorHandle],
    ) -> Vec<Option<(usize, String)>> {
        let places = self.personal.places.borrow();
        if places.iter().all(Option::is_none) {
            return Vec::new();
        }
        let mut taken = vec![false; places.len()];
        active
            .iter()
            .map(|chip| {
                let group = self.settings.widget_group_index(chip.id.as_ref())?;
                let token = places.get(group)?.clone()?;
                // A chip routed here from another dock may belong to the same group.
                (!std::mem::replace(&mut taken[group], true)).then_some((group, token))
            })
            .collect()
    }

    /// Keeps the group and the saved place of every chip current without a rebuild.
    pub(super) fn adopt_rotation_places(&mut self, places: &[Option<(usize, String)>]) {
        if places.is_empty()
            && self
                .widget_visuals
                .iter()
                .all(|widget| widget.rotation_group.is_none())
        {
            return;
        }
        let mut moved = false;
        for (index, widget) in self.widget_visuals.iter_mut().enumerate() {
            let place = places.get(index).and_then(Option::as_ref);
            widget.rotation_group = place.map(|(group, _)| *group);
            let token = place.map_or_else(
                || widget_order_token(&widget.id),
                |(_, token)| token.clone(),
            );
            if widget.order_token != token {
                widget.order_token = token;
                moved = true;
            }
        }
        if moved {
            *self.tray_order_cache.get_mut() = None;
        }
    }

    /// Lets the next member of a group take over the visual of the previous one, so a turn
    /// repaints one chip instead of rebuilding the visual tree. Returns `false` and leaves
    /// everything alone when any other difference needs the rebuild.
    pub(super) fn swap_rotated_chips(
        &mut self,
        active: &[widgets::WidgetDescriptorHandle],
        places: &[Option<(usize, String)>],
    ) -> bool {
        if places.is_empty() || self.widget_visuals.len() != active.len() {
            return false;
        }
        let swappable =
            self.widget_visuals
                .iter()
                .zip(active)
                .zip(places)
                .all(|((widget, chip), place)| {
                    let id: &str = chip.id.as_ref();
                    widget.id == id
                        || (widget.rotation_group.is_some()
                            && widget.rotation_group == place.as_ref().map(|(group, _)| *group)
                            && !widget.pulsing
                            && shares_plain_visual(&widget.id)
                            && shares_plain_visual(id))
                });
        if !swappable {
            return false;
        }
        for (widget, chip) in self.widget_visuals.iter_mut().zip(active) {
            let id: &str = chip.id.as_ref();
            if widget.id == id {
                continue;
            }
            let previous = std::mem::replace(&mut widget.id, id.to_owned());
            widget.last_key.clear();
            if self.hovered_widget.as_deref() == Some(previous.as_str()) {
                self.hovered_widget = Some(id.to_owned());
                self.hovered_widget_sub = None;
            }
            if self.pressed_widget.as_deref() == Some(previous.as_str()) {
                self.pressed_widget = None;
            }
        }
        true
    }

    /// A rotating group is as wide as its widest member so far.
    pub(super) fn hold_group_widths(&mut self, widths: &mut [f32]) {
        for (widget, width) in self.widget_visuals.iter().zip(widths) {
            let Some(group) = widget.rotation_group else {
                continue;
            };
            let count = self.settings.personalization.groups.len();
            self.personal.fit_groups(count);
            let Some(state) = self.personal.groups.get_mut(group) else {
                continue;
            };
            // An expanded chip is wide for a moment only.
            if self.widget_runtime.expanded_chip.as_deref() != Some(widget.id.as_str()) {
                state.width = state.width.max(*width);
            }
            *width = width.max(state.width);
        }
    }

    // --- Conditional visibility -------------------------------------------------

    /// Checks the rules against what the last poll left in memory. Runs only on that poll
    /// and starts none of its own. Returns `true` when a chip appeared or disappeared.
    pub(super) fn evaluate_visibility_rules(&mut self) -> bool {
        if !self.settings.personalization.has_rules() {
            self.personal.rules_checked = false;
            return !std::mem::take(&mut self.personal.hidden).is_empty();
        }
        let battery = self
            .settings
            .personalization
            .widgets
            .values()
            .filter_map(|widget| widget.rule)
            .any(|rule| rule.when.uses_battery())
            .then(rule_battery);
        let minute_of_day = local_minute_of_day();
        let first = !std::mem::replace(&mut self.personal.rules_checked, true);
        let mut hidden = BTreeSet::new();
        for chip in self.expanded_dock_widgets() {
            let id: &str = chip.id.as_ref();
            let Some(rule) = self
                .settings
                .widget_personal(id)
                .and_then(|widget| widget.rule)
            else {
                continue;
            };
            let reading = if rule.when.uses_chip() {
                let spec = self
                    .widget_runtime
                    .chip_spec(id, &self.settings, self.is_dark);
                widgets::personalize::chip_reading(id, &spec)
            } else {
                widgets::personalize::ChipReading::default()
            };
            let inputs = VisibilityInputs {
                value_percent: reading.percent,
                active: reading.active,
                battery,
                minute_of_day,
            };
            let was_visible = !self.personal.hidden.contains(id);
            // A chip never disappears from under the pointer or the keyboard focus.
            let stays = rule.is_met(&inputs, was_visible && !first)
                || (was_visible && self.chip_in_use(id));
            if !stays {
                hidden.insert(id.to_owned());
            }
        }
        if hidden == self.personal.hidden {
            return false;
        }
        self.personal.hidden = hidden;
        // The strip got longer or shorter: route the overflow again on the next pass.
        self.overflow_last_check = None;
        true
    }

    /// Whether edit mode has to list chips again that a rule hides.
    pub(super) fn has_hidden_chips(&self) -> bool {
        !self.personal.hidden.is_empty()
    }

    fn focused_chip(&self) -> Option<&WidgetVisual> {
        self.widget_visuals.get(self.focused_chip_index()?)
    }

    fn focused_chip_index(&self) -> Option<usize> {
        let token = self.keyboard_focus.as_deref()?;
        self.widget_visuals
            .iter()
            .position(|widget| widget.order_token == token)
    }

    fn chip_in_use(&self, id: &str) -> bool {
        self.hovered_widget.as_deref() == Some(id)
            || self.pressed_widget.as_deref() == Some(id)
            || self.focused_chip().is_some_and(|widget| widget.id == id)
    }

    // --- Rotating groups --------------------------------------------------------

    /// Arms one wake for the next turn while the dock is on screen, or cancels it.
    pub(crate) fn sync_rotation_timer(&mut self) {
        let source = WakeSource::WidgetRotation;
        let count = self.settings.personalization.groups.len();
        if count == 0 && !self.wakes.contains(source) {
            return;
        }
        self.personal.fit_groups(count);
        let on_screen = self.widget_anim_gate_open();
        let now = Instant::now();
        for (index, group) in self.settings.personalization.groups.iter().enumerate() {
            let shown = on_screen
                && self
                    .widget_visuals
                    .iter()
                    .any(|widget| widget.rotation_group == Some(index));
            let state = &mut self.personal.groups[index];
            // A group that comes back on screen starts a full turn.
            state.next_at = if shown {
                state.next_at.or_else(|| next_turn(now, group))
            } else {
                None
            };
        }
        match self
            .personal
            .groups
            .iter()
            .filter_map(|group| group.next_at)
            .min()
        {
            Some(next) => self.wakes.set_at(source, next),
            None => self.wakes.cancel(source),
        }
        self.arm_wake_timer();
    }

    /// `WakeSource::WidgetRotation`: every group whose turn has come shows its next member.
    pub(crate) fn tick_rotation(&mut self) {
        if self.widget_anim_gate_open() {
            let now = Instant::now();
            let busy = self.interaction_locked()
                || self.is_animating()
                || dynamic_island::is_modal_flyout_active();
            let mut turned = false;
            for index in 0..self.personal.groups.len() {
                let due = self.personal.groups[index]
                    .next_at
                    .is_some_and(|at| at <= now + WakeSource::WidgetRotation.slack());
                if !due {
                    continue;
                }
                let in_use = self
                    .widget_visuals
                    .iter()
                    .find(|widget| widget.rotation_group == Some(index))
                    .is_some_and(|widget| self.chip_in_use(&widget.id));
                if busy || in_use {
                    self.personal.groups[index].next_at = Some(now + ROTATION_RETRY);
                } else {
                    turned |= self.advance_group(index, false);
                }
            }
            if turned {
                self.show_turned_chips();
            }
        }
        self.sync_rotation_timer();
    }

    /// Selects the next or previous live member of a group. Nothing is painted here.
    fn advance_group(&mut self, index: usize, backwards: bool) -> bool {
        let mut chips = self.expanded_dock_widgets();
        self.drop_hidden(&mut chips);
        let ids: Vec<&str> = chips.iter().map(|chip| chip.id.as_ref()).collect();
        let shown = self
            .widget_visuals
            .iter()
            .find(|widget| widget.rotation_group == Some(index))
            .map(|widget| widget.id.as_str());
        let Some(group) = self.settings.personalization.groups.get(index) else {
            return false;
        };
        let next = rotated_chip(&ids, group, shown, backwards).map(str::to_owned);
        let next_at = next_turn(Instant::now(), group);
        let count = self.settings.personalization.groups.len();
        self.personal.fit_groups(count);
        self.personal.groups[index].next_at = next_at;
        if next.is_none() {
            return false;
        }
        self.personal.shown[index] = next;
        true
    }

    fn show_turned_chips(&mut self) {
        let _ = self.refresh_widgets_interaction();
        self.tooltip_cache = None;
        self.update_visuals();
    }

    /// Mouse wheel over a rotating group. Returns `true` when the wheel belongs to it.
    pub(crate) fn rotate_group_by_wheel(&mut self, id: &str, delta: i16) -> bool {
        let Some(group) = self
            .widget_visuals
            .iter()
            .find(|widget| widget.id == id)
            .and_then(|widget| widget.rotation_group)
        else {
            return false;
        };
        let (turns, remainder) = wheel_turn(self.personal.wheel_remainder, delta);
        self.personal.wheel_remainder = remainder;
        if turns != 0 && self.advance_group(group, turns > 0) {
            self.show_turned_chips();
            self.sync_rotation_timer();
        }
        true
    }

    /// Page Up / Page Down on a focused rotating group. The new member is announced.
    pub(crate) fn rotate_focused_group(&mut self, backwards: bool) {
        let Some((group, token)) = self
            .focused_chip()
            .and_then(|widget| Some((widget.rotation_group?, widget.order_token.clone())))
        else {
            return;
        };
        self.drop_chip_button();
        if self.advance_group(group, backwards) {
            self.show_turned_chips();
            self.sync_rotation_timer();
            self.accessible
                .borrow()
                .announce_focus(self.hwnd as HWND, &token);
        }
    }

    // --- Hover expansion ---------------------------------------------------------

    /// Whether the user arranged the parts of chip `id` on this dock. A vertical dock keeps
    /// its own cells.
    pub(crate) fn chip_is_arranged(&self, id: &str) -> bool {
        !layout::is_vertical(effective_edge(&self.settings))
            && widgets::personalize::has_layout(&self.settings, id)
    }

    /// Width in chip DIPs of the chip itself, without the details that follow it.
    pub(crate) fn chip_body_dips(&self, index: usize, width: f32) -> f32 {
        let tail = self
            .widget_visuals
            .get(index)
            .map_or(0.0, |widget| widget.tail_dips);
        chip_body_width(width, tail / self.widget_fit_scale())
    }

    /// [`Self::chip_body_dips`], or `None` when `x` is on the details, which have no controls.
    pub(crate) fn chip_body_at(&self, index: usize, width: f32, x: f32) -> Option<f32> {
        let body = self.chip_body_dips(index, width);
        (body >= width || x <= body).then_some(body)
    }

    /// Button after chip `index` at `x`, for a chip `width` wide; both in chip DIPs.
    pub(crate) fn tail_action_at(&self, index: usize, width: f32, x: f32) -> Option<TailAction> {
        let id = self.widget_visuals.get(index)?.id.as_str();
        // Only these chips have buttons there. Building a spec for the others is wasted.
        if !widgets::personalize::has_closed_tail(&self.settings, id) {
            return None;
        }
        let body = self.chip_body_dips(index, width);
        let spec = self.dock_spec(id);
        (body < width)
            .then(|| spec.tail()?.action_at(x - body, width - body))
            .flatten()
    }

    /// Runs a button after chip `id`.
    pub(crate) fn press_tail_action(
        &mut self,
        id: &str,
        action: TailAction,
    ) -> widgets::DirectClickOutcome {
        if action != TailAction::Expand {
            return if widgets::widget_screenshot::handle_tail_action(action) {
                widgets::DirectClickOutcome::Handled
            } else {
                widgets::DirectClickOutcome::Failed
            };
        }
        // A click does not wait for the hover delay.
        self.tick_chip_expand();
        if self.widget_runtime.expanded_chip.as_deref() == Some(id) {
            widgets::DirectClickOutcome::Handled
        } else {
            // The dock is too crowded: the same actions are in the widget's own panel.
            widgets::DirectClickOutcome::OpenFlyout
        }
    }

    // --- Buttons under the keyboard focus -------------------------------------------

    /// Buttons of chip `index` the keyboard can reach, left to right: hover zone and edges
    /// in chip DIPs. Empty for a chip that acts as a whole.
    fn chip_buttons(&self, index: usize) -> Vec<(u8, (f32, f32))> {
        let Some(widget) = self.widget_visuals.get(index) else {
            return Vec::new();
        };
        if layout::is_vertical(effective_edge(&self.settings)) {
            return Vec::new();
        }
        let width = widget.width_dips / self.widget_fit_scale();
        let body = self.chip_body_dips(index, width);
        match registry::canonical_widget_id(&widget.id) {
            "quicksettings" => {
                let order = self.settings.quick_settings_order();
                let zones = layout::quick_settings_layout(body, &order).zones;
                layout::quick_settings_drawn_zones(&order)
                    .into_iter()
                    .map(|zone| (zone, zones[usize::from(zone)]))
                    .collect()
            }
            "screenshot" if body < width => {
                let spec = self.dock_spec(&widget.id);
                let Some(tail) = spec.tail() else {
                    return Vec::new();
                };
                tail.actions
                    .iter()
                    // The focus alone already opens the details.
                    .filter(|action| **action != TailAction::Expand)
                    .filter_map(|action| {
                        let (left, right) = tail.action_bounds(*action, width - body)?;
                        Some((action.zone(), (body + left, body + right)))
                    })
                    .collect()
            }
            _ => Vec::new(),
        }
    }

    /// Hover zone of the button the keyboard is on in chip `id`.
    pub(crate) fn focused_button(&self, id: &str) -> Option<u8> {
        let zone = self.personal.button?;
        self.focused_chip()
            .is_some_and(|widget| widget.id == id)
            .then_some(zone)
    }

    /// Edges of the focused button in dock DIPs from the left end of its chip.
    pub(crate) fn focused_button_span(&self) -> Option<(f32, f32)> {
        let zone = self.personal.button?;
        let fit = self.widget_fit_scale();
        self.chip_buttons(self.focused_chip_index()?)
            .into_iter()
            .find_map(|(button, (left, right))| {
                (button == zone).then_some((left * fit, right * fit))
            })
    }

    /// Arrow keys inside the focused chip: Down enters its buttons, Left and Right step
    /// through them as they are drawn and Up returns to the chip. Returns `false` when the
    /// key belongs to the dock.
    pub(crate) fn step_chip_button(&mut self, vk: u16) -> bool {
        if vk == VK_UP {
            return self.leave_chip_buttons();
        }
        if !matches!(vk, VK_LEFT | VK_RIGHT | VK_DOWN) {
            return false;
        }
        let Some(index) = self.focused_chip_index() else {
            return false;
        };
        let buttons: Vec<u8> = self
            .chip_buttons(index)
            .into_iter()
            .map(|(zone, _)| zone)
            .collect();
        let Some(zone) = button_after_key(&buttons, self.personal.button, vk) else {
            return false;
        };
        self.focus_chip_button(Some(zone));
        true
    }

    /// Returns the keyboard from a button to its chip.
    pub(crate) fn leave_chip_buttons(&mut self) -> bool {
        let inside = self.personal.button.is_some() && self.focused_chip_index().is_some();
        if inside {
            self.focus_chip_button(None);
        }
        inside
    }

    fn focus_chip_button(&mut self, zone: Option<u8>) {
        if self.personal.button == zone {
            return;
        }
        self.personal.button = zone;
        if let Some(index) = self.focused_chip_index() {
            self.paint_dock_widget_chip(index);
        }
        self.tooltip_cache = None;
        self.update_visuals();
        if let Some(token) = self.keyboard_focus.as_deref() {
            self.accessible
                .borrow()
                .announce_focus(self.hwnd as HWND, token);
        }
    }

    /// Forgets the button before the keyboard focus moves away from its chip.
    pub(crate) fn drop_chip_button(&mut self) {
        if self.personal.button.take().is_some()
            && let Some(index) = self.focused_chip_index()
        {
            self.paint_dock_widget_chip(index);
        }
    }

    /// Whether a point in chip DIPs is on a control of a chip that may expand. Expanding
    /// recentres the dock, which would move the control away from the pointer.
    pub(crate) fn on_chip_control(
        &self,
        index: usize,
        (x, y): (f32, f32),
        (width, height): (f32, f32),
    ) -> bool {
        let Some(id) = self
            .widget_visuals
            .get(index)
            .map(|widget| widget.id.as_str())
        else {
            return false;
        };
        let expands = self
            .settings
            .widget_personal(id)
            .is_some_and(|widget| widget.expand);
        if !expands || layout::is_vertical(effective_edge(&self.settings)) {
            return false;
        }
        let Some(width) = self.chip_body_at(index, width, x) else {
            return false;
        };
        match registry::canonical_widget_id(id) {
            // Nothing but buttons: the keyboard focus expands them, and Screenshot has a
            // button for it.
            "quicksettings" | "screenshot" => true,
            "media" => {
                let settings = &self.settings;
                let snap = self.widget_runtime.media_snapshot();
                let has_media = !snap.title.is_empty();
                widgets::media_button_at(settings, width, height, has_media, x).is_some()
                    || widgets::media_art_at(settings, &snap, width, height, x)
                    || widgets::media_seek_bar_at(settings, &snap, (width, height), (x, y))
                        .is_some()
            }
            "awake" => {
                !self.widget_runtime.awake.is_active()
                    && opentaskbar_ui::chip_look::awake_switch_bounds(width, height)
                        .is_some_and(|(l, t, r, b)| (l..r).contains(&x) && (t..b).contains(&y))
            }
            _ => false,
        }
    }

    /// Chip with the keyboard focus that needs the tooltip while nothing is hovered: for
    /// its details, or for the name of the button the focus is on.
    pub(super) fn focused_tip(&self) -> Option<String> {
        let hovering = self.hovered_widget.is_some()
            || self.hovered_shell.is_some()
            || self.hovered_idx.is_some();
        let widget = self.focused_chip().filter(|_| !hovering)?;
        (self.personal.button.is_some() || self.personal.details_in_tooltip(&widget.id))
            .then(|| widget.id.clone())
    }

    /// Chip that should be expanded now, and whether the keyboard asks for it.
    fn wanted_expansion(&self) -> Option<(String, bool)> {
        // A press alone keeps the chip as it is: collapsing now would move the release
        // away from it. Only a real drag or resize collapses.
        let dragging = self.widget_drag.is_some_and(|drag| drag.active)
            || self.content_order_drag.is_some()
            || self.resize_drag.is_some()
            || self.edit.active();
        if dragging {
            return None;
        }
        let (id, keyboard) = match self.focused_chip() {
            Some(widget) => (widget.id.as_str(), true),
            None => (self.hovered_widget.as_deref()?, false),
        };
        if !self.settings.widget_personal(id)?.expand {
            return None;
        }
        // The pointer is about to press a button: a closed chip stays as it is.
        if !keyboard
            && self.personal.over_control
            && self.widget_runtime.expanded_chip.as_deref() != Some(id)
        {
            return None;
        }
        // Hovering this widget already opens its flyout.
        let opens_flyout = !keyboard
            && self.settings.widget_flyout_trigger
                == opentaskbar_core::settings::WidgetFlyoutTrigger::Hover
            && widget_has_hover_flyout_ci(id);
        (!opens_flyout).then(|| (id.to_owned(), keyboard))
    }

    /// Arms the one wake that expands or collapses a chip. It only sets a deadline, so every
    /// hover, focus and refresh path may call it.
    pub(crate) fn sync_chip_expand(&mut self) {
        // The strip is frozen while a flyout is open; the refresh after it calls this again.
        if dynamic_island::is_modal_flyout_active() {
            return;
        }
        let wanted = self.wanted_expansion();
        let source = WakeSource::WidgetExpand;
        let target = wanted.as_ref().map(|(id, _)| id.as_str());
        // Open without a reason, or on a dock that got too crowded for it meanwhile.
        let stuck_open = self.widget_runtime.expanded_chip.is_some()
            && (target.is_none() || !self.widget_shrink.is_empty())
            && !self.wakes.contains(source);
        if self.personal.expand_target.as_deref() == target && !stuck_open {
            return;
        }
        let delay = match &wanted {
            Some((_, true)) => Duration::ZERO,
            Some((_, false)) => EXPAND_DELAY,
            None => COLLAPSE_DELAY,
        };
        self.personal.expand_target = wanted.map(|(id, _)| id);
        self.wakes.set_at(source, Instant::now() + delay);
        self.arm_wake_timer();
    }

    /// `WakeSource::WidgetExpand`: applies what the pointer or the focus still wants.
    pub(crate) fn tick_chip_expand(&mut self) {
        if dynamic_island::is_modal_flyout_active() {
            self.personal.expand_target = None;
            self.personal.detail_tip = None;
            return;
        }
        let wanted = self.wanted_expansion().map(|(id, _)| id);
        self.personal.expand_target.clone_from(&wanted);
        let fits = wanted.as_deref().is_some_and(|id| self.expansion_fits(id));
        // Without room on the dock, the existing tooltip lists the details.
        let (expanded, detail_tip) = if fits { (wanted, None) } else { (None, wanted) };
        let resized = self.widget_runtime.expanded_chip != expanded;
        if !resized && self.personal.detail_tip == detail_tip {
            return;
        }
        self.personal.detail_tip = detail_tip;
        if resized {
            self.widget_runtime.expanded_chip = expanded;
            let _ = self.refresh_widgets_interaction();
            self.rehit_resting_pointer();
        }
        self.tooltip_cache = None;
        self.update_visuals();
    }

    /// A resized chip recentres the dock under a resting pointer, and no mouse message tells
    /// what is below it now. The neighbour that left must not expand next.
    fn rehit_resting_pointer(&mut self) {
        let keyboard = self.keyboard_focus.is_some() || self.keyboard_hovered_app.is_some();
        if !self.tracking_mouse
            || keyboard
            || self.interaction_locked()
            || self.is_cursor_covered_by_other_window()
        {
            return;
        }
        let Some(mut point) = self.screen_cursor() else {
            return;
        };
        // SAFETY: converts a local point for the dock's own window handle.
        if unsafe { ScreenToClient(self.hwnd as HWND, &raw mut point) } != 0 {
            self.handle_mouse_move(point.x as f32 / self.dpi, point.y as f32 / self.dpi);
        }
    }

    /// Whether the expanded chip fits. A full dock would have to shrink or scroll the other
    /// widgets to make room, which would move the chip away from the pointer. A cell of a
    /// vertical dock never grows.
    fn expansion_fits(&mut self, id: &str) -> bool {
        if layout::is_vertical(effective_edge(&self.settings)) || !self.widget_shrink.is_empty() {
            return false;
        }
        if self.widget_runtime.expanded_chip.as_deref() == Some(id) {
            return true;
        }
        if self.live_scroll_metrics().max_scroll > 0.5 {
            return false;
        }
        let width_of = |dock: &Self, id: &str| {
            dock.widget_visuals
                .iter()
                .find(|widget| widget.id == id)
                .map(|widget| widget.width_dips)
        };
        let Some(current) = width_of(self, id) else {
            return false;
        };
        let previous = self.widget_runtime.expanded_chip.take();
        // Room the chip that is expanded now gives back.
        let released = previous
            .as_deref()
            .and_then(|id| Some(width_of(self, id)? - self.widget_full_width_for(id)))
            .map_or(0.0, |room| room.max(0.0));
        self.widget_runtime.expanded_chip = Some(id.to_owned());
        let growth = self.widget_full_width_for(id) - current;
        self.widget_runtime.expanded_chip = previous;
        self.rest_content_width_at(Instant::now()) + growth - released <= self.content_span_limit()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wheel_turns_need_a_full_notch_and_forget_it_on_a_change_of_direction() {
        assert_eq!(wheel_turn(0, 120), (1, 0));
        assert_eq!(wheel_turn(0, -120), (-1, 0));
        // A precision wheel reports parts of a notch.
        let (turns, remainder) = wheel_turn(0, 50);
        assert_eq!((turns, remainder), (0, 50));
        assert_eq!(wheel_turn(remainder, 70), (1, 0));
        assert_eq!(wheel_turn(100, -40), (0, -40));
        assert_eq!(wheel_turn(0, -300), (-2, -60));
    }

    #[test]
    fn manual_groups_never_schedule_a_turn() {
        let now = Instant::now();
        let mut group = WidgetGroup::default();
        assert_eq!(
            next_turn(now, &group),
            Some(now + Duration::from_secs(u64::from(group.interval_seconds)))
        );
        group.interval_seconds = 0;
        assert_eq!(next_turn(now, &group), None);
    }

    #[test]
    fn details_never_take_the_room_of_the_chip_itself() {
        // Not expanded: every hit test sees the full width.
        assert_eq!(chip_body_width(180.0, 0.0), 180.0);
        assert_eq!(chip_body_width(300.0, 120.0), 180.0);
        assert_eq!(chip_body_width(BODY_MIN_DIPS + 60.0, 60.0), BODY_MIN_DIPS);
        // Too crowded: the chip keeps the whole surface and the details are not painted.
        assert_eq!(
            chip_body_width(BODY_MIN_DIPS + 59.0, 60.0),
            BODY_MIN_DIPS + 59.0
        );
        assert_eq!(chip_body_width(40.0, 120.0), 40.0);
    }

    #[test]
    fn arrows_walk_the_buttons_of_a_chip_as_they_are_drawn() {
        use opentaskbar_core::settings::QuickSettingsGroup::{Bluetooth, NightLight, Panel, WiFi};
        let buttons = layout::quick_settings_drawn_zones(&[Panel, WiFi, NightLight, Bluetooth]);
        let step = |focused, vk| button_after_key(&buttons, focused, vk);

        // Left and right belong to the dock until Down enters the chip.
        assert_eq!(step(None, VK_LEFT), None);
        assert_eq!(step(None, VK_RIGHT), None);
        let mut walked = Vec::new();
        let mut focused = step(None, VK_DOWN);
        while let Some(zone) = focused {
            walked.push(zone);
            focused = step(focused, VK_RIGHT);
        }
        assert_eq!(walked, buttons);
        assert_eq!(walked, [5, 0, 1, 4, 2, 3]);
        assert_eq!(step(Some(4), VK_LEFT), Some(1));
        assert_eq!(step(Some(4), VK_DOWN), Some(4));
        // Past either end the arrows go on to the neighbouring chip.
        assert_eq!(step(Some(5), VK_LEFT), None);
        assert_eq!(step(Some(3), VK_RIGHT), None);

        // A chip that acts as a whole, and a button that is gone.
        assert_eq!(button_after_key(&[], None, VK_DOWN), None);
        assert_eq!(button_after_key(&[101], Some(100), VK_RIGHT), None);
        assert_eq!(button_after_key(&[101], Some(100), VK_DOWN), Some(101));
    }

    #[test]
    fn crossing_a_control_is_reported_once_and_details_name_one_chip() {
        let mut state = PersonalState::default();
        assert!(!state.set_over_control(false));
        assert!(state.set_over_control(true));
        assert!(!state.set_over_control(true));
        assert!(state.set_over_control(false));

        assert!(!state.details_in_tooltip("media"));
        state.detail_tip = Some("media".to_owned());
        assert!(state.details_in_tooltip("media"));
        assert!(!state.details_in_tooltip("awake"));
    }

    #[test]
    fn only_plain_chips_swap_in_place() {
        for id in ["battery", "stats", "clock", "netspeed", "currency:1"] {
            assert!(shares_plain_visual(id), "{id}");
        }
        for id in ["media", "awake", "powermode", "bluetoothbattery"] {
            assert!(!shares_plain_visual(id), "{id}");
        }
    }

    #[test]
    fn settings_changes_reset_sizes_and_keep_the_shown_member_of_unchanged_groups() {
        let mut state = PersonalState::default();
        state.fit_groups(2);
        state.shown[1] = Some("battery".to_owned());
        state.groups[1].width = 90.0;
        state.rules_checked = true;

        state.settings_changed(false);
        assert_eq!(state.shown[1].as_deref(), Some("battery"));
        assert!(state.groups.iter().all(|group| group.width == 0.0));
        assert!(!state.rules_checked);

        state.settings_changed(true);
        assert!(state.shown.is_empty() && state.groups.is_empty());
    }

    #[test]
    fn glass_is_absent_by_default_and_flips_unreadable_ink() {
        use opentaskbar_core::settings::WidgetGlass;

        let glass = |color: &str, opacity| {
            dcomp::ChipGlass::from_settings(&WidgetGlass::new(color, opacity).expect("colour"))
        };
        assert!(chip_glass("battery", &DockSettings::default()).is_none());
        assert!(glass("#336699", 0).is_none());

        let white = glass("#FFFFFF", 100).expect("tint");
        assert!(!white.is_dark(true), "white ink on white glass");
        assert!(!white.is_dark(false));
        let black = glass("#000000", 100).expect("tint");
        assert!(black.is_dark(false), "black ink on black glass");
        assert!(black.is_dark(true));
        // A faint tint leaves the dock's own choice alone.
        let faint = glass("#FFFFFF", 5).expect("tint");
        assert!(faint.is_dark(true));
        assert!(!faint.is_dark(false));
    }

    #[test]
    fn glass_answers_hover_and_press_at_every_opacity() {
        for opacity in [10, 40, 95, 100] {
            let glass = dcomp::ChipGlass {
                rgb: (20, 40, 60),
                opacity,
            };
            let idle = glass.alpha(WidgetInteraction::Idle);
            let hovered = glass.alpha(WidgetInteraction::Hovered(None));
            let pressed = glass.alpha(WidgetInteraction::Pressed(None));
            assert!((idle - hovered).abs() > 0.05, "{opacity}");
            assert!((hovered - pressed).abs() > 0.02, "{opacity}");
            assert!((0.0..=1.0).contains(&hovered) && (0.0..=1.0).contains(&pressed));
        }
    }
}
