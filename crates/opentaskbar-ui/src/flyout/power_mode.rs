//! Dedicated animated Power Mode flyout block and shared vector gauge renderer.
//!
//! Renders a cohesive dark/light rounded panel using only `opentaskbar_design::Palette`
//! semantic tokens (zero hardcoded colors), with:
//! - Live spring-animated header gauge icon + title row
//! - Power source heading (`On battery` / `Plugged in`) with a compact source switcher
//!   on battery-equipped machines (omitted on desktops)
//! - Gliding selection highlight capsule + cross-fading `"In use"` tag & accent ink
//! - Staggered entrance fade + slide on open
//! - Smooth hover and tactile press feedback
//! - Full reduced-motion compliance and immediate timer parking once settled (zero idle wakeups).

use std::collections::HashMap;
use std::time::Instant;

use opentaskbar_design::d2d::{DcD2d, TextAlign, d2d_color as d2d_rgba, d2d_rect};
use opentaskbar_design::{Palette, Rgb};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_SIZE_F, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_OPEN,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_LARGE, D2D1_ARC_SIZE_SMALL, D2D1_CAP_STYLE_ROUND,
    D2D1_LINE_JOIN_ROUND, D2D1_STROKE_STYLE_PROPERTIES, D2D1_SWEEP_DIRECTION_CLOCKWISE,
    ID2D1Factory1, ID2D1RenderTarget,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_FONT_WEIGHT_SEMI_BOLD,
};
use windows_numerics::Vector2;

use super::layout::{HitTarget, rect_i32};
use super::model::{FlyoutBlock, FlyoutSpec, decorative_motion_enabled};

// --- Shared layout metrics (DIPs) ---

pub const POWER_PIN_BIT: u32 = 1 << 31;
pub const POWER_MODE_PANEL_WIDTH_DIPS: f32 = 316.0;
const HEADER_HEIGHT_DIPS: f32 = 34.0;
const HEADER_GAP_DIPS: f32 = 12.0;
const SECTION_LABEL_HEIGHT_DIPS: f32 = 22.0;
const SECTION_LABEL_GAP_DIPS: f32 = 6.0;
const ROW_HEIGHT_DIPS: f32 = 38.0;
const ROW_GAP_DIPS: f32 = 4.0;
pub(super) fn row_stride_px(dpi: f32) -> f32 {
    (ROW_HEIGHT_DIPS * dpi).round() + (ROW_GAP_DIPS * dpi).round()
}
const STATUS_NOTE_HEIGHT_DIPS: f32 = 26.0;
const STATUS_NOTE_GAP_DIPS: f32 = 6.0;
const SECTION_DIVIDER_GAP_DIPS: f32 = 14.0;
const FOOTER_DIVIDER_GAP_DIPS: f32 = 12.0;
const FOOTER_HEIGHT_DIPS: f32 = 34.0;
const SWITCHER_HEIGHT_DIPS: f32 = 24.0;

// --- Animation constants ---

const ENTRANCE_STAGGER_SECS: f32 = 0.024;
const ENTRANCE_DURATION_SECS: f32 = 0.170;
const ENTRANCE_SLIDE_DIPS: f32 = 7.0;
fn needle_degrees(ratio: f32) -> f32 {
    // Screen Y increases downwards. Anchor the three presets exactly at 9, 12 and 3 o'clock.
    let offset = ratio - 0.5;
    270.0 + offset * 90.0 / if offset < 0.0 { 0.36 } else { 0.38 }
}
const NEEDLE_STIFFNESS: f32 = 340.0;
const NEEDLE_DAMPING: f32 = 24.5;
const HIGHLIGHT_STIFFNESS: f32 = 430.0;
const HIGHLIGHT_DAMPING: f32 = 31.0;
const CROSSFADE_DURATION_SECS: f32 = 0.165;
const HOVER_DURATION_SECS: f32 = 0.110;
const PRESS_IN_DURATION_SECS: f32 = 0.065;
const PRESS_OUT_DURATION_SECS: f32 = 0.125;

/// One selectable mode or power plan row inside [`PowerModePanelSpec`].
#[derive(Clone, Debug, PartialEq)]
pub struct PowerModeRow {
    pub pin: Option<bool>,
    pub id: u32,
    pub label: String,
    /// Gauge needle ratio in `[0.0, 1.0]`.
    pub gauge_ratio: f32,
    pub active: bool,
    pub enabled: bool,
    /// Full localized accessible name (including `"in use"` when active).
    pub a11y_name: String,
}

/// Complete declarative spec for the Power Mode flyout panel.
#[derive(Clone, Debug, PartialEq)]
pub struct PowerModePanelSpec {
    pub title: String,
    /// `true` on laptops/tablets with a physical battery; `false` on desktops.
    pub has_battery: bool,
    /// Whether the mode list currently shows battery (`true`) or plugged-in (`false`) preferences.
    pub viewing_battery: bool,
    /// Whether the device is currently running on battery power.
    pub live_on_battery: bool,
    pub battery_tab_id: u32,
    pub plugged_tab_id: u32,
    pub battery_tab_label: String,
    pub plugged_tab_label: String,
    pub mode_section_label: String,
    pub header_gauge_ratio: f32,
    pub modes: Vec<PowerModeRow>,
    pub status_note: Option<String>,
    pub pin_label: String,
    pub unpin_label: String,
    pub plan_section_label: String,
    pub plans: Vec<PowerModeRow>,
    pub empty_plans_label: String,
    pub more_settings_id: u32,
    pub more_settings_label: String,
    pub in_use_label: String,
}

impl PowerModePanelSpec {
    pub fn pin_action(&self, id: u32) -> Option<(u32, &str)> {
        let row = self
            .plans
            .iter()
            .find(|row| row.id == id & !POWER_PIN_BIT)?;
        Some((
            row.id | POWER_PIN_BIT,
            if row.pin? {
                &self.unpin_label
            } else {
                &self.pin_label
            },
        ))
    }
    /// Finds the active mode row index, if any.
    #[must_use]
    pub fn active_mode_index(&self) -> Option<usize> {
        self.modes.iter().position(|row| row.active)
    }

    /// Finds the active power plan row index, if any.
    #[must_use]
    pub fn active_plan_index(&self) -> Option<usize> {
        self.plans.iter().position(|row| row.active)
    }

    /// Resolves the localized accessible name for a hit target inside this panel.
    #[must_use]
    pub fn accessible_name_for(&self, id: u32) -> Option<&str> {
        if self.has_battery {
            if id == self.battery_tab_id {
                return Some(self.battery_tab_label.as_str());
            }
            if id == self.plugged_tab_id {
                return Some(self.plugged_tab_label.as_str());
            }
        }
        if let Some(row) = self.modes.iter().find(|r| r.id == id && r.enabled) {
            return Some(row.a11y_name.as_str());
        }
        if let Some(row) = self.plans.iter().find(|r| r.id == id && r.enabled) {
            return Some(row.a11y_name.as_str());
        }
        if id & POWER_PIN_BIT != 0 {
            return self.pin_action(id).map(|(_, label)| label);
        }
        if id == self.more_settings_id {
            return Some(self.more_settings_label.as_str());
        }
        None
    }

    /// Lists all interactive target IDs in visual navigation order.
    pub fn interactive_ids(&self) -> Vec<u32> {
        let mut ids = Vec::with_capacity(self.modes.len() + self.plans.len() + 3);
        if self.has_battery {
            ids.push(self.battery_tab_id);
            ids.push(self.plugged_tab_id);
        }
        for row in &self.modes {
            if row.enabled {
                ids.push(row.id);
            }
        }
        for row in &self.plans {
            if row.enabled {
                ids.push(row.id);
                if row.pin.is_some() {
                    ids.push(row.id | POWER_PIN_BIT);
                }
            }
        }
        ids.push(self.more_settings_id);
        ids
    }
}

/// Returns a reference to the [`PowerModePanelSpec`] inside `spec`, if present.
#[must_use]
pub fn power_mode_panel(spec: &FlyoutSpec) -> Option<&PowerModePanelSpec> {
    spec.blocks.iter().find_map(|block| match block {
        FlyoutBlock::PowerModePanel(panel) => Some(panel.as_ref()),
        _ => None,
    })
}

/// Returns `true` when Power Mode flyout micro-animations are enabled,
/// honoring both the app animation toggle and OS reduced-motion preferences.
#[must_use]
pub fn power_mode_motion_enabled() -> bool {
    decorative_motion_enabled()
}

