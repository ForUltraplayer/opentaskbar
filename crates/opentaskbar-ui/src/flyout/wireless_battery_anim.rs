//! Spring-driven motion state for the Wireless & Bluetooth Batteries flyout panel.
//!
//! All channels use fixed-size arrays backed by [`crate::motion::MotionChannel`]
//! so stepping and painting perform zero heap allocations in steady state.
//! When every spring and bounded effect settles (and no active refresh is in
//! flight), [`WirelessBatteryMotion::is_active`] returns `false` and the flyout
//! kills `TIMER_ANIM` completely (zero idle wakeups).

use crate::chip_spec::WirelessChipState;
use crate::motion::{MotionChannel, MotionPreset, ScalarSpringParams};

use super::model::{
    WIRELESS_BATTERY_BACK_ID, WIRELESS_BATTERY_BT_SETTINGS_ID, WIRELESS_BATTERY_BUD_TAB_BASE,
    WIRELESS_BATTERY_CARD_BASE, WIRELESS_BATTERY_DETAIL_HIDE_ID, WIRELESS_BATTERY_EMPTY_ACTION_ID,
    WIRELESS_BATTERY_HIDE_BASE, WIRELESS_BATTERY_REFRESH_ID, WIRELESS_BATTERY_SETTINGS_ID,
    WirelessBatteryPanelSpec, WirelessFlyoutDevice, WirelessFlyoutView,
};

pub const WB_MAX_CARDS: usize = 32;
const WB_MAX_BUDS: usize = 3;
const WB_HDR_BTN_COUNT: usize = 5;

/// Stagger between adjacent cards on open (milliseconds), capped at 150 ms.
const CARD_STAGGER_STEP_MS: f32 = 24.0;
const CARD_STAGGER_CAP_MS: f32 = 150.0;
/// Total duration of the Detail chart draw-in timeline (milliseconds).
pub const WB_CHART_ANIM_TOTAL_MS: f32 = 560.0;
/// Bounded single-pass charging sheen duration on flyout open / plug-in (ms).
pub const WB_CHARGING_SHEEN_MS: f32 = 1600.0;

#[inline]
const fn fill_spring() -> ScalarSpringParams {
    MotionPreset::Fluid.spring(0.0, 1.0, 0.001, 0.005)
}

#[inline]
const fn reveal_spring() -> ScalarSpringParams {
    MotionPreset::Fluid.spring(0.0, 1.0, 0.002, 0.01)
}

#[inline]
const fn hover_spring() -> ScalarSpringParams {
    MotionPreset::Snappy.spring(0.0, 1.0, 0.002, 0.01)
}

#[inline]
const fn press_spring() -> ScalarSpringParams {
    MotionPreset::TactilePress.spring(0.0, 1.0, 0.002, 0.01)
}

#[inline]
fn device_fill_ratio(dev: &WirelessFlyoutDevice) -> f32 {
    if dev.state == WirelessChipState::Disconnected {
        return 0.0;
    }
    dev.percent
        .map_or(0.0, |p| (f32::from(p.min(100)) / 100.0).max(0.03))
}

#[inline]
fn part_fill_ratio(percent: Option<u8>, state: WirelessChipState) -> f32 {
    if state == WirelessChipState::Disconnected {
        return 0.0;
    }
    percent.map_or(0.0, |p| (f32::from(p.min(100)) / 100.0).max(0.03))
}

#[inline]
fn panel_has_charging(spec: &WirelessBatteryPanelSpec) -> bool {
    spec.devices.iter().any(|dev| {
        dev.state == WirelessChipState::Charging
            || dev
                .earbuds
                .as_ref()
                .is_some_and(|parts| parts.iter().any(|p| p.state == WirelessChipState::Charging))
    })
}

