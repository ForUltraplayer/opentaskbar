//! Reflow and tactile motion of the dock strip on the shared spring engine.
//!
//! A layout change (an app opening or closing, a pin or unpin, a widget
//! resizing) is computed once; the displayed geometry then follows it on
//! springs. Each cell keeps its displayed place through its slide spring
//! (FLIP), and a shrinking pill keeps its displayed extent through
//! [`PillReflow`]. Both use the shared `Fluid` tuning with the same epsilons, so
//! the pill edges and the outer cells move in lock-step. Only scalars change
//! per frame: no glass surface is re-rasterized and the tick allocates
//! nothing. A settled channel reports inactive, which lets the frame producer
//! park (zero idle frames); with motion off every channel jumps to its target
//! and no spring runs.

use crate::dock::*;
use opentaskbar_ui::motion::{MotionChannel, MotionPreset, ScalarSpringParams, spring_offset_at};

/// Main-axis travel bound of the reflow springs (DIPs).
const REFLOW_BOUND: f32 = 100_000.0;
/// Largest FLIP offset a reflow hands to a slide spring (DIPs).
const REFLOW_MAX_SLIDE: f32 = 600.0;
/// Pill extent while it reflows: the `Fluid` tuning and the epsilons of
/// [`SPRING_SLIDE`], so the pill edges track the sliding outer cells.
pub(crate) const SPRING_REFLOW: ScalarSpringParams = MotionPreset::Fluid.spring(
    0.0,
    REFLOW_BOUND,
    SPRING_SLIDE.pos_eps,
    SPRING_SLIDE.vel_eps,
);
/// Main-axis offset of the active indicator handed to a sibling slot.
pub(crate) const SPRING_INDICATOR_SLIDE: ScalarSpringParams =
    MotionPreset::Snappy.spring(-REFLOW_BOUND, REFLOW_BOUND, 0.04, 0.2);
/// Smallest displacement worth a spring (DIPs); smaller ones snap.
pub(crate) const REFLOW_MIN_DIPS: f32 = 0.5;
/// Spring time one configured close duration plays: the `Gentle` settle. The
/// close keeps the user's duration and takes the spring's shape.
pub(crate) const CLOSE_SPRING_SECS: f32 = 0.30;
/// Scale of a held icon along the press axis (toward the screen edge).
pub(crate) const PRESS_SQUISH_AXIS: f32 = 0.94;
/// Scale of a held icon across the press axis (along the dock).
pub(crate) const PRESS_SQUISH_CROSS: f32 = 1.02;

/// Progress `0..=1` of a spring from rest at 1 to 0, played over the
/// normalized time `u` and rescaled to end exactly at `u = 1`. An under-damped
/// overshoot holds at 1, so the result never leaves `0..=1`.
fn spring_progress(preset: MotionPreset, u: f32) -> f32 {
    if u.is_nan() || u <= 0.0 {
        return 0.0;
    }
    if u >= 1.0 {
        return 1.0;
    }
    let params = preset.spring(0.0, 1.0, 0.0, 0.0);
    let (rest, _) = spring_offset_at(1.0, 0.0, u * CLOSE_SPRING_SECS, params);
    let (end, _) = spring_offset_at(1.0, 0.0, CLOSE_SPRING_SECS, params);
    ((1.0 - rest) / (1.0 - end).max(f32::EPSILON)).clamp(0.0, 1.0)
}

/// Shrink and fade of a closing icon at normalized time `u` (`Gentle`).
pub(crate) fn close_shrink_progress(u: f32) -> f32 {
    spring_progress(MotionPreset::Gentle, u)
}

/// Collapse of a closing icon's cell at normalized time `u` (`Fluid`). It
/// starts on the same frame as the shrink and leads it, so the neighbours
/// flow into the gap while the icon still fades.
pub(crate) fn close_reflow_progress(u: f32) -> f32 {
    spring_progress(MotionPreset::Fluid, u)
}