/// Returns `true` when `spec` hosts a [`PowerModePanelSpec`].
#[must_use]
pub fn has_power_mode_panel(spec: &FlyoutSpec) -> bool {
    power_mode_panel(spec).is_some()
}

/// Simple 1-D damped spring used for gauge needles and gliding highlights.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring1D {
    pub value: f32,
    pub velocity: f32,
    pub target: f32,
}

impl Spring1D {
    #[must_use]
    pub const fn settled(value: f32) -> Self {
        Self {
            value,
            velocity: 0.0,
            target: value,
        }
    }

    pub fn set_target(&mut self, target: f32, animate: bool) {
        self.target = target;
        if !animate {
            self.value = target;
            self.velocity = 0.0;
        }
    }

    #[must_use]
    pub fn is_settled(&self, pos_eps: f32, vel_eps: f32) -> bool {
        (self.value - self.target).abs() <= pos_eps && self.velocity.abs() <= vel_eps
    }

    /// Advances the spring by `dt_secs` using sub-stepped semi-implicit Euler integration
    /// so behavior stays smooth and unconditionally stable from 30 Hz up to 240 Hz+.
    pub fn step(&mut self, dt_secs: f32, stiffness: f32, damping: f32, pos_eps: f32, vel_eps: f32) {
        if self.is_settled(pos_eps, vel_eps) {
            self.value = self.target;
            self.velocity = 0.0;
            return;
        }
        let dt_total = dt_secs.clamp(0.0, 0.05);
        let substeps = ((dt_total / 0.004).ceil() as u32).clamp(1, 12);
        let h = dt_total / substeps as f32;
        for _ in 0..substeps {
            let accel = -stiffness * (self.value - self.target) - damping * self.velocity;
            self.velocity += accel * h;
            self.value += self.velocity * h;
        }
        if self.is_settled(pos_eps, vel_eps) {
            self.value = self.target;
            self.velocity = 0.0;
        }
    }
}

/// Live animation state for an open Power Mode flyout.
///
/// Only runs while `is_active()` is `true`; once every spring and fade reaches its
/// exact target, `FlyoutState` kills `TIMER_ANIM` so idle wakeups drop to zero.
#[derive(Clone, Debug)]
pub struct PowerModeAnimState {
    pub last_frame: Instant,
    /// Seconds elapsed since the flyout opened (drives staggered row entrance).
    pub entrance_secs: f32,
    pub total_entrance_secs: f32,
    /// Spring-animated needle ratio for the header gauge.
    pub header_needle: Spring1D,
    /// Spring-animated source pill toggle position (`0.0` = battery, `1.0` = plugged in).
    pub source_pill: Spring1D,
    /// Spring-animated highlight vertical index (`row_index as f32`) in the modes list.
    pub mode_highlight: Option<Spring1D>,
    /// Spring-animated highlight vertical index (`row_index as f32`) in the power plan list.
    pub plan_highlight: Option<Spring1D>,
    /// Per-row active blend (`0.0..=1.0`) for smooth `"In use"` tag & accent crossfade.
    pub mode_active_t: Vec<f32>,
    pub positions: HashMap<u32, Spring1D>,
    pub plan_active_t: Vec<f32>,
    /// Smooth per-target hover blend (`0.0..=1.0`).
    pub hover_t: HashMap<u32, f32>,
    /// Tactile per-target press blend (`0.0..=1.0`).
    pub press_t: HashMap<u32, f32>,
    pub hovered_id: Option<u32>,
    pub pressed_id: Option<u32>,
    pub motion_enabled: bool,
}

impl PowerModeAnimState {
    /// Creates initial animation state for a freshly opened flyout.
    #[must_use]
    pub fn new(panel: &PowerModePanelSpec, animate: bool, now: Instant) -> Self {
        let row_count = panel.modes.len() + panel.plans.len() + 1;
        let total_entrance_secs = if animate && row_count > 0 {
            (row_count.saturating_sub(1).min(8) as f32) * ENTRANCE_STAGGER_SECS
                + ENTRANCE_DURATION_SECS
        } else {
            0.0
        };
        let entrance_secs = if animate {
            0.0
        } else {
            total_entrance_secs + 1.0
        };
        let initial_needle = if animate {
            (panel.header_gauge_ratio - 0.14).clamp(0.05, 0.95)
        } else {
            panel.header_gauge_ratio
        };
        let mut header_needle = Spring1D::settled(initial_needle);
        header_needle.set_target(panel.header_gauge_ratio, animate);

        let source_pos = if panel.viewing_battery { 0.0 } else { 1.0 };
        Self {
            last_frame: now,
            entrance_secs,
            total_entrance_secs,
            header_needle,
            source_pill: Spring1D::settled(source_pos),
            mode_highlight: panel
                .active_mode_index()
                .map(|idx| Spring1D::settled(idx as f32)),
            plan_highlight: panel
                .active_plan_index()
                .map(|idx| Spring1D::settled(idx as f32)),
            mode_active_t: panel
                .modes
                .iter()
                .map(|r| if r.active { 1.0 } else { 0.0 })
                .collect(),
            positions: panel
                .plans
                .iter()
                .enumerate()
                .map(|(i, r)| (r.id, Spring1D::settled(i as f32)))
                .collect(),
            plan_active_t: panel
                .plans
                .iter()
                .map(|r| if r.active { 1.0 } else { 0.0 })
                .collect(),
            hover_t: HashMap::new(),
            press_t: HashMap::new(),
            hovered_id: None,
            pressed_id: None,
            motion_enabled: animate,
        }
    }

    /// Creates a fully settled snapshot state (used for offscreen PNG renders and reduced motion).
    #[must_use]
    pub fn settled(panel: &PowerModePanelSpec) -> Self {
        Self::new(panel, false, Instant::now())
    }

    /// Reconciles spring and crossfade targets after a live spec update.
    pub fn sync_spec(&mut self, panel: &PowerModePanelSpec, animate: bool, now: Instant) {
        self.motion_enabled = animate;
        self.last_frame = now;
        self.header_needle
            .set_target(panel.header_gauge_ratio, animate);
        let source_target = if panel.viewing_battery { 0.0 } else { 1.0 };
        self.source_pill.set_target(source_target, animate);

        match (self.mode_highlight.as_mut(), panel.active_mode_index()) {
            (Some(spring), Some(idx)) => spring.set_target(idx as f32, animate),
            (None, Some(idx)) => self.mode_highlight = Some(Spring1D::settled(idx as f32)),
            (_, None) => self.mode_highlight = None,
        }
        match (self.plan_highlight.as_mut(), panel.active_plan_index()) {
            (Some(spring), Some(idx)) => spring.set_target(idx as f32, animate),
            (None, Some(idx)) => self.plan_highlight = Some(Spring1D::settled(idx as f32)),
            (_, None) => self.plan_highlight = None,
        }

        if self.mode_active_t.len() != panel.modes.len() || !animate {
            self.mode_active_t = panel
                .modes
                .iter()
                .map(|r| if r.active { 1.0 } else { 0.0 })
                .collect();
        }
        let old = std::mem::take(&mut self.positions);
        let blends = std::mem::take(&mut self.plan_active_t);
        for (i, row) in panel.plans.iter().enumerate() {
            let mut spring = old.get(&row.id).copied().unwrap_or_else(|| {
                Spring1D::settled(if animate { i as f32 + 0.35 } else { i as f32 })
            });
            let blend = old
                .get(&row.id)
                .filter(|_| animate)
                .and_then(|s| blends.get(s.target as usize))
                .copied()
                .unwrap_or(if row.active { 1.0 } else { 0.0 });
            self.plan_active_t.push(blend);
            spring.set_target(i as f32, animate);
            self.positions.insert(row.id, spring);
        }
        if !animate {
            self.entrance_secs = self.total_entrance_secs + 1.0;
        }
    }

    /// Updates hovered / pressed target ids for smooth micro-interaction transitions.
    pub fn sync_interaction(
        &mut self,
        hovered: Option<u32>,
        pressed: Option<u32>,
        animate: bool,
        now: Instant,
    ) -> bool {
        let changed = self.hovered_id != hovered || self.pressed_id != pressed;
        self.motion_enabled = animate;
        self.hovered_id = hovered;
        self.pressed_id = pressed;
        if !animate {
            self.hover_t.clear();
            if let Some(id) = hovered {
                self.hover_t.insert(id, 1.0);
            }
            self.press_t.clear();
            if let Some(id) = pressed {
                self.press_t.insert(id, 1.0);
            }
            return changed;
        }
        if changed {
            self.last_frame = now;
            if let Some(id) = hovered {
                self.hover_t.entry(id).or_insert(0.0);
            }
            if let Some(id) = pressed {
                self.press_t.entry(id).or_insert(0.0);
            }
        }
        changed
    }