#[inline]
fn active_detail_fill_ratio(spec: &WirelessBatteryPanelSpec) -> f32 {
    let WirelessFlyoutView::Detail(idx) = spec.view else {
        return 0.0;
    };
    let Some(dev) = spec.devices.get(idx) else {
        return 0.0;
    };
    if let Some(parts) = dev.earbuds.as_ref()
        && let Some(part) = parts
            .get(spec.selected_earbud_part)
            .or_else(|| parts.first())
    {
        return part_fill_ratio(part.percent, part.state);
    }
    device_fill_ratio(dev)
}

#[inline]
fn ease_out_cubic(t: f32) -> f32 {
    let clamped = t.clamp(0.0, 1.0);
    1.0 - (1.0 - clamped).powi(3)
}

/// Animated state for an open [`WirelessBatteryPanelSpec`].
#[derive(Debug)]
pub struct WirelessBatteryMotion {
    pub card_reveal: [MotionChannel; WB_MAX_CARDS],
    card_stagger_ms: [f32; WB_MAX_CARDS],
    pub card_fill: [MotionChannel; WB_MAX_CARDS],
    card_fill_targets: [f32; WB_MAX_CARDS],
    pub card_hover: [MotionChannel; WB_MAX_CARDS],
    pub card_press: [MotionChannel; WB_MAX_CARDS],
    pub card_hide_hover: [MotionChannel; WB_MAX_CARDS],

    pub bud_fill: [MotionChannel; WB_MAX_BUDS],
    pub bud_hover: [MotionChannel; WB_MAX_BUDS],

    /// Hover intensities for header/empty buttons:
    /// `[0] BT settings / Back`, `[1] Detail Hide`, `[2] Refresh`, `[3] Settings`, `[4] Empty Action`.
    pub hdr_hover: [MotionChannel; WB_HDR_BTN_COUNT],

    /// View enter animation (`0.0 -> 1.0`) for Grid <-> Detail transitions.
    pub view_enter: MotionChannel,
    pub entering_detail: bool,

    /// Detail hero ring fill ratio (`0.0..=1.0`).
    pub hero_fill: MotionChannel,

    /// Detail 24-hour chart draw-in clock (`0.0..=WB_CHART_ANIM_TOTAL_MS`).
    pub chart_elapsed_ms: f32,

    /// Single-pass charging sheen clock on flyout open / plug-in (`None` when settled).
    pub charging_sheen_ms: Option<f32>,

    /// Continuous sweep/spin phase (`0.0..1.0`), active ONLY while `refreshing == true`.
    pub refreshing: bool,
    pub refresh_phase: f32,

    /// Active hover/scrub half-hour index (`0..=48`) on the Detail 24-hour chart.
    pub chart_hover_idx: Option<u8>,

    view: WirelessFlyoutView,
    selected_earbud_part: usize,
    had_charging: bool,
}