/// `(main, cross)` scale of an icon whose press spring shows `press` while a
/// held press aims at `pressed` (`press_scale_for(depth)`): `PRESS_SQUISH_CROSS`
/// along the dock and `PRESS_SQUISH_AXIS` along the press axis at full depth.
/// The release bounce above 1 briefly inverts the squish, then it ends exactly
/// at `(1, 1)` with the spring. No squish with motion off or a zero depth.
pub(crate) fn press_squish(press: f32, pressed: f32, enabled: bool) -> (f32, f32) {
    let depth = 1.0 - pressed;
    if !enabled || !press.is_finite() || !depth.is_finite() || depth <= 1.0e-4 {
        return (1.0, 1.0);
    }
    let amount = ((1.0 - press) / depth).clamp(-1.0, 1.0);
    (
        1.0 + (PRESS_SQUISH_CROSS - 1.0) * amount,
        1.0 + (PRESS_SQUISH_AXIS - 1.0) * amount,
    )
}

/// `(x, y)` scale for `(main, cross)` factors: a side dock runs along Y.
pub(crate) fn axis_scale((main, cross): (f32, f32), vertical: bool) -> (f32, f32) {
    if vertical {
        (cross, main)
    } else {
        (main, cross)
    }
}

/// The natural live pill `(left, top, width, height)` widened about its
/// center to the displayed main-axis `extent`. Never narrower than natural.
pub(crate) fn reflowed_pill(
    natural: (f32, f32, f32, f32),
    extent: f32,
    vertical: bool,
) -> (f32, f32, f32, f32) {
    let (left, top, width, height) = natural;
    if !extent.is_finite() {
        return natural;
    }
    if vertical {
        let extent = extent.max(height);
        (left, top + (height - extent) * 0.5, width, extent)
    } else {
        let extent = extent.max(width);
        (left + (width - extent) * 0.5, top, extent, height)
    }
}

/// FLIP offset that keeps a cell displayed at `shown` in a window whose main
/// axis started at `shown_origin` where it was, now that it lays out at
/// `center` in a window starting at `origin` (all DIPs).
pub(crate) fn flip_offset(shown: f32, shown_origin: f32, center: f32, origin: f32) -> f32 {
    let offset = (shown + shown_origin) - (center + origin);
    if offset.is_finite() {
        offset.clamp(-REFLOW_MAX_SLIDE, REFLOW_MAX_SLIDE)
    } else {
        0.0
    }
}

/// Whether the active indicator may travel between two slots: windows of one
/// app group, or of one executable shown as separate slots.
pub(crate) fn indicator_siblings(
    (from_group, from_path): (&str, &str),
    (to_group, to_path): (&str, &str),
) -> bool {
    (!from_group.is_empty() && from_group == to_group)
        || (!from_path.trim().is_empty() && from_path.eq_ignore_ascii_case(to_path))
}

/// Displayed main-axis extent of the pill while a shrink reflows.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PillReflow {
    channel: MotionChannel,
}

impl PillReflow {
    /// A pill showing its natural extent.
    pub(crate) fn resting() -> Self {
        Self {
            channel: MotionChannel::new(0.0, SPRING_REFLOW),
        }
    }

    pub(crate) fn active(&self) -> bool {
        self.channel.active
    }

    /// Displayed extent for the `natural` one. Never below the content, so a
    /// reflow can never fake an overflow or scroll chevrons.
    pub(crate) fn extent(&self, natural: f32) -> f32 {
        if self.channel.active && natural.is_finite() {
            self.channel.value.max(natural)
        } else {
            natural
        }
    }

    /// Starts or retargets a reflow from the displayed `shown` extent to
    /// `natural`. Only a shrink animates: a growing pill takes its extent at
    /// once so the content always fits. Motion off snaps.
    pub(crate) fn begin(&mut self, shown: f32, natural: f32, enabled: bool) {
        if !enabled || !shown.is_finite() || !natural.is_finite() {
            self.snap();
            return;
        }
        if self.channel.active {
            self.channel.aim(natural, true);
        } else if shown - natural > REFLOW_MIN_DIPS {
            self.channel.jump(shown);
            self.channel.aim(natural, true);
        }
    }