    /// Advances all active animations to `now`, returning `true` when pixels changed.
    pub fn step(&mut self, panel: &PowerModePanelSpec, now: Instant) -> bool {
        let dt = now
            .saturating_duration_since(self.last_frame)
            .as_secs_f32()
            .clamp(0.0, 0.05);
        self.last_frame = now;
        self.step_dt(panel, dt)
    }

    /// Pure deterministic step by `dt` seconds (directly unit-testable without sleeps).
    pub fn step_dt(&mut self, panel: &PowerModePanelSpec, dt: f32) -> bool {
        if !self.motion_enabled {
            return false;
        }
        let mut changed = false;
        for spring in self.positions.values_mut() {
            if !spring.is_settled(0.002, 0.015) {
                spring.step(dt, HIGHLIGHT_STIFFNESS, HIGHLIGHT_DAMPING, 0.002, 0.015);
                changed = true;
            }
        }

        if self.entrance_secs < self.total_entrance_secs {
            self.entrance_secs = (self.entrance_secs + dt).min(self.total_entrance_secs);
            changed = true;
        }

        if !self.header_needle.is_settled(0.0015, 0.015) {
            self.header_needle
                .step(dt, NEEDLE_STIFFNESS, NEEDLE_DAMPING, 0.0015, 0.015);
            changed = true;
        }

        if !self.source_pill.is_settled(0.002, 0.015) {
            self.source_pill
                .step(dt, HIGHLIGHT_STIFFNESS, HIGHLIGHT_DAMPING, 0.002, 0.015);
            changed = true;
        }

        if let Some(ref mut spring) = self.mode_highlight
            && !spring.is_settled(0.002, 0.015)
        {
            spring.step(dt, HIGHLIGHT_STIFFNESS, HIGHLIGHT_DAMPING, 0.002, 0.015);
            changed = true;
        }

        if let Some(ref mut spring) = self.plan_highlight
            && !spring.is_settled(0.002, 0.015)
        {
            spring.step(dt, HIGHLIGHT_STIFFNESS, HIGHLIGHT_DAMPING, 0.002, 0.015);
            changed = true;
        }

        let cf_step = if CROSSFADE_DURATION_SECS > 0.0 {
            dt / CROSSFADE_DURATION_SECS
        } else {
            1.0
        };
        for (slot, row) in self.mode_active_t.iter_mut().zip(&panel.modes) {
            let target = if row.active { 1.0 } else { 0.0 };
            let next = approach(*slot, target, cf_step);
            if (next - *slot).abs() > f32::EPSILON {
                *slot = next;
                changed = true;
            }
        }
        for (slot, row) in self.plan_active_t.iter_mut().zip(&panel.plans) {
            let target = if row.active { 1.0 } else { 0.0 };
            let next = approach(*slot, target, cf_step);
            if (next - *slot).abs() > f32::EPSILON {
                *slot = next;
                changed = true;
            }
        }

        let hover_step = dt / HOVER_DURATION_SECS;
        if let Some(id) = self.hovered_id {
            self.hover_t.entry(id).or_insert(0.0);
        }
        self.hover_t.retain(|&id, val| {
            let target = if self.hovered_id == Some(id) {
                1.0
            } else {
                0.0
            };
            let next = approach(*val, target, hover_step);
            if (next - *val).abs() > f32::EPSILON {
                *val = next;
                changed = true;
            }
            *val > 0.001 || target > 0.0
        });

        if let Some(id) = self.pressed_id {
            self.press_t.entry(id).or_insert(0.0);
        }
        self.press_t.retain(|&id, val| {
            let target = if self.pressed_id == Some(id) {
                1.0
            } else {
                0.0
            };
            let step = if target > *val {
                dt / PRESS_IN_DURATION_SECS
            } else {
                dt / PRESS_OUT_DURATION_SECS
            };
            let next = approach(*val, target, step);
            if (next - *val).abs() > f32::EPSILON {
                *val = next;
                changed = true;
            }
            *val > 0.001 || target > 0.0
        });

        changed
    }

    /// Returns `true` strictly while any spring, stagger, hover, or press is in flight.
    /// When `false`, the flyout kills its animation timer for zero idle wakeups.
    #[must_use]
    pub fn is_active(&self, panel: &PowerModePanelSpec) -> bool {
        if !self.motion_enabled {
            return false;
        }
        if self.entrance_secs < self.total_entrance_secs {
            return true;
        }
        if self.positions.values().any(|s| !s.is_settled(0.002, 0.015))
            || !self.header_needle.is_settled(0.0015, 0.015)
            || !self.source_pill.is_settled(0.002, 0.015)
        {
            return true;
        }
        if self
            .mode_highlight
            .is_some_and(|s| !s.is_settled(0.002, 0.015))
            || self
                .plan_highlight
                .is_some_and(|s| !s.is_settled(0.002, 0.015))
        {
            return true;
        }
        if self
            .mode_active_t
            .iter()
            .zip(&panel.modes)
            .any(|(&v, r)| (v - if r.active { 1.0 } else { 0.0 }).abs() > 0.001)
            || self
                .plan_active_t
                .iter()
                .zip(&panel.plans)
                .any(|(&v, r)| (v - if r.active { 1.0 } else { 0.0 }).abs() > 0.001)
        {
            return true;
        }
        if self.hover_t.iter().any(|(&id, &v)| {
            let target = if self.hovered_id == Some(id) {
                1.0
            } else {
                0.0
            };
            (v - target).abs() > 0.001
        }) {
            return true;
        }
        if self.press_t.iter().any(|(&id, &v)| {
            let target = if self.pressed_id == Some(id) {
                1.0
            } else {
                0.0
            };
            (v - target).abs() > 0.001
        }) {
            return true;
        }
        false
    }

    /// Returns `(opacity, y_offset_dips)` for staggered entrance item `order`.
    #[must_use]
    pub fn entrance_for(&self, order: usize) -> (f32, f32) {
        if !self.motion_enabled || self.entrance_secs >= self.total_entrance_secs {
            return (1.0, 0.0);
        }
        let delay = order.min(8) as f32 * ENTRANCE_STAGGER_SECS;
        let t = ((self.entrance_secs - delay) / ENTRANCE_DURATION_SECS).clamp(0.0, 1.0);
        let eased = 1.0 - (1.0 - t).powi(3);
        (eased, (1.0 - eased) * ENTRANCE_SLIDE_DIPS)
    }

    #[must_use]
    pub fn hover_amount(&self, id: u32) -> f32 {
        self.hover_t.get(&id).copied().unwrap_or(0.0)
    }

    #[must_use]
    pub fn press_amount(&self, id: u32) -> f32 {
        self.press_t.get(&id).copied().unwrap_or(0.0)
    }
}

#[must_use]
fn approach(current: f32, target: f32, step: f32) -> f32 {
    let step = step.clamp(0.0, 1.0);
    if target > current {
        (current + step).min(target)
    } else {
        (current - step).max(target)
    }
}