impl WirelessBatteryMotion {
    /// Creates a newly opened motion state. Under reduced motion (`!animate`),
    /// every channel snaps immediately so zero animation frames are scheduled.
    #[must_use]
    pub fn open(spec: &WirelessBatteryPanelSpec, animate: bool) -> Self {
        if !animate {
            return Self::settled(spec);
        }
        let mut card_reveal = [MotionChannel::new(0.0, reveal_spring()); WB_MAX_CARDS];
        let mut card_stagger_ms = [0.0_f32; WB_MAX_CARDS];
        let mut card_fill = [MotionChannel::new(0.0, fill_spring()); WB_MAX_CARDS];
        let mut card_fill_targets = [0.0_f32; WB_MAX_CARDS];

        for i in 0..WB_MAX_CARDS {
            if let Some(dev) = spec.devices.get(i) {
                let target = device_fill_ratio(dev);
                card_fill_targets[i] = target;
                let delay = (i as f32 * CARD_STAGGER_STEP_MS).min(CARD_STAGGER_CAP_MS);
                if delay <= 0.0 {
                    card_reveal[i].aim(1.0, true);
                    card_fill[i].aim(target, true);
                } else {
                    card_stagger_ms[i] = delay;
                }
            } else {
                card_reveal[i].jump(1.0);
                card_fill[i].jump(0.0);
            }
        }

        let mut bud_fill = [MotionChannel::new(0.0, fill_spring()); WB_MAX_BUDS];
        if let Some(parts) = active_earbud_parts(spec) {
            for (i, part) in parts.iter().take(WB_MAX_BUDS).enumerate() {
                bud_fill[i].aim(part_fill_ratio(part.percent, part.state), true);
            }
        }

        let mut hero_fill = MotionChannel::new(0.0, fill_spring());
        let is_detail = matches!(spec.view, WirelessFlyoutView::Detail(_));
        if is_detail {
            hero_fill.aim(active_detail_fill_ratio(spec), true);
        }

        let mut view_enter = MotionChannel::new(0.0, reveal_spring());
        view_enter.aim(1.0, true);

        let has_charging = panel_has_charging(spec);

        Self {
            card_reveal,
            card_stagger_ms,
            card_fill,
            card_fill_targets,
            card_hover: [MotionChannel::new(0.0, hover_spring()); WB_MAX_CARDS],
            card_press: [MotionChannel::new(0.0, press_spring()); WB_MAX_CARDS],
            card_hide_hover: [MotionChannel::new(0.0, hover_spring()); WB_MAX_CARDS],
            bud_fill,
            bud_hover: [MotionChannel::new(0.0, hover_spring()); WB_MAX_BUDS],
            hdr_hover: [MotionChannel::new(0.0, hover_spring()); WB_HDR_BTN_COUNT],
            view_enter,
            entering_detail: is_detail,
            hero_fill,
            chart_elapsed_ms: if is_detail {
                0.0
            } else {
                WB_CHART_ANIM_TOTAL_MS
            },
            charging_sheen_ms: has_charging.then_some(0.0),
            refreshing: spec.refreshing,
            refresh_phase: 0.0,
            chart_hover_idx: spec.initial_hover_index.map(|i| i.min(48)),
            view: spec.view,
            selected_earbud_part: spec.selected_earbud_part,
            had_charging: has_charging,
        }
    }

    /// Creates a settled motion state with zero active animations (used for
    /// reduced motion and deterministic offscreen renders).
    #[must_use]
    pub fn settled(spec: &WirelessBatteryPanelSpec) -> Self {
        let mut card_reveal = [MotionChannel::new(1.0, reveal_spring()); WB_MAX_CARDS];
        let mut card_fill = [MotionChannel::new(0.0, fill_spring()); WB_MAX_CARDS];
        let mut card_fill_targets = [0.0_f32; WB_MAX_CARDS];
        for i in 0..WB_MAX_CARDS {
            let ratio = spec.devices.get(i).map_or(0.0, device_fill_ratio);
            card_fill_targets[i] = ratio;
            card_fill[i].jump(ratio);
            card_reveal[i].jump(1.0);
        }

        let mut bud_fill = [MotionChannel::new(0.0, fill_spring()); WB_MAX_BUDS];
        if let Some(parts) = active_earbud_parts(spec) {
            for (i, part) in parts.iter().take(WB_MAX_BUDS).enumerate() {
                bud_fill[i].jump(part_fill_ratio(part.percent, part.state));
            }
        }

        let hero_ratio = active_detail_fill_ratio(spec);

        Self {
            card_reveal,
            card_stagger_ms: [0.0; WB_MAX_CARDS],
            card_fill,
            card_fill_targets,
            card_hover: [MotionChannel::new(0.0, hover_spring()); WB_MAX_CARDS],
            card_press: [MotionChannel::new(0.0, press_spring()); WB_MAX_CARDS],
            card_hide_hover: [MotionChannel::new(0.0, hover_spring()); WB_MAX_CARDS],
            bud_fill,
            bud_hover: [MotionChannel::new(0.0, hover_spring()); WB_MAX_BUDS],
            hdr_hover: [MotionChannel::new(0.0, hover_spring()); WB_HDR_BTN_COUNT],
            view_enter: MotionChannel::new(1.0, reveal_spring()),
            entering_detail: matches!(spec.view, WirelessFlyoutView::Detail(_)),
            hero_fill: MotionChannel::new(hero_ratio, fill_spring()),
            chart_elapsed_ms: WB_CHART_ANIM_TOTAL_MS,
            charging_sheen_ms: None,
            refreshing: false,
            refresh_phase: 0.0,
            chart_hover_idx: spec.initial_hover_index.map(|i| i.min(48)),
            view: spec.view,
            selected_earbud_part: spec.selected_earbud_part,
            had_charging: panel_has_charging(spec),
        }
    }