    /// Follows the current `natural` extent and steps; `true` while moving.
    pub(crate) fn step(&mut self, natural: f32, dt: f32) -> bool {
        if !self.channel.active {
            return false;
        }
        if natural.is_finite() {
            self.channel.aim(natural, true);
        }
        self.channel.step(dt)
    }

    /// Ends the reflow at the natural extent.
    pub(crate) fn snap(&mut self) {
        self.channel.snap();
    }
}

/// Main-axis offset of the active indicator sliding to a sibling slot, keyed
/// by the slot that owns it now.
#[derive(Clone, Debug)]
pub(crate) struct IndicatorSlide {
    key: String,
    offset: MotionChannel,
}

impl IndicatorSlide {
    /// No indicator in flight.
    pub(crate) fn resting() -> Self {
        Self {
            key: String::new(),
            offset: MotionChannel::new(0.0, SPRING_INDICATOR_SLIDE),
        }
    }

    pub(crate) fn active(&self) -> bool {
        self.offset.active
    }

    /// Starts the slide of slot `key`'s indicator from `offset` back to its
    /// slot. Motion off or a negligible offset leaves it in place.
    pub(crate) fn begin(&mut self, key: &str, offset: f32, enabled: bool) {
        self.snap();
        if !enabled || !offset.is_finite() || offset.abs() <= REFLOW_MIN_DIPS {
            return;
        }
        self.key.clear();
        self.key.push_str(key);
        self.offset.jump(offset);
        self.offset.aim(0.0, true);
    }

    /// Current offset of slot `key`'s indicator (DIPs).
    pub(crate) fn offset_for(&self, key: &str) -> f32 {
        if self.offset.active && self.key == key {
            self.offset.value
        } else {
            0.0
        }
    }

    /// Steps the slide; `true` while moving.
    pub(crate) fn step(&mut self, dt: f32) -> bool {
        self.offset.step(dt)
    }

    /// Ends the slide on its slot.
    pub(crate) fn snap(&mut self) {
        self.offset.jump(0.0);
    }
}

/// The foreground slot before a layout change.
#[derive(Clone, Debug)]
pub(crate) struct IndicatorAnchor {
    key: String,
    group_id: String,
    launch_path: String,
}

/// The displayed strip just before a layout change.
#[derive(Clone, Debug)]
pub(crate) struct ReflowSnapshot {
    /// `(token, displayed main-axis center)` of every live cell.
    centers: Vec<(String, f32)>,
    /// Main-axis window origin (DIPs).
    origin: f32,
    /// Displayed main-axis pill extent (DIPs).
    extent: f32,
    foreground: Option<IndicatorAnchor>,
}

impl DockState {
    /// Main-axis screen origin of the dock window (DIPs), so a reflow across
    /// a window resize keeps every cell in place on screen.
    fn window_main_origin_dips(&self) -> f32 {
        let (x, y, _, _) = self.last_window_rect.unwrap_or((0, 0, 0, 0));
        let px = if layout::is_vertical(effective_edge(&self.settings)) {
            y
        } else {
            x
        };
        px as f32 / self.dpi.max(0.01)
    }

    /// Main-axis extent of a pill geometry.
    fn pill_main_extent(&self, pill: (f32, f32, f32, f32)) -> f32 {
        if layout::is_vertical(effective_edge(&self.settings)) {
            pill.3
        } else {
            pill.2
        }
    }

    /// Live pill with its main-axis extent held by a running reflow.
    pub(crate) fn reflow_pill_geometry(
        &self,
        natural: (f32, f32, f32, f32),
    ) -> (f32, f32, f32, f32) {
        if !self.pill_reflow.active() {
            return natural;
        }
        let vertical = layout::is_vertical(effective_edge(&self.settings));
        let (win_w, win_h) = self.window_dips_for_layout();
        let window_main = if vertical { win_h } else { win_w };
        let extent = self
            .pill_reflow
            .extent(self.pill_main_extent(natural))
            .min(window_main.max(1.0));
        reflowed_pill(natural, extent, vertical)
    }