#[must_use]
fn lerp_rgb(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    let mix = |x: u8, y: u8| -> u8 {
        (f32::from(x) + (f32::from(y) - f32::from(x)) * t)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    (mix(a.0, b.0), mix(a.1, b.1), mix(a.2, b.2))
}

// --- Shared Direct2D Vector Gauge Painter ---

/// Paints a crisp, anti-aliased speedometer gauge icon using Direct2D vector paths.
///
/// Shared between the dock pill (`ID2D1DeviceContext`) and the Power Mode flyout
/// (`ID2D1DCRenderTarget`) so the gauge identity stays consistent across surfaces.
///
/// `ratio` is clamped to `[0.0, 1.0]`: `0.14` ≈ Efficiency (left), `0.50` = Balanced
/// (up), `0.88` ≈ Performance (right).
#[allow(clippy::too_many_arguments)]
pub fn draw_power_gauge_d2d(
    factory: &ID2D1Factory1,
    target: &ID2D1RenderTarget,
    cx: f32,
    cy: f32,
    radius: f32,
    ratio: f32,
    stroke_w: f32,
    track_col: D2D1_COLOR_F,
    arc_col: D2D1_COLOR_F,
    needle_col: D2D1_COLOR_F,
) -> bool {
    let radius = radius.max(3.0);
    let stroke_w = stroke_w.max(1.0);
    let ratio = if ratio.is_finite() {
        ratio.clamp(0.0, 1.0)
    } else {
        0.5
    };

    // Visual center shifted slightly down because the open-bottom 240° horseshoe arc
    // leaves empty space below the pivot.
    let gy = cy + radius * 0.12;
    let start_deg: f32 = 150.0;
    let sweep_deg: f32 = 240.0;
    let end_deg: f32 = start_deg + sweep_deg;
    let active_deg = needle_degrees(ratio);

    let style_props = D2D1_STROKE_STYLE_PROPERTIES {
        startCap: D2D1_CAP_STYLE_ROUND,
        endCap: D2D1_CAP_STYLE_ROUND,
        lineJoin: D2D1_LINE_JOIN_ROUND,
        ..Default::default()
    };

    // SAFETY: `factory` and `target` are live Direct2D objects bound for this paint frame.
    let result: windows::core::Result<()> = (|| unsafe {
        let stroke_style = windows::Win32::Graphics::Direct2D::ID2D1Factory::CreateStrokeStyle(
            factory,
            &style_props,
            None,
        )?;
        let track_brush = target.CreateSolidColorBrush(&track_col, None)?;
        let arc_brush = target.CreateSolidColorBrush(&arc_col, None)?;
        let needle_brush = target.CreateSolidColorBrush(&needle_col, None)?;

        let draw_arc = |from_deg: f32,
                        to_deg: f32,
                        brush: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
                        width: f32|
         -> windows::core::Result<()> {
            let span = (to_deg - from_deg).clamp(0.0, 359.0);
            if span < 1.0 {
                return Ok(());
            }
            let r0 = from_deg.to_radians();
            let r1 = (from_deg + span).to_radians();
            let p0 = Vector2 {
                X: cx + radius * r0.cos(),
                Y: gy + radius * r0.sin(),
            };
            let p1 = Vector2 {
                X: cx + radius * r1.cos(),
                Y: gy + radius * r1.sin(),
            };
            let geom = factory.CreatePathGeometry()?;
            let sink = geom.Open()?;
            sink.BeginFigure(p0, D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddArc(&D2D1_ARC_SEGMENT {
                point: p1,
                size: D2D_SIZE_F {
                    width: radius,
                    height: radius,
                },
                rotationAngle: 0.0,
                sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                arcSize: if span > 180.0 {
                    D2D1_ARC_SIZE_LARGE
                } else {
                    D2D1_ARC_SIZE_SMALL
                },
            });
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            sink.Close()?;
            target.DrawGeometry(&geom, brush, width, &stroke_style);
            Ok(())
        };

        // 1. Background dial track arc.
        draw_arc(start_deg, end_deg, &track_brush, stroke_w)?;

        // 2. Filled active progress arc sweeping up to the needle angle.
        if ratio > 0.02 {
            draw_arc(start_deg, active_deg, &arc_brush, stroke_w * 1.08)?;
        }

        // 3. Subtle dial tick accents on medium/large gauges for crisp instrument craft.
        if radius >= 8.5 {
            let tick_inner = radius * 0.76;
            let tick_outer = radius * 0.89;
            for tick_ratio in [0.14_f32, 0.50, 0.88] {
                let rad = needle_degrees(tick_ratio).to_radians();
                let (c, s) = (rad.cos(), rad.sin());
                let p0 = Vector2 {
                    X: cx + tick_inner * c,
                    Y: gy + tick_inner * s,
                };
                let p1 = Vector2 {
                    X: cx + tick_outer * c,
                    Y: gy + tick_outer * s,
                };
                target.DrawLine(
                    p0,
                    p1,
                    &track_brush,
                    (stroke_w * 0.6).max(0.8),
                    &stroke_style,
                );
            }
        }

        // 4. Tapered needle pointing along `active_deg`.
        let needle_rad = active_deg.to_radians();
        let needle_len = radius * 0.72;
        let tip = Vector2 {
            X: cx + needle_len * needle_rad.cos(),
            Y: gy + needle_len * needle_rad.sin(),
        };
        let pivot = Vector2 { X: cx, Y: gy };
        target.DrawLine(pivot, tip, &needle_brush, stroke_w * 1.05, &stroke_style);

        // 5. Crisp pivot dot.
        let dot_r = (stroke_w * 0.92).max(1.3);
        target.FillEllipse(
            &windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE {
                point: pivot,
                radiusX: dot_r,
                radiusY: dot_r,
            },
            &needle_brush,
        );
        Ok(())
    })();
    result.is_ok()
}

// --- Layout & Hit Targets ---

/// Computed physical-pixel layout geometry of a [`PowerModePanelSpec`].
pub struct PowerModePanelLayout {
    pub total_height_px: i32,
    pub header_top: i32,
    pub header_bottom: i32,
    pub switcher_rect: Option<(i32, i32, i32, i32)>,
    pub mode_label_top: i32,
    pub modes_top: i32,
    pub mode_row_stride: i32,
    pub row_height_px: i32,
    pub status_note_top: Option<i32>,
    pub divider1_y: i32,
    pub plan_label_top: i32,
    pub plans_top: i32,
    pub divider2_y: i32,
    pub footer_top: i32,
    pub footer_bottom: i32,
}

/// Computes exact physical-pixel geometry shared by layout, hit-testing, and painting.
#[must_use]
pub fn compute_panel_layout(
    panel: &PowerModePanelSpec,
    pad: i32,
    content_w: i32,
    top_y: i32,
    dpi: f32,
) -> PowerModePanelLayout {
    let s = |v: f32| (v * dpi).round() as i32;
    let mut y = top_y;

    let header_top = y;
    let header_h = s(HEADER_HEIGHT_DIPS);
    let header_bottom = header_top + header_h;

    let switcher_rect = if panel.has_battery {
        let sw_h = s(SWITCHER_HEIGHT_DIPS);
        let sw_w = s(158.0).min((content_w * 56 / 100).max(s(120.0)));
        let sw_l = pad + content_w - sw_w;
        let sw_t = header_top + (header_h - sw_h) / 2;
        Some((sw_l, sw_t, sw_l + sw_w, sw_t + sw_h))
    } else {
        None
    };

    y = header_bottom + s(HEADER_GAP_DIPS);

    let mode_label_top = y;
    y += s(SECTION_LABEL_HEIGHT_DIPS) + s(SECTION_LABEL_GAP_DIPS);

    let status_note_top = if panel.status_note.is_some() {
        let top = y;
        y += s(STATUS_NOTE_HEIGHT_DIPS) + s(STATUS_NOTE_GAP_DIPS);
        Some(top)
    } else {
        None
    };

    let modes_top = y;
    let row_height_px = s(ROW_HEIGHT_DIPS);
    let row_gap_px = s(ROW_GAP_DIPS);
    let mode_row_stride = row_stride_px(dpi) as i32;
    if !panel.modes.is_empty() {
        y += panel.modes.len() as i32 * row_height_px
            + (panel.modes.len().saturating_sub(1) as i32) * row_gap_px;
    }

    let div_gap = s(SECTION_DIVIDER_GAP_DIPS);
    let divider1_y = y + div_gap / 2;
    y += div_gap;

    let plan_label_top = y;
    y += s(SECTION_LABEL_HEIGHT_DIPS) + s(SECTION_LABEL_GAP_DIPS);

    let plans_top = y;
    if panel.plans.is_empty() {
        y += row_height_px;
    } else {
        y += panel.plans.len() as i32 * row_height_px
            + (panel.plans.len().saturating_sub(1) as i32) * row_gap_px;
    }

    let foot_gap = s(FOOTER_DIVIDER_GAP_DIPS);
    let divider2_y = y + foot_gap / 2;
    y += foot_gap;

    let footer_top = y;
    let footer_bottom = footer_top + s(FOOTER_HEIGHT_DIPS);
    y = footer_bottom;

    PowerModePanelLayout {
        total_height_px: (y - top_y).max(0),
        header_top,
        header_bottom,
        switcher_rect,
        mode_label_top,
        modes_top,
        mode_row_stride,
        row_height_px,
        status_note_top,
        divider1_y,
        plan_label_top,
        plans_top,
        divider2_y,
        footer_top,
        footer_bottom,
    }
}

/// Height contribution (physical px) for `FlyoutBlock::PowerModePanel`.
#[must_use]
pub fn power_mode_panel_height_px(panel: &PowerModePanelSpec, content_w: i32, dpi: f32) -> i32 {
    compute_panel_layout(panel, 0, content_w, 0, dpi).total_height_px
}

/// Registers every interactive hit target of `panel` and returns its vertical height in px.
pub fn layout_power_mode_panel(
    panel: &PowerModePanelSpec,
    pad: i32,
    content_w: i32,
    top_y: i32,
    dpi: f32,
    targets: &mut Vec<HitTarget>,
) -> i32 {
    let layout = compute_panel_layout(panel, pad, content_w, top_y, dpi);
    let right = pad + content_w;

    if let Some((sl, st, sr, sb)) = layout.switcher_rect {
        let mid = (sl + sr) / 2;
        targets.push(HitTarget::click(
            panel.battery_tab_id,
            rect_i32(sl, st, mid, sb),
        ));
        targets.push(HitTarget::click(
            panel.plugged_tab_id,
            rect_i32(mid, st, sr, sb),
        ));
    }

    for (i, row) in panel.modes.iter().enumerate() {
        if !row.enabled {
            continue;
        }
        let ry = layout.modes_top + i as i32 * layout.mode_row_stride;
        targets.push(HitTarget::click(
            row.id,
            rect_i32(pad, ry, right, ry + layout.row_height_px),
        ));
    }

    for (i, row) in panel.plans.iter().enumerate() {
        if !row.enabled {
            continue;
        }
        let ry = layout.plans_top + i as i32 * layout.mode_row_stride;
        let split = if row.pin.is_some() {
            right - (34.0 * dpi).round() as i32
        } else {
            right
        };
        targets.push(HitTarget::click(
            row.id,
            rect_i32(pad, ry, split, ry + layout.row_height_px),
        ));
        if row.pin.is_some() {
            targets.push(HitTarget::click(
                row.id | POWER_PIN_BIT,
                rect_i32(split, ry, right, ry + layout.row_height_px),
            ));
        }
    }

    targets.push(HitTarget::click(
        panel.more_settings_id,
        rect_i32(pad, layout.footer_top, right, layout.footer_bottom),
    ));

    layout.total_height_px
}

/// Keyboard arrow/Home/End navigation for a Power Mode flyout.
///
/// Returns the next focused target index, or `None` when `key` is not handled here.
#[must_use]
pub fn power_mode_key_target(
    panel: &PowerModePanelSpec,
    key: u16,
    current: Option<usize>,
    target_ids: &[u32],
) -> Option<usize> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        VK_DOWN, VK_END, VK_HOME, VK_LEFT, VK_RIGHT, VK_UP,
    };
    let count = target_ids.len();
    if count == 0 {
        return None;
    }
    match key {
        VK_DOWN => Some(match current {
            Some(idx) => (idx + 1) % count,
            None => 0,
        }),
        VK_UP => Some(match current {
            Some(idx) => (idx + count - 1) % count,
            None => count - 1,
        }),
        VK_HOME => Some(0),
        VK_END => Some(count - 1),
        VK_LEFT | VK_RIGHT if panel.has_battery => {
            let cur_id = current.and_then(|idx| target_ids.get(idx).copied());
            let target_id = if cur_id == Some(panel.battery_tab_id) {
                panel.plugged_tab_id
            } else if cur_id == Some(panel.plugged_tab_id) || key == VK_LEFT {
                panel.battery_tab_id
            } else {
                panel.plugged_tab_id
            };
            target_ids.iter().position(|&id| id == target_id)
        }
        _ => None,
    }
}