    /// Synchronizes motion channels when the live [`WirelessBatteryPanelSpec`] updates.
    pub fn sync_spec(&mut self, next: &WirelessBatteryPanelSpec, animate: bool) {
        let view_changed = next.view != self.view;
        let part_changed = next.selected_earbud_part != self.selected_earbud_part;
        let has_charging = panel_has_charging(next);
        let newly_charging = has_charging && !self.had_charging;
        self.had_charging = has_charging;

        if !animate {
            let hover_idx = if view_changed || part_changed {
                next.initial_hover_index.map(|i| i.min(48))
            } else {
                self.chart_hover_idx
            };
            *self = Self::settled(next);
            self.chart_hover_idx = hover_idx;
            return;
        }

        self.refreshing = next.refreshing;
        if !self.refreshing {
            self.refresh_phase = 0.0;
        }

        if newly_charging {
            self.charging_sheen_ms = Some(0.0);
        } else if !has_charging {
            self.charging_sheen_ms = None;
        }

        if view_changed {
            self.view = next.view;
            self.selected_earbud_part = next.selected_earbud_part;
            self.chart_hover_idx = next.initial_hover_index.map(|i| i.min(48));
            self.entering_detail = matches!(next.view, WirelessFlyoutView::Detail(_));
            self.view_enter.jump(0.0);
            self.view_enter.aim(1.0, true);
            if self.entering_detail {
                self.hero_fill.jump(0.0);
                self.hero_fill.aim(active_detail_fill_ratio(next), true);
                self.chart_elapsed_ms = 0.0;
                if let Some(parts) = active_earbud_parts(next) {
                    for (i, part) in parts.iter().take(WB_MAX_BUDS).enumerate() {
                        self.bud_fill[i].jump(0.0);
                        self.bud_fill[i].aim(part_fill_ratio(part.percent, part.state), true);
                    }
                }
            } else {
                self.chart_elapsed_ms = WB_CHART_ANIM_TOTAL_MS;
                for i in 0..WB_MAX_CARDS {
                    self.card_stagger_ms[i] = 0.0;
                    if let Some(dev) = next.devices.get(i) {
                        let target = device_fill_ratio(dev);
                        self.card_fill_targets[i] = target;
                        self.card_reveal[i].jump(0.0);
                        self.card_reveal[i].aim(1.0, true);
                        self.card_fill[i].aim(target, true);
                    } else {
                        self.card_reveal[i].jump(1.0);
                        self.card_fill[i].jump(0.0);
                    }
                }
            }
            return;
        }

        if part_changed {
            self.selected_earbud_part = next.selected_earbud_part;
            self.chart_hover_idx = next.initial_hover_index.map(|i| i.min(48));
            self.hero_fill.aim(active_detail_fill_ratio(next), true);
            self.chart_elapsed_ms = 0.0;
        } else if matches!(next.view, WirelessFlyoutView::Detail(_)) {
            self.hero_fill.aim(active_detail_fill_ratio(next), true);
        }

        for i in 0..WB_MAX_CARDS {
            let target = next.devices.get(i).map_or(0.0, device_fill_ratio);
            self.card_fill_targets[i] = target;
            if self.card_stagger_ms[i] <= 0.0 {
                self.card_fill[i].aim(target, true);
                if i < next.devices.len() {
                    self.card_reveal[i].aim(1.0, true);
                }
            }
        }
        if let Some(parts) = active_earbud_parts(next) {
            for (i, part) in parts.iter().take(WB_MAX_BUDS).enumerate() {
                self.bud_fill[i].aim(part_fill_ratio(part.percent, part.state), true);
            }
        }
    }