    /// Captures the displayed strip before a layout change. `None` with
    /// motion off, or while an item drag or landing owns the slide springs.
    pub(crate) fn reflow_snapshot(&self) -> Option<ReflowSnapshot> {
        if !self.animations_effective()
            || self.content_order_drag.is_some()
            || self.landing.is_some()
        {
            return None;
        }
        let now = Instant::now();
        let extent = self.pill_main_extent(self.live_pill_geometry_at(now));
        let centers = self
            .live_content_cells()
            .into_iter()
            .map(|cell| {
                let shown = cell.center() + self.content_item_slide_x(cell.item);
                (cell.token, shown)
            })
            .collect();
        let foreground = self
            .slots
            .iter()
            .find(|slot| slot.is_foreground && !slot.windows.is_empty() && !slot.is_exiting())
            .map(|slot| IndicatorAnchor {
                key: slot.key.clone(),
                group_id: slot.group_id.clone(),
                launch_path: slot.launch_path.clone(),
            });
        Some(ReflowSnapshot {
            centers,
            origin: self.window_main_origin_dips(),
            extent,
            foreground,
        })
    }

    /// Plays the change since `snapshot` as one reflow: a shrinking pill keeps
    /// its displayed extent, every cell keeps its displayed place, and the
    /// active indicator slides to a sibling slot. All of them settle on the
    /// natural layout, which was computed once.
    pub(crate) fn finish_reflow(&mut self, snapshot: Option<ReflowSnapshot>) {
        let Some(before) = snapshot else {
            return;
        };
        if !self.animations_effective() {
            self.pill_reflow.snap();
            self.indicator_slide.snap();
            return;
        }
        let now = Instant::now();
        let natural = self.pill_main_extent(self.natural_pill_geometry(now, false));
        self.pill_reflow.begin(before.extent, natural, true);
        let origin = self.window_main_origin_dips();
        let cells = self.live_content_cells();
        let mut moving = self.pill_reflow.active();
        for cell in &cells {
            let Some(&(_, shown)) = before
                .centers
                .iter()
                .find(|(token, _)| *token == cell.token)
            else {
                continue;
            };
            let offset = flip_offset(shown, before.origin, cell.center(), origin);
            if let Some((slide, _)) = self.content_slide_mut(cell.item)
                && (offset - *slide).abs() > REFLOW_MIN_DIPS
            {
                *slide = offset;
                moving = true;
            }
        }

        let mut foreground_moved = false;
        let mut handoff: Option<(String, f32)> = None;
        let next_foreground = self
            .slots
            .iter()
            .find(|slot| slot.is_foreground && !slot.windows.is_empty() && !slot.is_exiting());
        if let Some(previous) = &before.foreground
            && let Some(next) = next_foreground
            && next.key != previous.key
        {
            foreground_moved = true;
            let siblings = indicator_siblings(
                (previous.group_id.as_str(), previous.launch_path.as_str()),
                (next.group_id.as_str(), next.launch_path.as_str()),
            );
            if siblings
                && let Some(&(_, from)) = before
                    .centers
                    .iter()
                    .find(|(token, _)| *token == previous.key)
                && let Some(to) = cells.iter().find(|cell| cell.token == next.key)
            {
                let shown_to = to.center() + self.content_item_slide_x(to.item);
                let offset = flip_offset(from, before.origin, shown_to, origin);
                handoff = Some((next.key.clone(), offset));
            }
        }
        if let Some((key, offset)) = handoff {
            self.indicator_slide.begin(&key, offset, true);
            moving |= self.indicator_slide.active();
        } else if foreground_moved {
            // The foreground left for an unrelated slot: no stale slide.
            self.indicator_slide.snap();
        }
        if moving {
            self.ensure_animation();
        }
    }