/// Paints the entire Power Mode panel inside `d2d` using active design palette tokens.
#[allow(clippy::too_many_arguments)]
pub fn paint_power_mode_panel(
    d2d: &mut DcD2d,
    panel: &PowerModePanelSpec,
    anim: &PowerModeAnimState,
    pad: i32,
    content_w: i32,
    top_y: i32,
    dpi: f32,
    is_dark: bool,
    pal: &Palette,
    system_ink: Option<Rgb>,
    hovered_id: Option<u32>,
    focused_id: Option<u32>,
) -> i32 {
    let sf = |v: f32| v * dpi;
    let layout = compute_panel_layout(panel, pad, content_w, top_y, dpi);
    let left_f = pad as f32;
    let right_f = (pad + content_w) as f32;
    let primary_rgb = system_ink.unwrap_or(pal.text_primary);
    let secondary_rgb = system_ink.unwrap_or(pal.text_secondary);
    let accent_rgb = system_ink.unwrap_or(pal.accent);
    let sep_col = d2d_rgba(pal.sep_rgb, if is_dark { 0.85 } else { 1.0 });

    // --- 1. Header row: live spring-animated gauge + title + optional battery/AC switcher ---
    let header_mid_y = (layout.header_top + layout.header_bottom) as f32 * 0.5;
    let gauge_r = sf(9.5);
    let gauge_cx = left_f + sf(12.0);
    let _ = draw_power_gauge_d2d(
        d2d.factory(),
        d2d.target(),
        gauge_cx,
        header_mid_y,
        gauge_r,
        anim.header_needle.value,
        sf(1.85),
        d2d_rgba(secondary_rgb, if is_dark { 0.30 } else { 0.25 }),
        d2d_rgba(accent_rgb, 0.95),
        d2d_rgba(accent_rgb, 1.0),
    );

    let title_left = gauge_cx + gauge_r + sf(9.0);
    let title_right = layout
        .switcher_rect
        .map_or(right_f, |(sl, _, _, _)| sl as f32 - sf(8.0));
    d2d.draw_text(
        &panel.title,
        d2d_rect(
            title_left,
            layout.header_top as f32,
            title_right.max(title_left + sf(40.0)),
            layout.header_bottom as f32,
        ),
        sf(14.5),
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        TextAlign::Left,
        d2d_rgba(primary_rgb, 1.0),
        false,
    );

    // Compact source switcher pill (shown strictly when `has_battery` is true).
    if let Some((sl, st, sr, sb)) = layout.switcher_rect {
        let (sl_f, st_f, sr_f, sb_f) = (sl as f32, st as f32, sr as f32, sb as f32);
        let sw_r = sf(7.0);
        d2d.fill_rrect_bordered(
            sl_f,
            st_f,
            sr_f,
            sb_f,
            sw_r,
            d2d_rgba(pal.elevated, if is_dark { 0.92 } else { 1.0 }),
            d2d_rgba(pal.border_rgb, if is_dark { 0.70 } else { 0.90 }),
            sf(1.0),
        );
        let inset = sf(2.0);
        let seg_w = (sr_f - sl_f - inset * 2.0) * 0.5;
        let thumb_x = sl_f + inset + seg_w * anim.source_pill.value.clamp(0.0, 1.0);
        d2d.fill_rrect_bordered(
            thumb_x,
            st_f + inset,
            thumb_x + seg_w,
            sb_f - inset,
            sf(5.5),
            d2d_rgba(accent_rgb, if is_dark { 0.22 } else { 0.14 }),
            d2d_rgba(accent_rgb, if is_dark { 0.50 } else { 0.36 }),
            sf(1.0),
        );

        let tabs = [
            (
                panel.battery_tab_id,
                &panel.battery_tab_label,
                sl_f + inset,
                sl_f + inset + seg_w,
                panel.viewing_battery,
                panel.live_on_battery,
            ),
            (
                panel.plugged_tab_id,
                &panel.plugged_tab_label,
                sl_f + inset + seg_w,
                sr_f - inset,
                !panel.viewing_battery,
                !panel.live_on_battery,
            ),
        ];
        for (tab_id, label, tl, tr, selected, is_live) in tabs {
            let h_t = anim.hover_amount(tab_id).max(
                if hovered_id == Some(tab_id) && !anim.motion_enabled {
                    1.0
                } else {
                    0.0
                },
            );
            if !selected && h_t > 0.01 {
                d2d.fill_rrect(
                    tl,
                    st_f + inset,
                    tr,
                    sb_f - inset,
                    sf(5.5),
                    d2d_rgba(pal.hover, h_t * if is_dark { 0.65 } else { 0.80 }),
                );
            }
            if focused_id == Some(tab_id) {
                d2d.stroke_rrect(
                    tl + sf(0.5),
                    st_f + inset + sf(0.5),
                    tr - sf(0.5),
                    sb_f - inset - sf(0.5),
                    sf(5.5),
                    d2d_rgba(accent_rgb, 0.90),
                    sf(1.25),
                );
            }
            let txt_col = if selected {
                d2d_rgba(accent_rgb, 1.0)
            } else {
                d2d_rgba(lerp_rgb(secondary_rgb, primary_rgb, h_t), 1.0)
            };
            let dot_pad = if is_live { sf(8.0) } else { 0.0 };
            if is_live {
                d2d.fill_circle(
                    tl + sf(5.5),
                    (st_f + sb_f) * 0.5,
                    sf(2.0),
                    d2d_rgba(accent_rgb, if selected { 1.0 } else { 0.72 }),
                );
            }
            d2d.draw_text(
                label,
                d2d_rect(tl + dot_pad + sf(2.0), st_f, tr - sf(3.0), sb_f),
                sf(10.5),
                if selected {
                    DWRITE_FONT_WEIGHT_SEMI_BOLD
                } else {
                    DWRITE_FONT_WEIGHT_MEDIUM
                },
                TextAlign::Center,
                txt_col,
                false,
            );
        }
    }

    // --- 2. Mode section heading ("On battery" or "Plugged in") ---
    d2d.draw_text(
        &panel.mode_section_label,
        d2d_rect(
            left_f + sf(2.0),
            layout.mode_label_top as f32,
            right_f,
            (layout.mode_label_top + (SECTION_LABEL_HEIGHT_DIPS * dpi).round() as i32) as f32,
        ),
        sf(11.5),
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        TextAlign::Left,
        d2d_rgba(secondary_rgb, 0.92),
        false,
    );

    // Optional graceful degradation status banner (e.g., AccessDenied / Unsupported).
    if let (Some(note_top), Some(note)) = (layout.status_note_top, panel.status_note.as_deref()) {
        let nt_f = note_top as f32;
        let nb_f = nt_f + sf(STATUS_NOTE_HEIGHT_DIPS);
        d2d.fill_rrect_bordered(
            left_f,
            nt_f,
            right_f,
            nb_f,
            sf(7.0),
            d2d_rgba(pal.warning, if is_dark { 0.14 } else { 0.12 }),
            d2d_rgba(pal.warning, if is_dark { 0.36 } else { 0.30 }),
            sf(1.0),
        );
        d2d.draw_text(
            note,
            d2d_rect(left_f + sf(9.0), nt_f, right_f - sf(9.0), nb_f),
            sf(11.0),
            DWRITE_FONT_WEIGHT_MEDIUM,
            TextAlign::Left,
            d2d_rgba(primary_rgb, 0.92),
            false,
        );
    }

    // --- 3. Power mode rows + gliding highlight capsule ---
    paint_row_section(
        d2d,
        &panel.modes,
        &anim.mode_active_t,
        anim.mode_highlight,
        &panel.in_use_label,
        left_f,
        right_f,
        layout.modes_top as f32,
        layout.row_height_px as f32,
        layout.mode_row_stride as f32,
        0,
        dpi,
        is_dark,
        pal,
        primary_rgb,
        secondary_rgb,
        accent_rgb,
        anim,
        hovered_id,
        focused_id,
    );

    // --- 4. Section divider ---
    d2d.draw_line(
        left_f + sf(2.0),
        layout.divider1_y as f32,
        right_f - sf(2.0),
        layout.divider1_y as f32,
        sep_col,
        sf(1.0).max(1.0),
    );

    // --- 5. "Power plan" section heading + rows ---
    d2d.draw_text(
        &panel.plan_section_label,
        d2d_rect(
            left_f + sf(2.0),
            layout.plan_label_top as f32,
            right_f,
            (layout.plan_label_top + (SECTION_LABEL_HEIGHT_DIPS * dpi).round() as i32) as f32,
        ),
        sf(11.5),
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        TextAlign::Left,
        d2d_rgba(secondary_rgb, 0.92),
        false,
    );

    if panel.plans.is_empty() {
        d2d.draw_text(
            &panel.empty_plans_label,
            d2d_rect(
                left_f + sf(10.0),
                layout.plans_top as f32,
                right_f - sf(10.0),
                (layout.plans_top + layout.row_height_px) as f32,
            ),
            sf(12.0),
            DWRITE_FONT_WEIGHT_NORMAL,
            TextAlign::Left,
            d2d_rgba(secondary_rgb, 0.85),
            false,
        );
    } else {
        paint_row_section(
            d2d,
            &panel.plans,
            &anim.plan_active_t,
            anim.plan_highlight,
            &panel.in_use_label,
            left_f,
            right_f,
            layout.plans_top as f32,
            layout.row_height_px as f32,
            layout.mode_row_stride as f32,
            panel.modes.len(),
            dpi,
            is_dark,
            pal,
            primary_rgb,
            secondary_rgb,
            accent_rgb,
            anim,
            hovered_id,
            focused_id,
        );
    }

    // --- 6. Footer divider + "More power settings" link ---
    d2d.draw_line(
        left_f + sf(2.0),
        layout.divider2_y as f32,
        right_f - sf(2.0),
        layout.divider2_y as f32,
        sep_col,
        sf(1.0).max(1.0),
    );

    let footer_order = panel.modes.len() + panel.plans.len();
    let (foot_alpha, foot_slide) = anim.entrance_for(footer_order);
    let foot_t = layout.footer_top as f32 + sf(foot_slide);
    let foot_b = layout.footer_bottom as f32 + sf(foot_slide);
    let foot_hover = anim.hover_amount(panel.more_settings_id).max(
        if hovered_id == Some(panel.more_settings_id) && !anim.motion_enabled {
            1.0
        } else {
            0.0
        },
    );
    let foot_press = anim.press_amount(panel.more_settings_id);
    let foot_inset = sf(1.5) * foot_press;
    if foot_hover > 0.01 || foot_press > 0.01 {
        let bg_alpha = (foot_hover * if is_dark { 0.72 } else { 0.85 } + foot_press * 0.14)
            .clamp(0.0, 1.0)
            * foot_alpha;
        d2d.fill_rrect(
            left_f + foot_inset,
            foot_t,
            right_f - foot_inset,
            foot_b,
            sf(8.0),
            d2d_rgba(pal.hover, bg_alpha),
        );
    }
    if focused_id == Some(panel.more_settings_id) {
        d2d.stroke_rrect(
            left_f + sf(0.5),
            foot_t + sf(0.5),
            right_f - sf(0.5),
            foot_b - sf(0.5),
            sf(8.0),
            d2d_rgba(accent_rgb, 0.90 * foot_alpha),
            sf(1.4),
        );
    }
    let link_rgb = lerp_rgb(secondary_rgb, accent_rgb, foot_hover.max(foot_press));
    let link_col = d2d_rgba(link_rgb, foot_alpha);
    d2d.draw_glyph(
        '\u{E713}',
        d2d_rect(left_f + sf(10.0), foot_t, left_f + sf(26.0), foot_b),
        sf(13.0),
        link_col,
    );
    d2d.draw_text(
        &panel.more_settings_label,
        d2d_rect(left_f + sf(32.0), foot_t, right_f - sf(28.0), foot_b),
        sf(12.5),
        DWRITE_FONT_WEIGHT_MEDIUM,
        TextAlign::Left,
        link_col,
        false,
    );
    d2d.draw_glyph(
        '\u{E76C}',
        d2d_rect(
            right_f - sf(24.0) + sf(2.0) * foot_hover,
            foot_t,
            right_f - sf(8.0) + sf(2.0) * foot_hover,
            foot_b,
        ),
        sf(10.5),
        d2d_rgba(link_rgb, 0.78 * foot_alpha),
    );

    layout.total_height_px
}