    /// Updates pointer hover/press spring targets. Returns `true` if any channel changed.
    pub fn set_interaction(
        &mut self,
        hovered_id: Option<u32>,
        pressed_id: Option<u32>,
        focused_id: Option<u32>,
        animate: bool,
    ) -> bool {
        let mut changed = false;
        for i in 0..WB_MAX_CARDS {
            let card_id = WIRELESS_BATTERY_CARD_BASE + i as u32;
            let hide_id = WIRELESS_BATTERY_HIDE_BASE + i as u32;
            let card_hot = hovered_id == Some(card_id) || hovered_id == Some(hide_id);
            let card_down = pressed_id == Some(card_id);
            let hide_vis = card_hot || focused_id == Some(card_id) || focused_id == Some(hide_id);
            changed |= aim_if_changed(&mut self.card_hover[i], f32::from(card_hot), animate);
            changed |= aim_if_changed(&mut self.card_press[i], f32::from(card_down), animate);
            changed |= aim_if_changed(&mut self.card_hide_hover[i], f32::from(hide_vis), animate);
        }
        for (i, hover) in self.bud_hover.iter_mut().enumerate() {
            let id = WIRELESS_BATTERY_BUD_TAB_BASE + i as u32;
            changed |= aim_if_changed(hover, f32::from(hovered_id == Some(id)), animate);
        }
        let hdr_ids = [
            if matches!(self.view, WirelessFlyoutView::Detail(_)) {
                WIRELESS_BATTERY_BACK_ID
            } else {
                WIRELESS_BATTERY_BT_SETTINGS_ID
            },
            WIRELESS_BATTERY_DETAIL_HIDE_ID,
            WIRELESS_BATTERY_REFRESH_ID,
            WIRELESS_BATTERY_SETTINGS_ID,
            WIRELESS_BATTERY_EMPTY_ACTION_ID,
        ];
        for (slot, id) in hdr_ids.into_iter().enumerate() {
            changed |= aim_if_changed(
                &mut self.hdr_hover[slot],
                f32::from(hovered_id == Some(id)),
                animate,
            );
        }
        changed
    }

    /// Returns `true` while any animation channel, chart draw-in, bounded sheen,
    /// or active refresh sweep requires another frame.
    #[must_use]
    pub fn is_active(&self) -> bool {
        self.refreshing
            || self.charging_sheen_ms.is_some()
            || self.chart_elapsed_ms < WB_CHART_ANIM_TOTAL_MS
            || self.view_enter.active
            || self.hero_fill.active
            || self.card_stagger_ms.iter().any(|&ms| ms > 0.0)
            || self.card_reveal.iter().any(|c| c.active)
            || self.card_fill.iter().any(|c| c.active)
            || self.card_hover.iter().any(|c| c.active)
            || self.card_press.iter().any(|c| c.active)
            || self.card_hide_hover.iter().any(|c| c.active)
            || self.bud_fill.iter().any(|c| c.active)
            || self.bud_hover.iter().any(|c| c.active)
            || self.hdr_hover.iter().any(|c| c.active)
    }

