//! Spring-driven motion state for the Screen Time flyout panel.
//!
//! All channels use fixed-size arrays backed by [`crate::motion::MotionChannel`]
//! so stepping and painting perform zero heap allocations in steady state.
//! When every channel settles, [`ScreenTimeMotion::is_active`] returns `false`
//! and the flyout stops `TIMER_ANIM` completely (zero idle wakeups).

use std::fmt::Write as _;

use opentaskbar_core::i18n as loc;

use super::model::{
    SCREEN_TIME_DAY_BASE, SCREEN_TIME_ROW_BASE, ScreenTimeAppRow, ScreenTimePanelSpec,
};
use crate::motion::{MotionChannel, MotionPreset, ScalarSpringParams};

const DAY_COUNT: usize = 7;
const ROW_COUNT: usize = 5;

/// Stagger between adjacent 7-day bars on flyout open (milliseconds).
const DAY_OPEN_STAGGER_MS: f32 = 22.0;
/// Base delay before the first top-app row blooms on open (milliseconds).
const ROW_OPEN_BASE_DELAY_MS: f32 = 30.0;
/// Stagger between adjacent top-app rows on flyout open (milliseconds).
const ROW_OPEN_STAGGER_MS: f32 = 40.0;

#[inline]
const fn bar_spring() -> ScalarSpringParams {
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
const fn selector_spring() -> ScalarSpringParams {
    MotionPreset::Snappy.spring(0.0, (DAY_COUNT - 1) as f32, 0.002, 0.01)
}

#[inline]
const fn total_spring() -> ScalarSpringParams {
    // Critically damped so animated totals climb smoothly without overshooting
    // past the real duration.
    MotionPreset::Gentle.spring(0.0, 86_400.0 * 7.0, 15.0, 30.0)
}

#[derive(Debug)]
struct DurationFormats {
    minutes: String,
    hours: String,
    both: String,
}
impl DurationFormats {
    fn load() -> Self {
        Self {
            minutes: loc::t(loc::Key::AwakeMinutesShort).to_owned(),
            hours: loc::t(loc::Key::AwakeHoursShort).to_owned(),
            both: loc::t(loc::Key::AwakeHoursMinutesShort).to_owned(),
        }
    }

    fn write(&self, minutes: u64, out: &mut String) {
        out.clear();
        match (minutes / 60, minutes % 60) {
            (0, m) => write_template_one(&self.minutes, m, out),
            (h, 0) => write_template_one(&self.hours, h, out),
            (h, m) => write_template_two(&self.both, h, m, out),
        }
    }
}

#[must_use]
pub fn format_screen_time_duration(secs: u64) -> String {
    if (1..60).contains(&secs) {
        return loc::t(loc::Key::ScreenTimeLessThanMinute).to_owned();
    }
    let minutes = secs / 60;
    match (minutes / 60, minutes % 60) {
        (0, m) => loc::t(loc::Key::AwakeMinutesShort.arg(&m.to_string())),
        (h, 0) => loc::t(loc::Key::AwakeHoursShort.arg(&h.to_string())),
        (h, m) => loc::t(loc::Key::AwakeHoursMinutesShort.args(&[&h.to_string(), &m.to_string()])),
    }
}

fn locale_uses_decimal_comma(lang: &str) -> bool {
    matches!(
        lang,
        "de-DE"
            | "es-ES"
            | "fr-FR"
            | "it-IT"
            | "nl-NL"
            | "pl-PL"
            | "pt-BR"
            | "ru-RU"
            | "tr-TR"
            | "uk-UA"
    )
}

#[must_use]
pub fn format_screen_time_duration_with(
    secs: u64,
    format: opentaskbar_core::settings::ScreenTimeDurationFormat,
) -> String {
    use opentaskbar_core::settings::ScreenTimeDurationFormat;

    match format {
        ScreenTimeDurationFormat::Short => format_screen_time_duration(secs),
        ScreenTimeDurationFormat::Colon => {
            let hours = secs / 3600;
            let minutes = (secs % 3600) / 60;
            format!("{hours:02}:{minutes:02}")
        }
        ScreenTimeDurationFormat::Decimal => {
            let mut value = format!("{:.1}", secs as f64 / 3600.0);
            if locale_uses_decimal_comma(loc::language()) {
                value = value.replace('.', ",");
            }
            loc::t_fmt("AwakeHoursShort", &[&value])
        }
    }
}

fn write_template_one(template: &str, v0: u64, out: &mut String) {
    if let Some((before, after)) = template.split_once("{0}") {
        out.push_str(before);
        let _ = write!(out, "{v0}");
        out.push_str(after);
    } else {
        let _ = write!(out, "{v0}");
    }
}

fn write_template_two(template: &str, v0: u64, v1: u64, out: &mut String) {
    let mut rest = template;
    while !rest.is_empty() {
        let idx0 = rest.find("{0}");
        let idx1 = rest.find("{1}");
        match (idx0, idx1) {
            (Some(a), Some(b)) if a <= b => {
                out.push_str(&rest[..a]);
                let _ = write!(out, "{v0}");
                rest = &rest[a + 3..];
            }
            (Some(_), Some(b)) => {
                out.push_str(&rest[..b]);
                let _ = write!(out, "{v1}");
                rest = &rest[b + 3..];
            }
            (Some(a), None) => {
                out.push_str(&rest[..a]);
                let _ = write!(out, "{v0}");
                rest = &rest[a + 3..];
            }
            (None, Some(b)) => {
                out.push_str(&rest[..b]);
                let _ = write!(out, "{v1}");
                rest = &rest[b + 3..];
            }
            (None, None) => {
                out.push_str(rest);
                break;
            }
        }
    }
}

/// Animated state for an open [`ScreenTimePanelSpec`].
#[derive(Debug)]
pub struct ScreenTimeMotion {
    pub day_bar_ratios: [MotionChannel; DAY_COUNT],
    day_targets: [f32; DAY_COUNT],
    day_stagger_ms: [f32; DAY_COUNT],

    pub row_bar_ratios: [MotionChannel; ROW_COUNT],
    row_bar_targets: [f32; ROW_COUNT],
    pub row_reveal: [MotionChannel; ROW_COUNT],
    row_stagger_ms: [f32; ROW_COUNT],

    pub day_hover: [MotionChannel; DAY_COUNT],
    pub day_press: [MotionChannel; DAY_COUNT],
    pub row_hover: [MotionChannel; ROW_COUNT],
    pub row_press: [MotionChannel; ROW_COUNT],

    pub selected_day_pos: MotionChannel,
    pub hero_total_secs: MotionChannel,
    pub day_total_secs: MotionChannel,

    /// Cross-fade / slide progress (`0.0 -> 1.0`) when switching between days.
    pub day_switch: MotionChannel,
    /// `+1.0` when switching to a later day, `-1.0` when switching to an earlier day.
    pub switch_dir: f32,
    pub prev_rows: Vec<ScreenTimeAppRow>,

    selected_day: usize,
    formats: DurationFormats,
    cached_hero_mins: u64,
    cached_hero_text: String,
    cached_day_mins: u64,
    cached_day_text: String,
}

impl ScreenTimeMotion {
    /// Creates a newly opened animation state. When `animate` is `false`
    /// (reduced motion or animations disabled), every channel snaps immediately
    /// to its settled state so zero animation frames are scheduled.
    #[must_use]
    pub fn open(spec: &ScreenTimePanelSpec, animate: bool) -> Self {
        if !animate {
            return Self::settled(spec);
        }
        let mut day_bar_ratios = [MotionChannel::new(0.0, bar_spring()); DAY_COUNT];
        let mut day_targets = [0.0_f32; DAY_COUNT];
        let mut day_stagger_ms = [0.0_f32; DAY_COUNT];
        for i in 0..DAY_COUNT {
            let target = sanitize_ratio(spec.days[i].ratio);
            day_targets[i] = target;
            if i == 0 {
                day_bar_ratios[i].aim(target, true);
            } else {
                day_stagger_ms[i] = i as f32 * DAY_OPEN_STAGGER_MS;
            }
        }

        let mut row_bar_ratios = [MotionChannel::new(0.0, bar_spring()); ROW_COUNT];
        let mut row_bar_targets = [0.0_f32; ROW_COUNT];
        let mut row_reveal = [MotionChannel::new(0.0, reveal_spring()); ROW_COUNT];
        let mut row_stagger_ms = [0.0_f32; ROW_COUNT];
        for i in 0..ROW_COUNT {
            if let Some(row) = spec.apps.get(i) {
                row_bar_targets[i] = sanitize_ratio(row.ratio);
                row_stagger_ms[i] = ROW_OPEN_BASE_DELAY_MS + i as f32 * ROW_OPEN_STAGGER_MS;
            } else {
                row_bar_ratios[i].jump(0.0);
                row_reveal[i].jump(1.0);
            }
        }

        let selected_day = spec.selected_day.min(DAY_COUNT - 1);
        let selected_day_pos = MotionChannel::new(selected_day as f32, selector_spring());

        let mut hero_total_secs = MotionChannel::new(0.0, total_spring());
        hero_total_secs.aim(spec.today_total_secs as f32, true);

        let mut day_total_secs = MotionChannel::new(0.0, total_spring());
        day_total_secs.aim(spec.selected_day_total_secs as f32, true);

        let formats = DurationFormats::load();
        let mut cached_hero_text = String::with_capacity(16);
        formats.write(0, &mut cached_hero_text);
        let mut cached_day_text = String::with_capacity(16);
        formats.write(0, &mut cached_day_text);

        Self {
            day_bar_ratios,
            day_targets,
            day_stagger_ms,
            row_bar_ratios,
            row_bar_targets,
            row_reveal,
            row_stagger_ms,
            day_hover: [MotionChannel::new(0.0, hover_spring()); DAY_COUNT],
            day_press: [MotionChannel::new(0.0, press_spring()); DAY_COUNT],
            row_hover: [MotionChannel::new(0.0, hover_spring()); ROW_COUNT],
            row_press: [MotionChannel::new(0.0, press_spring()); ROW_COUNT],
            selected_day_pos,
            hero_total_secs,
            day_total_secs,
            day_switch: MotionChannel::new(1.0, reveal_spring()),
            switch_dir: 1.0,
            prev_rows: Vec::new(),
            selected_day,
            formats,
            cached_hero_mins: 0,
            cached_hero_text,
            cached_day_mins: 0,
            cached_day_text,
        }
    }

    /// Creates an immediately settled state (used for reduced motion and
    /// deterministic offscreen screenshots).
    #[must_use]
    pub fn settled(spec: &ScreenTimePanelSpec) -> Self {
        let mut day_bar_ratios = [MotionChannel::new(0.0, bar_spring()); DAY_COUNT];
        let mut day_targets = [0.0_f32; DAY_COUNT];
        for i in 0..DAY_COUNT {
            let ratio = sanitize_ratio(spec.days[i].ratio);
            day_targets[i] = ratio;
            day_bar_ratios[i].jump(ratio);
        }

        let mut row_bar_ratios = [MotionChannel::new(0.0, bar_spring()); ROW_COUNT];
        let mut row_bar_targets = [0.0_f32; ROW_COUNT];
        let mut row_reveal = [MotionChannel::new(1.0, reveal_spring()); ROW_COUNT];
        for i in 0..ROW_COUNT {
            let ratio = spec.apps.get(i).map_or(0.0, |r| sanitize_ratio(r.ratio));
            row_bar_targets[i] = ratio;
            row_bar_ratios[i].jump(ratio);
            row_reveal[i].jump(1.0);
        }

        let selected_day = spec.selected_day.min(DAY_COUNT - 1);
        Self {
            day_bar_ratios,
            day_targets,
            day_stagger_ms: [0.0; DAY_COUNT],
            row_bar_ratios,
            row_bar_targets,
            row_reveal,
            row_stagger_ms: [0.0; ROW_COUNT],
            day_hover: [MotionChannel::new(0.0, hover_spring()); DAY_COUNT],
            day_press: [MotionChannel::new(0.0, press_spring()); DAY_COUNT],
            row_hover: [MotionChannel::new(0.0, hover_spring()); ROW_COUNT],
            row_press: [MotionChannel::new(0.0, press_spring()); ROW_COUNT],
            selected_day_pos: MotionChannel::new(selected_day as f32, selector_spring()),
            hero_total_secs: MotionChannel::new(spec.today_total_secs as f32, total_spring()),
            day_total_secs: MotionChannel::new(spec.selected_day_total_secs as f32, total_spring()),
            day_switch: MotionChannel::new(1.0, reveal_spring()),
            switch_dir: 1.0,
            prev_rows: Vec::new(),
            selected_day,
            formats: DurationFormats::load(),
            cached_hero_mins: spec.today_total_secs / 60,
            cached_hero_text: spec.today_total_text.clone(),
            cached_day_mins: spec.selected_day_total_secs / 60,
            cached_day_text: spec.selected_day_total_text.clone(),
        }
    }

    /// Updates spring targets when the live [`ScreenTimePanelSpec`] changes
    /// (day selection or minute refresh). Preserves in-flight bar velocity so
    /// bars morph cleanly instead of popping.
    pub fn sync_spec(
        &mut self,
        prev_spec: Option<&ScreenTimePanelSpec>,
        next: &ScreenTimePanelSpec,
        animate: bool,
    ) {
        let next_day = next.selected_day.min(DAY_COUNT - 1);
        let day_changed = next_day != self.selected_day;

        if !animate {
            let hovered_day = self.day_hover;
            let pressed_day = self.day_press;
            let hovered_row = self.row_hover;
            let pressed_row = self.row_press;
            *self = Self::settled(next);
            self.day_hover = hovered_day;
            self.day_press = pressed_day;
            self.row_hover = hovered_row;
            self.row_press = pressed_row;
            self.snap_all();
            return;
        }

        for i in 0..DAY_COUNT {
            let target = sanitize_ratio(next.days[i].ratio);
            self.day_targets[i] = target;
            if self.day_stagger_ms[i] <= 0.0 {
                self.day_bar_ratios[i].aim(target, true);
            }
        }

        self.hero_total_secs.aim(next.today_total_secs as f32, true);
        self.day_total_secs
            .aim(next.selected_day_total_secs as f32, true);

        if day_changed {
            self.switch_dir = if next_day > self.selected_day {
                1.0
            } else {
                -1.0
            };
            self.selected_day = next_day;
            self.selected_day_pos.aim(next_day as f32, true);

            if let Some(prev) = prev_spec {
                self.prev_rows.clone_from(&prev.apps);
            } else {
                self.prev_rows.clear();
            }
            self.day_switch.jump(0.0);
            self.day_switch.aim(1.0, true);

            // Immediately cancel any remaining open stagger and morph bars in-flight.
            for i in 0..ROW_COUNT {
                self.row_stagger_ms[i] = 0.0;
                self.row_reveal[i].jump(1.0);
                let target = next.apps.get(i).map_or(0.0, |r| sanitize_ratio(r.ratio));
                self.row_bar_targets[i] = target;
                self.row_bar_ratios[i].aim(target, true);
            }
        } else {
            for i in 0..ROW_COUNT {
                let target = next.apps.get(i).map_or(0.0, |r| sanitize_ratio(r.ratio));
                self.row_bar_targets[i] = target;
                if self.row_stagger_ms[i] <= 0.0 {
                    self.row_bar_ratios[i].aim(target, true);
                    self.row_reveal[i].aim(1.0, true);
                }
            }
        }
    }

    /// Updates hover and press spring targets from the flyout's pointer state.
    /// Returns `true` if any target changed so the caller can arm `TIMER_ANIM`
    /// or trigger a repaint.
    pub fn set_interaction(
        &mut self,
        hovered_id: Option<u32>,
        pressed_id: Option<u32>,
        animate: bool,
    ) -> bool {
        let mut changed = false;
        for i in 0..DAY_COUNT {
            let id = SCREEN_TIME_DAY_BASE + i as u32;
            let h = if hovered_id == Some(id) { 1.0 } else { 0.0 };
            let p = if pressed_id == Some(id) { 1.0 } else { 0.0 };
            changed |= aim_if_changed(&mut self.day_hover[i], h, animate);
            changed |= aim_if_changed(&mut self.day_press[i], p, animate);
        }
        for i in 0..ROW_COUNT {
            let id = SCREEN_TIME_ROW_BASE + i as u32;
            let h = if hovered_id == Some(id) { 1.0 } else { 0.0 };
            let p = if pressed_id == Some(id) { 1.0 } else { 0.0 };
            changed |= aim_if_changed(&mut self.row_hover[i], h, animate);
            changed |= aim_if_changed(&mut self.row_press[i], p, animate);
        }
        changed
    }

    /// Returns `true` while any spring channel or open stagger is still active.
    #[must_use]
    pub fn is_active(&self) -> bool {
        self.day_stagger_ms.iter().any(|&ms| ms > 0.0)
            || self.row_stagger_ms.iter().any(|&ms| ms > 0.0)
            || self.day_bar_ratios.iter().any(|c| c.active)
            || self.row_bar_ratios.iter().any(|c| c.active)
            || self.row_reveal.iter().any(|c| c.active)
            || self.day_hover.iter().any(|c| c.active)
            || self.day_press.iter().any(|c| c.active)
            || self.row_hover.iter().any(|c| c.active)
            || self.row_press.iter().any(|c| c.active)
            || self.selected_day_pos.active
            || self.hero_total_secs.active
            || self.day_total_secs.active
            || self.day_switch.active
    }

    /// Advances every spring channel by `dt_secs` and updates cached formatted
    /// strings only when a displayed minute boundary changes. Returns `true`
    /// while motion remains active.
    pub fn step(&mut self, dt_secs: f32) -> bool {
        let dt = if dt_secs.is_finite() {
            dt_secs.clamp(0.001, 0.05)
        } else {
            0.016
        };
        let dt_ms = dt * 1000.0;

        for i in 0..DAY_COUNT {
            if self.day_stagger_ms[i] > 0.0 {
                self.day_stagger_ms[i] = (self.day_stagger_ms[i] - dt_ms).max(0.0);
                if self.day_stagger_ms[i] == 0.0 {
                    self.day_bar_ratios[i].aim(self.day_targets[i], true);
                }
            }
            self.day_bar_ratios[i].step(dt);
            self.day_hover[i].step(dt);
            self.day_press[i].step(dt);
        }

        for i in 0..ROW_COUNT {
            if self.row_stagger_ms[i] > 0.0 {
                self.row_stagger_ms[i] = (self.row_stagger_ms[i] - dt_ms).max(0.0);
                if self.row_stagger_ms[i] == 0.0 {
                    self.row_bar_ratios[i].aim(self.row_bar_targets[i], true);
                    self.row_reveal[i].aim(1.0, true);
                }
            }
            self.row_bar_ratios[i].step(dt);
            self.row_reveal[i].step(dt);
            self.row_hover[i].step(dt);
            self.row_press[i].step(dt);
        }

        self.selected_day_pos.step(dt);
        self.hero_total_secs.step(dt);
        self.day_total_secs.step(dt);
        self.day_switch.step(dt);

        if !self.day_switch.active && !self.prev_rows.is_empty() {
            self.prev_rows.clear();
        }

        if self.hero_total_secs.active {
            let mins = (self.hero_total_secs.value.max(0.0).round() as u64) / 60;
            if mins != self.cached_hero_mins {
                self.cached_hero_mins = mins;
                self.formats.write(mins, &mut self.cached_hero_text);
            }
        }
        if self.day_total_secs.active {
            let mins = (self.day_total_secs.value.max(0.0).round() as u64) / 60;
            if mins != self.cached_day_mins {
                self.cached_day_mins = mins;
                self.formats.write(mins, &mut self.cached_day_text);
            }
        }

        self.is_active()
    }

    /// Snaps all channels immediately (used on close or reduced-motion toggle).
    pub fn snap_all(&mut self) {
        for i in 0..DAY_COUNT {
            self.day_stagger_ms[i] = 0.0;
            self.day_bar_ratios[i].jump(self.day_targets[i]);
            self.day_hover[i].snap();
            self.day_press[i].snap();
        }
        for i in 0..ROW_COUNT {
            self.row_stagger_ms[i] = 0.0;
            self.row_bar_ratios[i].jump(self.row_bar_targets[i]);
            self.row_reveal[i].jump(1.0);
            self.row_hover[i].snap();
            self.row_press[i].snap();
        }
        self.selected_day_pos.snap();
        self.hero_total_secs.snap();
        self.day_total_secs.snap();
        self.day_switch.jump(1.0);
        self.prev_rows.clear();
    }

    /// Display text for the big hero total: returns the cached animated readout
    /// while ticking up, or `spec.today_total_text` verbatim once settled.
    #[must_use]
    pub fn hero_total_text<'a>(&'a self, spec: &'a ScreenTimePanelSpec) -> &'a str {
        if self.hero_total_secs.active {
            &self.cached_hero_text
        } else {
            &spec.today_total_text
        }
    }

    /// Display text for the selected day total: returns the cached animated
    /// readout while transitioning, or `spec.selected_day_total_text` verbatim
    /// once settled.
    #[must_use]
    pub fn day_total_text<'a>(&'a self, spec: &'a ScreenTimePanelSpec) -> &'a str {
        if self.day_total_secs.active {
            &self.cached_day_text
        } else {
            &spec.selected_day_total_text
        }
    }
}

#[inline]
fn sanitize_ratio(ratio: f32) -> f32 {
    if ratio.is_finite() {
        ratio.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn aim_if_changed(channel: &mut MotionChannel, target: f32, animate: bool) -> bool {
    if (channel.target - target).abs() <= f32::EPSILON && (animate || !channel.active) {
        return false;
    }
    let prev = channel.value;
    channel.aim(target, animate);
    channel.active || (channel.value - prev).abs() > f32::EPSILON
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flyout::model::ScreenTimeDayBar;

    fn sample_panel(selected_day: usize, top_ratio: f32, total_secs: u64) -> ScreenTimePanelSpec {
        let days = std::array::from_fn(|i| ScreenTimeDayBar {
            accessible_name: String::new(),
            weekday_short: format!("D{i}"),
            full_date: format!("Day {i}"),
            total_secs: 3600 * (i as u64 + 1),
            duration_text: format!("{}h", i + 1),
            ratio: (i as f32 + 1.0) / 7.0,
            is_today: i == 6,
        });
        ScreenTimePanelSpec {
            header_title: "Screen time".to_owned(),
            header_badge: String::new(),
            today_total_secs: total_secs,
            today_total_text: format_screen_time_duration(total_secs),
            today_subtitle: "at the PC today".to_owned(),
            selected_day,
            selected_day_date: days[selected_day].full_date.clone(),
            selected_day_total_secs: days[selected_day].total_secs,
            selected_day_total_text: days[selected_day].duration_text.clone(),
            today_tag: "Today".to_owned(),
            apps: vec![
                ScreenTimeAppRow {
                    accessible_name: String::new(),
                    exe_key: "editor.exe".to_owned(),
                    name: "Code Editor".to_owned(),
                    duration_text: "2h 10m".to_owned(),
                    seconds: 7800,
                    ratio: top_ratio,
                    icon: None,
                },
                ScreenTimeAppRow {
                    accessible_name: String::new(),
                    exe_key: "browser.exe".to_owned(),
                    name: "Web Browser".to_owned(),
                    duration_text: "1h 05m".to_owned(),
                    seconds: 3900,
                    ratio: top_ratio * 0.5,
                    icon: None,
                },
            ],
            days,
            average_ratio: 0.57,
            footer: "The last seven days".to_owned(),
            empty_message: "Empty".to_owned(),
            tracking_paused: false,
        }
    }

    #[test]
    fn screen_time_day_targets_have_accessible_names_and_only_today_ticks() {
        use crate::flyout::{
            FlyoutBlock, FlyoutSpec, accessible::accessible_name, layout_flyout,
            live_tick_ms_for_spec,
        };
        let mut panel = sample_panel(6, 1.0, 3600);
        panel.days[4].accessible_name = "Thursday · 5h".into();
        panel.apps[0].accessible_name = "Editor · 2h 10m".into();
        let mut spec = FlyoutSpec {
            width_dips: 356.0,
            title: std::borrow::Cow::Borrowed(""),
            subtitle: None,
            atmosphere: None,
            blocks: vec![FlyoutBlock::ScreenTimePanel(Box::new(panel))],
        };
        assert_eq!(
            accessible_name(&spec, SCREEN_TIME_DAY_BASE + 4),
            Some("Thursday · 5h")
        );
        assert_eq!(
            accessible_name(&spec, SCREEN_TIME_ROW_BASE),
            Some("Editor · 2h 10m")
        );
        for dpi in [1.0, 1.25, 1.5, 2.0] {
            let (_, _, targets) = layout_flyout(&spec, (356.0 * dpi) as i32, dpi);
            assert_eq!(targets.len(), 9);
            for pair in targets[..7].windows(2) {
                assert_eq!(pair[0].rect.right, pair[1].rect.left);
            }
        }
        assert_eq!(live_tick_ms_for_spec(&spec), Some(60_000));
        if let FlyoutBlock::ScreenTimePanel(panel) = &mut spec.blocks[0] {
            panel.selected_day = 4;
        }
        assert_eq!(live_tick_ms_for_spec(&spec), None);
    }

    #[test]
    fn open_staggers_rows_and_settles_to_idle() {
        let spec = sample_panel(6, 1.0, 15_180);
        let mut motion = ScreenTimeMotion::open(&spec, true);
        assert!(motion.is_active());
        assert_eq!(motion.row_bar_ratios[0].value, 0.0);
        assert_eq!(motion.row_bar_ratios[1].value, 0.0);

        // After 50 ms, row 0 has begun growing while row 1 is still staggered.
        motion.step(0.025);
        motion.step(0.025);
        assert!(motion.row_bar_ratios[0].value > 0.0);
        assert_eq!(motion.row_bar_ratios[1].value, 0.0);

        // Stepping to completion settles every channel cleanly.
        let mut frames = 0;
        while motion.step(1.0 / 60.0) {
            frames += 1;
            assert!(frames < 300, "screen time motion never settled");
        }
        assert!(!motion.is_active());
        assert_eq!(motion.row_bar_ratios[0].value, 1.0);
        assert_eq!(motion.row_bar_ratios[1].value, 0.5);
        assert_eq!(motion.hero_total_text(&spec), spec.today_total_text);
    }

    #[test]
    fn day_switch_morphs_bars_and_clears_previous_rows_on_settle() {
        let day6 = sample_panel(6, 1.0, 15_180);
        let day3 = sample_panel(3, 0.6, 15_180);
        let mut motion = ScreenTimeMotion::settled(&day6);
        assert!(!motion.is_active());

        motion.sync_spec(Some(&day6), &day3, true);
        assert!(motion.is_active());
        assert_eq!(motion.switch_dir, -1.0);
        assert_eq!(motion.prev_rows.len(), 2);
        // Bar starts morphing smoothly from old ratio 1.0 toward new ratio 0.6.
        assert_eq!(motion.row_bar_ratios[0].value, 1.0);
        motion.step(1.0 / 60.0);
        assert!(motion.row_bar_ratios[0].value < 1.0);
        assert!(motion.row_bar_ratios[0].value > 0.6);

        let mut frames = 0;
        while motion.step(1.0 / 60.0) {
            frames += 1;
            assert!(frames < 300, "day switch never settled");
        }
        assert!(!motion.is_active());
        assert_eq!(motion.prev_rows.len(), 0);
        assert!((motion.row_bar_ratios[0].value - 0.6).abs() < 1e-4);
        assert_eq!(motion.selected_day_pos.value, 3.0);
    }

    #[test]
    fn reduced_motion_snaps_immediately_with_zero_active_channels() {
        let day6 = sample_panel(6, 1.0, 15_180);
        let day2 = sample_panel(2, 0.8, 15_180);
        let mut motion = ScreenTimeMotion::open(&day6, false);
        assert!(!motion.is_active());
        assert_eq!(motion.row_bar_ratios[0].value, 1.0);
        assert_eq!(motion.hero_total_text(&day6), day6.today_total_text);

        motion.sync_spec(Some(&day6), &day2, false);
        assert!(!motion.is_active());
        assert_eq!(motion.prev_rows.len(), 0);
        assert_eq!(motion.selected_day_pos.value, 2.0);
        assert!((motion.row_bar_ratios[0].value - 0.8).abs() < 1e-4);

        let changed = motion.set_interaction(Some(SCREEN_TIME_DAY_BASE + 2), None, false);
        assert!(changed);
        assert!(!motion.is_active());
        assert_eq!(motion.day_hover[2].value, 1.0);
    }

    #[test]
    fn hover_and_press_animate_and_settle_to_zero_idle_frames() {
        let spec = sample_panel(6, 1.0, 15_180);
        let mut motion = ScreenTimeMotion::settled(&spec);
        assert!(motion.set_interaction(
            Some(SCREEN_TIME_DAY_BASE + 4),
            Some(SCREEN_TIME_DAY_BASE + 4),
            true,
        ));
        assert!(motion.is_active());
        let mut frames = 0;
        while motion.step(1.0 / 60.0) {
            frames += 1;
            assert!(frames < 200);
        }
        assert_eq!(motion.day_hover[4].value, 1.0);
        assert_eq!(motion.day_press[4].value, 1.0);
        assert!(!motion.is_active());
    }
}