#[allow(clippy::too_many_arguments)]
fn paint_row_section(
    d2d: &mut DcD2d,
    rows: &[PowerModeRow],
    active_blends: &[f32],
    highlight_spring: Option<Spring1D>,
    in_use_label: &str,
    left_f: f32,
    right_f: f32,
    section_top: f32,
    row_h: f32,
    row_stride: f32,
    stagger_offset: usize,
    dpi: f32,
    is_dark: bool,
    pal: &Palette,
    primary_rgb: Rgb,
    secondary_rgb: Rgb,
    accent_rgb: Rgb,
    anim: &PowerModeAnimState,
    hovered_id: Option<u32>,
    focused_id: Option<u32>,
) {
    let sf = |v: f32| v * dpi;
    let row_r = sf(9.0);

    // Paint non-selected hover backdrops beneath the gliding highlight capsule.
    for (i, row) in rows.iter().enumerate() {
        let (alpha, slide) = anim.entrance_for(stagger_offset + i);
        let ry = section_top
            + anim.positions.get(&row.id).map_or(i as f32, |s| s.value) * row_stride
            + sf(slide);
        let h_t = anim
            .hover_amount(row.id)
            .max(anim.hover_amount(row.id | POWER_PIN_BIT))
            .max(
                if hovered_id.map(|id| id & !POWER_PIN_BIT) == Some(row.id) && !anim.motion_enabled
                {
                    1.0
                } else {
                    0.0
                },
            );
        let p_t = anim.press_amount(row.id);
        let active_t = active_blends
            .get(i)
            .copied()
            .unwrap_or(if row.active { 1.0 } else { 0.0 });
        if row.enabled && (h_t > 0.01 || p_t > 0.01) {
            let inset = sf(1.5) * p_t;
            let non_active = (1.0 - active_t * 0.75).clamp(0.25, 1.0);
            let fill_alpha =
                (h_t * if is_dark { 0.72 } else { 0.85 } + p_t * 0.16) * non_active * alpha;
            d2d.fill_rrect(
                left_f + inset,
                ry,
                right_f - inset,
                ry + row_h,
                row_r,
                d2d_rgba(pal.hover, fill_alpha.clamp(0.0, 1.0)),
            );
        }
    }

    // Gliding active selection highlight capsule + sleek left accent bar.
    if let Some(spring) = highlight_spring
        && !rows.is_empty()
    {
        let clamped_idx = spring.value.clamp(0.0, rows.len().saturating_sub(1) as f32);
        let active_order = stagger_offset + clamped_idx.round() as usize;
        let (hl_alpha, hl_slide) = anim.entrance_for(active_order);
        let hl_y = section_top + clamped_idx * row_stride + sf(hl_slide);
        let active_press = rows
            .get(clamped_idx.round() as usize)
            .map_or(0.0, |r| anim.press_amount(r.id));
        let hl_inset = sf(1.5) * active_press;

        let fill_col = d2d_rgba(
            accent_rgb,
            (if is_dark { 0.15 } else { 0.11 } + active_press * 0.04) * hl_alpha,
        );
        let stroke_col = d2d_rgba(accent_rgb, (if is_dark { 0.40 } else { 0.32 }) * hl_alpha);
        d2d.fill_rrect_bordered(
            left_f + hl_inset,
            hl_y,
            right_f - hl_inset,
            hl_y + row_h,
            row_r,
            fill_col,
            stroke_col,
            sf(1.0),
        );

        // Crisp 3 DIP vertical accent indicator pill anchored to the gliding highlight.
        let bar_h = row_h * 0.46;
        let bar_y = hl_y + (row_h - bar_h) * 0.5;
        d2d.fill_rrect(
            left_f + hl_inset + sf(2.0),
            bar_y,
            left_f + hl_inset + sf(5.0),
            bar_y + bar_h,
            sf(1.5),
            d2d_rgba(accent_rgb, 0.95 * hl_alpha),
        );
    }

    // Reserve measured width for the right-aligned `"In use"` tag so long plan names ellipsize cleanly.
    let tag_text_w =
        d2d.measure_text_width(in_use_label, sf(11.0), DWRITE_FONT_WEIGHT_SEMI_BOLD, false);
    let tag_pill_w = tag_text_w.max(sf(30.0)) + sf(16.0);

    // Paint each row's gauge icon, title, focus ring, and cross-fading `"In use"` tag.
    for (i, row) in rows.iter().enumerate() {
        let (alpha, slide) = anim.entrance_for(stagger_offset + i);
        if alpha <= 0.01 {
            continue;
        }
        let ry = section_top
            + anim.positions.get(&row.id).map_or(i as f32, |s| s.value) * row_stride
            + sf(slide);
        let mid_y = ry + row_h * 0.5;
        let active_t = active_blends
            .get(i)
            .copied()
            .unwrap_or(if row.active { 1.0 } else { 0.0 });
        let h_t = anim
            .hover_amount(row.id)
            .max(anim.hover_amount(row.id | POWER_PIN_BIT))
            .max(
                if hovered_id.map(|id| id & !POWER_PIN_BIT) == Some(row.id) && !anim.motion_enabled
                {
                    1.0
                } else {
                    0.0
                },
            );
        let p_t = anim.press_amount(row.id);
        let disabled_mul = if row.enabled { 1.0 } else { 0.48 };
        let row_alpha = alpha * disabled_mul;
        let press_shift = sf(1.0) * p_t;

        if focused_id.map(|id| id & !POWER_PIN_BIT) == Some(row.id) {
            d2d.stroke_rrect(
                left_f + sf(0.5),
                ry + sf(0.5),
                right_f - sf(0.5),
                ry + row_h - sf(0.5),
                row_r,
                d2d_rgba(accent_rgb, 0.92 * alpha),
                sf(1.4),
            );
        }

        // Row gauge icon whose needle reflects the row's mode/plan profile.
        let icon_cx = left_f + sf(22.0) + press_shift;
        let icon_r = sf(7.8);
        if stagger_offset != 0 && row.pin.is_none() {
            d2d.draw_text(
                &row.label,
                d2d_rect(left_f, ry, right_f, ry + row_h),
                sf(12.5),
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                TextAlign::Center,
                d2d_rgba(accent_rgb, row_alpha),
                false,
            );
            continue;
        }
        let icon_idle = lerp_rgb(secondary_rgb, primary_rgb, h_t * 0.75);
        let icon_rgb = lerp_rgb(icon_idle, accent_rgb, active_t);
        let track_alpha = (if is_dark { 0.28 } else { 0.24 } + active_t * 0.10) * row_alpha;
        let _ = draw_power_gauge_d2d(
            d2d.factory(),
            d2d.target(),
            icon_cx,
            mid_y,
            icon_r,
            row.gauge_ratio,
            sf(1.55),
            d2d_rgba(
                lerp_rgb(secondary_rgb, accent_rgb, active_t * 0.5),
                track_alpha,
            ),
            d2d_rgba(icon_rgb, (0.78 + active_t * 0.22) * row_alpha),
            d2d_rgba(icon_rgb, row_alpha),
        );

        // Cross-fading `"In use"` tag pill on the right.
        let pin_space = if let Some(pinned) = row.pin {
            let visible = if pinned || focused_id == Some(row.id | POWER_PIN_BIT) {
                1.0
            } else {
                h_t
            };
            if visible > 0.01 {
                let ink = d2d_rgba(
                    if pinned || hovered_id == Some(row.id | POWER_PIN_BIT) {
                        accent_rgb
                    } else {
                        primary_rgb
                    },
                    visible * row_alpha,
                );
                let x = right_f - sf(17.0);
                let y = mid_y + sf(2.0) * (1.0 - visible);
                let line = |a: f32, b: f32, c: f32, d: f32| {
                    d2d.draw_line(x + sf(a), y + sf(b), x + sf(c), y + sf(d), ink, sf(1.45));
                };
                line(-1.0, -6.0, 6.0, 1.0);
                line(0.0, -5.0, -4.0, -1.0);
                line(5.0, 0.0, 1.0, 4.0);
                line(-6.0, -2.0, 2.0, 6.0);
                line(-2.0, 2.0, -6.0, 6.0);
                if pinned {
                    line(1.0, -3.0, -2.0, 0.0);
                    line(3.0, -1.0, 0.0, 2.0);
                }
            }
            sf(28.0)
        } else {
            0.0
        };
        let tag_right = right_f - sf(10.0) - press_shift - pin_space;
        let tag_left = tag_right - tag_pill_w;
        if active_t > 0.02 {
            let tag_h = sf(20.0);
            let tag_top = mid_y - tag_h * 0.5;
            let slide_x = (1.0 - active_t) * sf(4.0);
            let t_alpha = active_t * row_alpha;
            d2d.fill_rrect(
                tag_left + slide_x,
                tag_top,
                tag_right + slide_x,
                tag_top + tag_h,
                sf(6.0),
                d2d_rgba(accent_rgb, (if is_dark { 0.16 } else { 0.12 }) * t_alpha),
            );
            d2d.draw_text(
                in_use_label,
                d2d_rect(
                    tag_left + slide_x,
                    tag_top,
                    tag_right + slide_x,
                    tag_top + tag_h,
                ),
                sf(10.5),
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                TextAlign::Center,
                d2d_rgba(accent_rgb, t_alpha),
                false,
            );
        }

        // Row label: bold + accent-colored when active, smoothly blending during transitions.
        let label_left = icon_cx + icon_r + sf(11.0);
        let label_right = if active_t > 0.02 {
            (tag_left - sf(8.0)).max(label_left + sf(40.0))
        } else {
            right_f - sf(12.0) - pin_space
        };
        let text_rgb = lerp_rgb(primary_rgb, accent_rgb, active_t);
        let weight = if active_t >= 0.45 {
            DWRITE_FONT_WEIGHT_BOLD
        } else {
            DWRITE_FONT_WEIGHT_NORMAL
        };
        d2d.draw_text(
            &row.label,
            d2d_rect(label_left, ry, label_right, ry + row_h),
            sf(13.0),
            weight,
            TextAlign::Left,
            d2d_rgba(text_rgb, row_alpha),
            false,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_panel(has_battery: bool) -> PowerModePanelSpec {
        PowerModePanelSpec {
            title: "Power mode".into(),
            has_battery,
            viewing_battery: has_battery,
            live_on_battery: has_battery,
            battery_tab_id: 1,
            plugged_tab_id: 2,
            battery_tab_label: "On battery".into(),
            plugged_tab_label: "Plugged in".into(),
            mode_section_label: if has_battery {
                "On battery".into()
            } else {
                "Plugged in".into()
            },
            header_gauge_ratio: 0.50,
            modes: vec![
                PowerModeRow {
                    pin: None,
                    id: 10,
                    label: "Best power efficiency".into(),
                    gauge_ratio: 0.14,
                    active: false,
                    enabled: true,
                    a11y_name: "Best power efficiency".into(),
                },
                PowerModeRow {
                    pin: None,
                    id: 11,
                    label: "Balanced".into(),
                    gauge_ratio: 0.50,
                    active: true,
                    enabled: true,
                    a11y_name: "Balanced, in use".into(),
                },
                PowerModeRow {
                    pin: None,
                    id: 12,
                    label: "Best performance".into(),
                    gauge_ratio: 0.88,
                    active: false,
                    enabled: true,
                    a11y_name: "Best performance".into(),
                },
            ],
            status_note: None,
            pin_label: "Pin plan".into(),
            unpin_label: "Unpin plan".into(),
            plan_section_label: "Power plan".into(),
            plans: vec![
                PowerModeRow {
                    pin: None,
                    id: 100,
                    label: "Balanced".into(),
                    gauge_ratio: 0.50,
                    active: true,
                    enabled: true,
                    a11y_name: "Balanced, in use".into(),
                },
                PowerModeRow {
                    pin: None,
                    id: 101,
                    label: "High performance".into(),
                    gauge_ratio: 0.88,
                    active: false,
                    enabled: true,
                    a11y_name: "High performance".into(),
                },
            ],
            empty_plans_label: "No power plans available".into(),
            more_settings_id: 900,
            more_settings_label: "More power settings".into(),
            in_use_label: "In use".into(),
        }
    }

    #[test]
    fn desktop_panel_hides_battery_tabs_from_hit_targets_and_a11y() {
        let desktop = sample_panel(false);
        let mut targets = Vec::new();
        let h = layout_power_mode_panel(&desktop, 16, 284, 16, 1.0, &mut targets);
        assert!(h > 100);
        // 3 modes + 2 plans + 1 footer = 6 targets (no battery/plugged tabs).
        assert_eq!(targets.len(), 6);
        assert!(desktop.accessible_name_for(1).is_none());
        assert!(desktop.accessible_name_for(2).is_none());
        assert_eq!(desktop.accessible_name_for(11), Some("Balanced, in use"));

        let laptop = sample_panel(true);
        let mut laptop_targets = Vec::new();
        layout_power_mode_panel(&laptop, 16, 284, 16, 1.0, &mut laptop_targets);
        // 2 tabs + 3 modes + 2 plans + 1 footer = 8 targets.
        assert_eq!(laptop_targets.len(), 8);
        assert_eq!(laptop.accessible_name_for(1), Some("On battery"));
    }

    #[test]
    fn gauge_extremes_are_horizontal_and_balanced_is_vertical() {
        for (ratio, angle) in [(0.14, 180.0), (0.5, 270.0), (0.88, 360.0)] {
            assert!((needle_degrees(ratio) - angle).abs() < 0.001);
        }
    }

    #[test]
    fn row_reordering_preserves_position_and_velocity_even_when_reversed() {
        let mut panel = sample_panel(false);
        let mut anim = PowerModeAnimState::settled(&panel);
        panel.plans.swap(0, 1);
        anim.sync_spec(&panel, true, Instant::now());
        assert_eq!(anim.positions[&100].value, 0.0);
        anim.step_dt(&panel, 0.04);
        let before = anim.positions[&100];
        assert!(before.value > 0.0 && before.value < 1.0);
        panel.plans.swap(0, 1);
        anim.sync_spec(&panel, true, Instant::now());
        assert_eq!(anim.positions[&100].value, before.value);
        assert_eq!(anim.positions[&100].velocity, before.velocity);
        for _ in 0..480 {
            anim.step_dt(&panel, 1.0 / 240.0);
        }
        assert!(!anim.is_active(&panel));
        assert_eq!(anim.positions[&100].value, 0.0);
    }

    #[test]
    fn animations_settle_to_idle_with_zero_wakeups() {
        let mut panel = sample_panel(true);
        let now = Instant::now();
        let mut anim = PowerModeAnimState::new(&panel, true, now);
        assert!(anim.is_active(&panel));

        // Simulate 120 frames at 60 Hz (2 seconds max); should settle well before 1s.
        for _ in 0..120 {
            anim.step_dt(&panel, 1.0 / 60.0);
        }
        assert!(!anim.is_active(&panel));
        assert!((anim.header_needle.value - 0.50).abs() < 1e-4);

        // Switch selection to Best performance (index 2, ratio 0.88).
        panel.header_gauge_ratio = 0.88;
        panel.modes[1].active = false;
        panel.modes[2].active = true;
        anim.sync_spec(&panel, true, now);
        assert!(anim.is_active(&panel));

        // Mid-flight after ~60ms: highlight and needle are smoothly in motion, not jumped.
        for _ in 0..4 {
            anim.step_dt(&panel, 1.0 / 60.0);
        }
        assert!(anim.header_needle.value > 0.50 && anim.header_needle.value < 0.88);
        let hl = anim.mode_highlight.unwrap().value;
        assert!(hl > 1.0 && hl < 2.0);
        assert!(anim.mode_active_t[1] > 0.0 && anim.mode_active_t[1] < 1.0);
        assert!(anim.mode_active_t[2] > 0.0 && anim.mode_active_t[2] < 1.0);

        // Settle completely -> zero idle wakeups.
        for _ in 0..90 {
            anim.step_dt(&panel, 1.0 / 60.0);
        }
        assert!(!anim.is_active(&panel));
        assert!((anim.header_needle.value - 0.88).abs() < 1e-4);
        assert!((anim.mode_highlight.unwrap().value - 2.0).abs() < 1e-4);
    }

    #[test]
    fn reduced_motion_snaps_immediately_with_zero_active_frames() {
        let mut panel = sample_panel(false);
        let now = Instant::now();
        let mut anim = PowerModeAnimState::new(&panel, false, now);
        assert!(!anim.is_active(&panel));
        assert_eq!(anim.entrance_for(0), (1.0, 0.0));

        panel.header_gauge_ratio = 0.88;
        panel.modes[1].active = false;
        panel.modes[2].active = true;
        anim.sync_spec(&panel, false, now);
        assert!(!anim.is_active(&panel));
        assert_eq!(anim.header_needle.value, 0.88);
        assert_eq!(anim.mode_highlight.unwrap().value, 2.0);
        assert_eq!(anim.mode_active_t, vec![0.0, 0.0, 1.0]);
    }

    #[test]
    fn keyboard_navigation_wraps_and_switches_source_tabs() {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
            VK_DOWN, VK_END, VK_HOME, VK_LEFT, VK_RIGHT, VK_UP,
        };
        let panel = sample_panel(true);
        let ids = panel.interactive_ids();
        assert_eq!(power_mode_key_target(&panel, VK_DOWN, None, &ids), Some(0));
        assert_eq!(
            power_mode_key_target(&panel, VK_DOWN, Some(0), &ids),
            Some(1)
        );
        assert_eq!(
            power_mode_key_target(&panel, VK_UP, Some(0), &ids),
            Some(ids.len() - 1)
        );
        assert_eq!(
            power_mode_key_target(&panel, VK_HOME, Some(4), &ids),
            Some(0)
        );
        assert_eq!(
            power_mode_key_target(&panel, VK_END, Some(0), &ids),
            Some(ids.len() - 1)
        );
        assert_eq!(
            power_mode_key_target(&panel, VK_RIGHT, Some(0), &ids),
            Some(1)
        );
        assert_eq!(
            power_mode_key_target(&panel, VK_LEFT, Some(1), &ids),
            Some(0)
        );
    }
}