    /// Advances all channels by `dt_secs` and returns `true` if motion remains active.
    pub fn step(&mut self, dt_secs: f32) -> bool {
        let dt = if dt_secs.is_finite() {
            dt_secs.clamp(0.001, 0.05)
        } else {
            0.016
        };
        let dt_ms = dt * 1000.0;

        for i in 0..WB_MAX_CARDS {
            if self.card_stagger_ms[i] > 0.0 {
                self.card_stagger_ms[i] = (self.card_stagger_ms[i] - dt_ms).max(0.0);
                if self.card_stagger_ms[i] == 0.0 {
                    self.card_reveal[i].aim(1.0, true);
                    self.card_fill[i].aim(self.card_fill_targets[i], true);
                }
            }
            self.card_reveal[i].step(dt);
            self.card_fill[i].step(dt);
            self.card_hover[i].step(dt);
            self.card_press[i].step(dt);
            self.card_hide_hover[i].step(dt);
        }

        for i in 0..WB_MAX_BUDS {
            self.bud_fill[i].step(dt);
            self.bud_hover[i].step(dt);
        }
        for c in &mut self.hdr_hover {
            c.step(dt);
        }

        self.view_enter.step(dt);
        self.hero_fill.step(dt);

        if self.chart_elapsed_ms < WB_CHART_ANIM_TOTAL_MS {
            self.chart_elapsed_ms = (self.chart_elapsed_ms + dt_ms).min(WB_CHART_ANIM_TOTAL_MS);
        }

        if let Some(elapsed) = self.charging_sheen_ms {
            let next = elapsed + dt_ms;
            if next >= WB_CHARGING_SHEEN_MS {
                self.charging_sheen_ms = None;
            } else {
                self.charging_sheen_ms = Some(next);
            }
        }

        if self.refreshing {
            self.refresh_phase = (self.refresh_phase + dt / 0.85).fract();
        }

        self.is_active()
    }

    /// Immediately finishes all springs and bounded effects so `is_active()` becomes `false`.
    pub fn snap_all(&mut self) {
        for i in 0..WB_MAX_CARDS {
            self.card_stagger_ms[i] = 0.0;
            self.card_reveal[i].jump(1.0);
            self.card_fill[i].jump(self.card_fill_targets[i]);
            self.card_hover[i].snap();
            self.card_press[i].snap();
            self.card_hide_hover[i].snap();
        }
        for i in 0..WB_MAX_BUDS {
            self.bud_fill[i].snap();
            self.bud_hover[i].snap();
        }
        for c in &mut self.hdr_hover {
            c.snap();
        }
        self.view_enter.jump(1.0);
        self.hero_fill.snap();
        self.chart_elapsed_ms = WB_CHART_ANIM_TOTAL_MS;
        self.charging_sheen_ms = None;
        self.refreshing = false;
        self.refresh_phase = 0.0;
    }

    /// Measured line draw progress (`0.0..=1.0`, `0..460 ms`).
    #[must_use]
    pub fn chart_measured_progress(&self) -> f32 {
        ease_out_cubic(self.chart_elapsed_ms / 460.0)
    }

    /// Area gradient fade alpha (`0.0..=1.0`, `80..440 ms`).
    #[must_use]
    pub fn chart_area_alpha(&self) -> f32 {
        ease_out_cubic((self.chart_elapsed_ms - 80.0) / 360.0)
    }

    /// Forecast line draw progress (`0.0..=1.0`, `170..550 ms`).
    #[must_use]
    pub fn chart_forecast_progress(&self) -> f32 {
        ease_out_cubic((self.chart_elapsed_ms - 170.0) / 380.0)
    }

    /// Now-dot scale (`0.35..=1.0`, `220..460 ms`).
    #[must_use]
    pub fn chart_dot_scale(&self) -> f32 {
        let t = ease_out_cubic((self.chart_elapsed_ms - 220.0) / 240.0);
        0.35 + 0.65 * t
    }

    /// Normalized charging sheen pass progress (`0.0..=1.0`), or `None` when settled.
    #[must_use]
    pub fn charging_sheen_progress(&self) -> Option<f32> {
        self.charging_sheen_ms
            .map(|ms| (ms / WB_CHARGING_SHEEN_MS).clamp(0.0, 1.0))
    }

    /// Sets the chart hover index from a keyboard or pointer update. Returns `true` if changed.
    pub fn set_chart_hover_idx(&mut self, next: Option<u8>) -> bool {
        let clamped = next.map(|i| i.min(48));
        if self.chart_hover_idx == clamped {
            return false;
        }
        self.chart_hover_idx = clamped;
        true
    }
}

fn active_earbud_parts(
    spec: &WirelessBatteryPanelSpec,
) -> Option<&[super::model::WirelessFlyoutEarbudPart]> {
    match spec.view {
        WirelessFlyoutView::Detail(idx) => {
            spec.devices.get(idx).and_then(|dev| dev.earbuds.as_deref())
        }
        WirelessFlyoutView::Grid => spec.devices.iter().find_map(|dev| dev.earbuds.as_deref()),
    }
}