    /// Per-frame reflow: the pill follows its natural extent and the
    /// indicator slide steps. Returns `true` while either moves.
    pub(crate) fn step_reflow(&mut self, now: Instant, dt: f32) -> bool {
        let mut moving = false;
        if self.pill_reflow.active() {
            let natural = self.pill_main_extent(self.natural_pill_geometry(now, false));
            moving |= self.pill_reflow.step(natural, dt);
        }
        moving |= self.indicator_slide.step(dt);
        moving
    }

    /// Whether a reflow still needs frames.
    pub(crate) fn reflow_in_motion(&self) -> bool {
        self.pill_reflow.active() || self.indicator_slide.active()
    }

    /// Motion off: every reflow channel ends at its target.
    pub(crate) fn snap_reflow(&mut self) {
        self.pill_reflow.snap();
        self.indicator_slide.snap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opentaskbar_ui::motion::step_scalar_spring;

    const DT: f32 = 1.0 / 60.0;

    #[test]
    fn a_shrinking_pill_reflows_on_fluid_and_settles_to_idle() {
        let mut pill = PillReflow::resting();
        assert!(!pill.active());
        pill.begin(200.0, 144.0, true);
        assert!(pill.active());
        assert_eq!(pill.extent(144.0), 200.0, "the pill starts where it shows");
        let mut frames = 0;
        let mut previous = pill.extent(144.0);
        while pill.step(144.0, DT) {
            frames += 1;
            assert!(frames < 60, "reflow never settled");
            let shown = pill.extent(144.0);
            assert!(shown >= 144.0, "a reflow never fakes an overflow");
            assert!(shown <= previous + 1.0e-3, "a shrink never grows back");
            previous = shown;
        }
        assert!(!pill.active(), "a settled reflow requests no frames");
        assert_eq!(pill.extent(144.0), 144.0);
        assert!(!pill.step(144.0, DT));
    }

    #[test]
    fn pill_edges_track_the_sliding_outer_cells() {
        // An unpin removes 56 DIPs: the pill shrinks by 56 about its center
        // while the outer cell slides back 28. Same spring, same frames.
        let mut pill = PillReflow::resting();
        pill.begin(256.0, 200.0, true);
        let (mut slide, mut slide_vel) = (28.0_f32, 0.0_f32);
        for _ in 0..10 {
            let pill_moving = pill.step(200.0, DT);
            let slide_moving =
                step_scalar_spring(&mut slide, &mut slide_vel, 0.0, DT, SPRING_SLIDE);
            if !pill_moving || !slide_moving {
                break;
            }
            let half_gap = (pill.channel.value - 200.0) * 0.5;
            assert!((half_gap - slide).abs() < 1.0e-2, "{half_gap} vs {slide}");
        }
        assert_eq!(SPRING_REFLOW.omega, SPRING_SLIDE.omega);
        assert_eq!(SPRING_REFLOW.zeta, SPRING_SLIDE.zeta);
    }

    #[test]
    fn growth_and_reduced_motion_take_the_natural_extent_at_once() {
        let mut pill = PillReflow::resting();
        pill.begin(100.0, 180.0, true);
        assert!(!pill.active(), "content must never overflow a growing pill");
        assert_eq!(pill.extent(180.0), 180.0);
        pill.begin(240.0, 120.0, false);
        assert!(!pill.active(), "reduced motion builds no reflow");
        assert_eq!(pill.extent(120.0), 120.0);
        pill.begin(240.0, 120.0, true);
        assert!(pill.active());
        pill.snap();
        assert!(!pill.active());
        assert_eq!(pill.extent(120.0), 120.0);
    }

    #[test]
    fn reflowed_pill_widens_about_its_center_on_either_axis() {
        let natural = (100.0, 10.0, 200.0, 48.0);
        assert_eq!(
            reflowed_pill(natural, 256.0, false),
            (72.0, 10.0, 256.0, 48.0)
        );
        assert_eq!(reflowed_pill(natural, 120.0, false), natural);
        let side = (4.0, 100.0, 56.0, 300.0);
        assert_eq!(reflowed_pill(side, 340.0, true), (4.0, 80.0, 56.0, 340.0));
        assert_eq!(reflowed_pill(side, f32::NAN, true), side);
    }

    #[test]
    fn flip_offset_keeps_cells_in_place_across_a_window_move() {
        // A cell shown at 300 in a window at 500 now lays out at 272 in a
        // window that moved to 528: it is already where it shows.
        assert_eq!(flip_offset(300.0, 500.0, 272.0, 528.0), 0.0);
        assert_eq!(flip_offset(300.0, 500.0, 244.0, 500.0), 56.0);
        assert_eq!(flip_offset(0.0, 0.0, 5_000.0, 0.0), -REFLOW_MAX_SLIDE);
        assert_eq!(flip_offset(f32::NAN, 0.0, 0.0, 0.0), 0.0);
    }

    #[test]
    fn app_close_shrinks_on_gentle_while_the_gap_flows_on_fluid() {
        assert_eq!(close_shrink_progress(0.0), 0.0);
        assert_eq!(close_shrink_progress(1.0), 1.0);
        assert_eq!(close_shrink_progress(f32::NAN), 0.0);
        assert_eq!(close_reflow_progress(0.0), 0.0);
        assert_eq!(close_reflow_progress(1.0), 1.0);
        let mut previous = 0.0;
        for step in 1..100 {
            let u = step as f32 / 100.0;
            let shrink = close_shrink_progress(u);
            let reflow = close_reflow_progress(u);
            assert!(shrink >= previous, "a gentle close never reverses");
            assert!(shrink < 1.0, "the icon is gone only at the end");
            assert!((0.0..=1.0).contains(&reflow));
            previous = shrink;
        }
        // Both start on the same frame; the gap leads the fading icon.
        assert!(close_reflow_progress(0.25) > close_shrink_progress(0.25));
        let start = Instant::now();
        let duration = Duration::from_millis(240);
        assert_eq!(close_progress(Some(start), duration, start), 0.0);
        assert_eq!(close_progress(Some(start), duration, start + duration), 1.0);
        assert_eq!(
            close_layout_progress(Some(start), duration, start + duration),
            1.0
        );
        assert_eq!(close_progress(None, duration, start), 0.0);
    }

    #[test]
    fn hover_exit_decays_on_fluid_while_tracking_stays_crisp() {
        let (omega, zeta) = MotionPreset::Fluid.omega_zeta();
        let (k, c) = layout::fisheye_spring_params(false);
        assert!((k - omega * omega).abs() < 1.0e-3);
        assert!((c - 2.0 * zeta * omega).abs() < 1.0e-3);
        let (hover_k, hover_c) = layout::fisheye_spring_params(true);
        assert_eq!(hover_k, layout::HOVER_SPRING_STIFFNESS);
        assert_eq!(hover_c, layout::critical_damping(hover_k));
        // The arch returns to rest and the spring settles (0 FPS idle).
        let (mut scale, mut vel) = (1.5_f32, 0.0_f32);
        let mut settled = false;
        for _ in 0..120 {
            let (next, next_vel, done) = layout::step_spring_with(scale, 1.0, vel, DT, 1.5, k, c);
            assert!(next >= 1.0, "the arch never sinks below rest");
            (scale, vel) = (next, next_vel);
            if done {
                settled = true;
                break;
            }
        }
        assert!(settled);
        assert_eq!((scale, vel), (1.0, 0.0));
    }

    #[test]
    fn press_squish_follows_the_press_axis_and_flips_for_side_docks() {
        let pressed = 0.86;
        let held = press_squish(pressed, pressed, true);
        assert!((held.0 - PRESS_SQUISH_CROSS).abs() < 1.0e-6);
        assert!((held.1 - PRESS_SQUISH_AXIS).abs() < 1.0e-6);
        // Bottom dock: wider along X, shorter along Y (toward the edge).
        assert_eq!(axis_scale(held, false), held);
        // Side dock: the press axis is X.
        assert_eq!(axis_scale(held, true), (held.1, held.0));
        assert_eq!(press_squish(1.0, pressed, true), (1.0, 1.0));
        assert_eq!(press_squish(pressed, pressed, false), (1.0, 1.0));
        assert_eq!(press_squish(0.9, 1.0, true), (1.0, 1.0));
        // The release bounce inverts the squish, bounded.
        let bounce = press_squish(1.05, pressed, true);
        assert!(bounce.0 < 1.0 && bounce.1 > 1.0);
        let wild = press_squish(2.0, pressed, true);
        assert!((wild.1 - (2.0 - PRESS_SQUISH_AXIS)).abs() < 1.0e-6);
    }

    #[test]
    fn press_squish_springs_back_to_exactly_rest() {
        let pressed = press_scale_for(IconAnimationSettings::default().press_depth);
        let (mut press, mut vel) = (1.0_f32, 0.0_f32);
        while step_scalar_spring(&mut press, &mut vel, pressed, DT, SPRING_PRESS_DOWN) {}
        let held = press_squish(press, pressed, true);
        if pressed < 0.999 {
            assert!(held.1 < 1.0, "a held press squishes");
        }
        let mut frames = 0;
        while step_scalar_spring(&mut press, &mut vel, 1.0, DT, SPRING_PRESS_RELEASE) {
            frames += 1;
            assert!(frames < 120, "release never settled");
        }
        assert_eq!(press_squish(press, pressed, true), (1.0, 1.0));
    }

    #[test]
    fn indicator_expands_on_snappy_and_settles_without_overshoot() {
        for params in [SPRING_INDICATOR_ACTIVE, SPRING_INDICATOR_PRESENCE] {
            assert_eq!(
                (params.omega, params.zeta),
                MotionPreset::Snappy.omega_zeta()
            );
            let (mut active, mut vel) = (0.0_f32, 0.0_f32);
            let mut frames = 0;
            while step_scalar_spring(&mut active, &mut vel, 1.0, DT, params) {
                assert!(active <= 1.0, "the pill never outgrows its width");
                frames += 1;
                assert!(frames < 30, "dot to pill is snappy");
            }
            assert_eq!((active, vel), (1.0, 0.0));
        }
    }

    #[test]
    fn indicator_slides_to_a_sibling_slot_and_settles_to_idle() {
        let mut slide = IndicatorSlide::resting();
        assert!(!slide.active());
        slide.begin("app-b", -64.0, true);
        assert!(slide.active());
        assert_eq!(slide.offset_for("app-b"), -64.0);
        assert_eq!(slide.offset_for("app-a"), 0.0);
        let mut frames = 0;
        while slide.step(DT) {
            frames += 1;
            assert!(frames < 60, "indicator slide never settled");
        }
        assert!(!slide.active(), "a settled indicator requests no frames");
        assert_eq!(slide.offset_for("app-b"), 0.0);

        slide.begin("app-b", -64.0, false);
        assert!(
            !slide.active(),
            "reduced motion moves the indicator at once"
        );
        assert_eq!(slide.offset_for("app-b"), 0.0);
        slide.begin("app-b", 0.2, true);
        assert!(!slide.active());
        slide.begin("app-b", 40.0, true);
        slide.snap();
        assert!(!slide.active());
    }

    #[test]
    fn indicator_travels_only_between_sibling_slots() {
        assert!(indicator_siblings(("work", "a.exe"), ("work", "b.exe")));
        assert!(indicator_siblings(("", r"C:\A.exe"), ("", r"c:\a.EXE")));
        assert!(!indicator_siblings(("", r"C:\A.exe"), ("", r"C:\B.exe")));
        assert!(!indicator_siblings(("", ""), ("", "")));
    }

    #[test]
    fn reduced_motion_builds_no_reflow_curve() {
        let mut pill = PillReflow::resting();
        let mut slide = IndicatorSlide::resting();
        pill.begin(300.0, 100.0, false);
        slide.begin("app", 50.0, false);
        assert!(!pill.active() && !slide.active());
        assert!(!pill.step(100.0, DT) && !slide.step(DT));
        assert_eq!(press_squish(0.5, 0.86, false), (1.0, 1.0));
    }
}