fn aim_if_changed(channel: &mut MotionChannel, target: f32, animate: bool) -> bool {
    if (channel.target - target).abs() <= f32::EPSILON && (animate || !channel.active) {
        return false;
    }
    channel.aim(target, animate);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flyout::model::WirelessChartLabels;
    use opentaskbar_widgets::telemetry::BluetoothDeviceKind;

    fn sample_panel(charging: bool, view: WirelessFlyoutView) -> WirelessBatteryPanelSpec {
        WirelessBatteryPanelSpec {
            header_title: "Wireless Batteries".to_owned(),
            header_pill: "2 devices".to_owned(),
            back_label: "Devices".to_owned(),
            refreshing_label: "Refreshing...".to_owned(),
            refreshing: false,
            view,
            selected_earbud_part: 0,
            devices: vec![
                WirelessFlyoutDevice {
                    key: "dev-1".to_owned(),
                    name: "Wireless Mouse".to_owned(),
                    kind: BluetoothDeviceKind::Mouse,
                    percent: Some(84),
                    percent_text: "84%".to_owned(),
                    secondary_level: None,
                    state: WirelessChipState::Normal,
                    coarse: false,
                    conn_short: "Receiver".to_owned(),
                    conn_full: "2.4 GHz Receiver".to_owned(),
                    estimate_mini: "~3d 13h".to_owned(),
                    detail_subtitle: "~3d 13h left".to_owned(),
                    state_badge_short: None,
                    state_badge_full: None,
                    history: [Some(84); 25],
                    forecast: Some([Some(80); 25]),
                    no_forecast_reason: String::new(),
                    earbuds: None,
                    accessible_name: "Wireless Mouse 84%".to_owned(),
                    hide_accessible_name: "Hide Wireless Mouse".to_owned(),
                },
                WirelessFlyoutDevice {
                    key: "dev-2".to_owned(),
                    name: "Wireless Keyboard".to_owned(),
                    kind: BluetoothDeviceKind::Keyboard,
                    percent: Some(68),
                    percent_text: "68%".to_owned(),
                    secondary_level: None,
                    state: if charging {
                        WirelessChipState::Charging
                    } else {
                        WirelessChipState::Normal
                    },
                    coarse: false,
                    conn_short: "BT".to_owned(),
                    conn_full: "Bluetooth".to_owned(),
                    estimate_mini: String::new(),
                    detail_subtitle: String::new(),
                    state_badge_short: charging.then(|| "Charging".to_owned()),
                    state_badge_full: charging.then(|| "Charging".to_owned()),
                    history: [Some(68); 25],
                    forecast: None,
                    no_forecast_reason: "Not enough history yet".to_owned(),
                    earbuds: None,
                    accessible_name: "Wireless Keyboard 68%".to_owned(),
                    hide_accessible_name: "Hide Wireless Keyboard".to_owned(),
                },
            ],
            empty_title: "No wireless devices found".to_owned(),
            empty_action_label: "Refresh".to_owned(),
            empty_action_is_restore: false,
            empty_bt_settings_label: "Bluetooth settings".to_owned(),
            bt_settings_accessible_name: "Bluetooth settings".to_owned(),
            refresh_accessible_name: "Refresh".to_owned(),
            settings_accessible_name: "Widget settings".to_owned(),
            hide_accessible_name: "Hide device".to_owned(),
            toast: None,
            chart_labels: WirelessChartLabels {
                axis_start: "-12h".to_owned(),
                axis_now: "Now".to_owned(),
                axis_end: "+12h".to_owned(),
                legend_measured: "Measured".to_owned(),
                legend_forecast: "Forecast".to_owned(),
                default_with_forecast: "Last 12 h · +12 h".to_owned(),
                default_measured_only: "Last 12 h".to_owned(),
                off_label: "Off".to_owned(),
                ago_template: "{0} ago".to_owned(),
                later_template: "{0} later".to_owned(),
                hours_short: "{0}h".to_owned(),
                mins_short: "{0}m".to_owned(),
                hours_mins_short: "{0}h {1}m".to_owned(),
                ring_sub_battery: "battery".to_owned(),
                ring_sub_coarse: "4 steps".to_owned(),
                chart_accessible_name: "24-hour battery chart".to_owned(),
            },
            initial_hover_index: None,
        }
    }

    #[test]
    fn reduced_motion_opens_immediately_idle() {
        let spec = sample_panel(true, WirelessFlyoutView::Detail(0));
        let motion = WirelessBatteryMotion::open(&spec, false);
        assert!(!motion.is_active());
        assert_eq!(motion.charging_sheen_progress(), None);
        assert!((motion.chart_measured_progress() - 1.0).abs() < 1e-4);
        assert!((motion.hero_fill.value - 0.84).abs() < 1e-4);
    }

    #[test]
    fn charging_sheen_is_bounded_and_settles_to_zero_frames() {
        let spec = sample_panel(true, WirelessFlyoutView::Grid);
        let mut motion = WirelessBatteryMotion::open(&spec, true);
        assert!(motion.is_active());
        assert!(motion.charging_sheen_progress().is_some());
        for _ in 0..160 {
            motion.step(0.016);
        }
        assert_eq!(
            motion.charging_sheen_progress(),
            None,
            "charging sheen must stop after 1.6 s instead of repainting permanently"
        );
        assert!(
            !motion.is_active(),
            "settled flyout must become completely idle"
        );
    }

    #[test]
    fn detail_transition_replays_chart_draw_and_settles() {
        let grid = sample_panel(false, WirelessFlyoutView::Grid);
        let mut motion = WirelessBatteryMotion::settled(&grid);
        assert!(!motion.is_active());

        let detail = sample_panel(false, WirelessFlyoutView::Detail(0));
        motion.sync_spec(&detail, true);
        assert!(motion.is_active());
        assert!(motion.chart_measured_progress() < 0.05);

        for _ in 0..120 {
            motion.step(0.016);
        }
        assert!(!motion.is_active());
        assert!((motion.chart_measured_progress() - 1.0).abs() < 1e-4);
        assert!((motion.chart_forecast_progress() - 1.0).abs() < 1e-4);
    }

    #[test]
    fn hover_index_clamps_to_48() {
        let spec = sample_panel(false, WirelessFlyoutView::Detail(0));
        let mut motion = WirelessBatteryMotion::settled(&spec);
        assert!(motion.set_chart_hover_idx(Some(99)));
        assert_eq!(motion.chart_hover_idx, Some(48));
        assert!(!motion.set_chart_hover_idx(Some(48)));
        assert!(motion.set_chart_hover_idx(None));
        assert_eq!(motion.chart_hover_idx, None);
    }

    #[test]
    fn wireless_animation_within_240fps_budget() {
        let mut panel = sample_panel(true, WirelessFlyoutView::Grid);
        panel.devices.resize(8, panel.devices[0].clone());
        let mut motion = WirelessBatteryMotion::open(&panel, true);
        let start = std::time::Instant::now();
        for frame in 0..240 {
            if frame == 120 {
                panel.view = WirelessFlyoutView::Detail(0);
                motion.sync_spec(&panel, true);
            }
            if frame < 120 {
                std::hint::black_box(crate::flyout::layout::wireless_battery_grid_layout(
                    &panel, 100, 30, 652, 2.0,
                ));
            } else {
                std::hint::black_box(crate::flyout::layout::wireless_battery_detail_rects(
                    &panel, 100, 30, 652, 2.0,
                ));
            }
            std::hint::black_box(motion.step(1.0 / 240.0));
        }
        assert!(start.elapsed() < std::time::Duration::from_secs(1));
        for _ in 0..480 {
            motion.step(1.0 / 240.0);
        }
        assert!(!motion.is_active());
    }
}
