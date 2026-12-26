//! Spring motion of a dragged dock item: an app ghost, a folder stack, a
//! widget or the background-apps group. One model serves every drag kind. It
//! lives on the shared order transaction ([`ContentOrderDrag`]) while the
//! pointer is down, and on the [`Landing`] that follows a drop or a cancel.
//!
//! A pointer move only records the pointer and asks for one frame. The VSync
//! tick then applies the reorder target once, aims the follow spring at the
//! pointer and steps it, so a 1-8 kHz mouse never commits more than once per
//! frame. A settled drag reports no motion and the frame producer parks, even
//! while the button is still held (zero idle frames). With motion off every
//! channel jumps to its target and no spring runs.

use crate::dock::*;
use opentaskbar_ui::motion::{MotionChannel, MotionPreset, MotionSet, ScalarSpringParams};

/// Main-axis travel bound of the follow channel (DIPs).
const FOLLOW_BOUND: f32 = 100_000.0;
/// The dragged item following the pointer: short enough to stay unnoticed,
/// long enough to filter input jitter.
const FOLLOW: ScalarSpringParams =
    MotionPreset::DragFollow.spring(-FOLLOW_BOUND, FOLLOW_BOUND, 0.05, 0.5);
/// Lift from resting (0) to raised (1) once the drag threshold is crossed.
const LIFT: ScalarSpringParams = MotionPreset::Lift.spring(0.0, 1.0, 0.002, 0.02);
/// Lowering back to rest after a drop or a cancel.
const LAND: ScalarSpringParams = MotionPreset::Gentle.spring(0.0, 1.0, 0.002, 0.02);
/// Share of a neighbour's width the dragged center must pass that neighbour's
/// center by before the two swap (at least `DRAG_THRESHOLD_PX`).
pub(crate) const REORDER_HYSTERESIS_RATIO: f32 = 0.18;

/// Displayed pose of a lifted item.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct DragPose {
    /// Main-axis center (DIPs).
    pub(crate) center: f32,
    /// Velocity of `center` (DIPs/s); exactly zero at rest.
    pub(crate) center_vel: f32,
    /// Lift progress: `0.0` resting, `1.0` raised.
    pub(crate) lift: f32,
    /// Velocity of `lift`; exactly zero at rest.
    pub(crate) lift_vel: f32,
}

impl DragPose {
    /// A fully raised pose pinned to the raw pointer, for a drag without an
    /// order transaction (a background-app pin, an exiting app).
    pub(crate) const fn raised(center: f32) -> Self {
        Self {
            center,
            center_vel: 0.0,
            lift: 1.0,
            lift_vel: 0.0,
        }
    }

    pub(super) fn ghost_center(self, start: f32, end: f32, dim: f32) -> f32 {
        let min = start + dim * 0.5;
        let max = end - dim * 0.5;
        if min > max {
            // A lifted icon can outgrow a short side dock. Center it in the viewport.
            (start + end) * 0.5
        } else {
            self.center.clamp(min, max)
        }
    }
}

/// Follow and lift springs of one dragged item.
#[derive(Clone, Copy, Debug)]
pub(crate) struct DragPhysics {
    /// `[follow, lift]`.
    motion: MotionSet<2>,
}

impl DragPhysics {
    /// A resting item displayed at `center`.
    pub(crate) fn new(center: f32) -> Self {
        Self {
            motion: MotionSet::new([
                MotionChannel::new(center, FOLLOW),
                MotionChannel::new(0.0, LIFT),
            ]),
        }
    }

    /// Raises the item and aims it at the pointer-derived `center`; both jump
    /// when motion is off. Velocity carries over, so a moving target never jerks.
    pub(crate) fn track(&mut self, center: f32, enabled: bool) {
        let [follow, lift] = &mut self.motion.channels;
        follow.aim(center, enabled);
        lift.aim(1.0, enabled);
    }

    pub(crate) fn resume_lift(&mut self, pose: DragPose) {
        let lift = &mut self.motion.channels[1];
        lift.jump(pose.lift);
        lift.vel = pose.lift_vel;
    }

    /// Keep a fast pointer inside the lifted cell. Preserve the spring's
    /// velocity for small reversals, but do not let it coast past the grab.
    fn constrain_follow(&mut self, radius: f32) {
        let follow = &mut self.motion.channels[0];
        if !follow.active || radius <= 0.0 {
            return;
        }
        let delta = follow.value - follow.target;
        if delta.abs() > radius {
            follow.value = follow.target + delta.signum() * radius;
            let speed = radius * follow.params.omega;
            follow.vel = follow.vel.clamp(-speed, speed);
        }
    }

    /// Lowers the item after a drop or a cancel. Its position is handed to the
    /// slide spring of its cell, so the follow channel freezes where it is.
    pub(crate) fn land(&mut self, enabled: bool) {
        let [follow, lift] = &mut self.motion.channels;
        follow.jump(follow.value);
        lift.params = LAND;
        lift.aim(0.0, enabled);
    }

    /// Whether the item was ever raised by [`DragPhysics::track`].
    pub(crate) fn raised(&self) -> bool {
        let lift = &self.motion.channels[1];
        lift.target > 0.0 || lift.value > 0.0
    }

    pub(crate) fn pose(&self) -> DragPose {
        let [follow, lift] = &self.motion.channels;
        DragPose {
            center: follow.value,
            center_vel: follow.vel,
            lift: lift.value,
            lift_vel: lift.vel,
        }
    }

    /// Steps both springs; returns `true` while either moves.
    pub(crate) fn step(&mut self, dt: f32) -> bool {
        self.motion.step(dt)
    }

    /// `false` once both springs are settled: the drag needs no more frames.
    pub(crate) fn in_motion(&self) -> bool {
        self.motion.any_active()
    }
}

/// A dropped or cancelled item lowering into its cell. Its position rides the
/// cell's slide spring; this only carries the lift. The app or stack ghost
/// stays visible until the lift settles, then the real visual takes over in
/// the same frame.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Landing {
    pub(crate) item: layout::ContentItem,
    physics: DragPhysics,
}

impl DockState {
    /// Raw pointer (main axis) and grab offset of the active, reordering item drag.
    fn active_drag_grab(&self) -> Option<(f32, f32)> {
        self.drag
            .filter(|drag| drag.active && !drag.ghost_external)
            .map(|drag| (drag.current_x, drag.grab_offset_x))
            .or_else(|| {
                self.widget_drag
                    .filter(|drag| drag.active)
                    .map(|drag| (drag.current_x, drag.grab_offset_x))
            })
            .or_else(|| {
                self.stack_drag
                    .filter(|drag| drag.active)
                    .map(|drag| (drag.current_x, drag.grab_offset_x))
            })
            .or_else(|| {
                self.tray_drag
                    .filter(|drag| drag.active && self.pressed_tray_pin.is_none())
                    .map(|drag| (drag.current_x, drag.grab_offset_x))
            })
    }

    /// Displayed pose of the dragged `item` whose raw pointer is `current_x`.
    pub(crate) fn drag_pose(
        &self,
        item: layout::ContentItem,
        current_x: f32,
        grab_offset_x: f32,
    ) -> DragPose {
        self.content_order_drag
            .as_ref()
            .filter(|drag| drag.source == item)
            .map_or_else(
                || DragPose::raised(current_x - grab_offset_x),
                |drag| drag.physics.pose(),
            )
    }

    /// The landing item and its pose. The pose center is the frozen drop
    /// position; renderers use the item's sliding cell instead.
    pub(crate) fn landing_item(&self) -> Option<(layout::ContentItem, DragPose)> {
        self.landing
            .map(|landing| (landing.item, landing.physics.pose()))
    }

    /// Lift pose of `item` while it lands.
    pub(crate) fn landing_pose(&self, item: layout::ContentItem) -> Option<DragPose> {
        self.landing_item()
            .filter(|(landing, _)| *landing == item)
            .map(|(_, pose)| pose)
    }

    /// Records that an item drag moved and asks for one frame. However many
    /// moves arrive before the next VSync tick, it applies only the last one.
    pub(crate) fn request_drag_frame(&mut self) {
        self.drag_pointer_dirty = true;
        self.wake_visuals();
    }

    /// Whether a drag still needs frames: an unapplied pointer move, a follow
    /// or lift spring in flight, or a landing. `false` once everything settled.
    pub(crate) fn drag_physics_in_motion(&self) -> bool {
        self.drag_pointer_dirty
            || self.landing.is_some()
            || self
                .content_order_drag
                .as_ref()
                .is_some_and(|drag| drag.physics.in_motion())
    }

    /// Per-frame drag motion: applies the latest pointer move once, then steps
    /// the follow, lift and landing springs. Returns `true` while any moves.
    pub(crate) fn step_drag_physics(
        &mut self,
        dt: f32,
        now: Instant,
    ) -> (bool, Option<sync::FrameGeometry>) {
        let enabled = self.animations_effective();
        if !enabled {
            self.landing = None;
        }
        let mut frame = None;
        if std::mem::take(&mut self.drag_pointer_dirty) {
            if self
                .drag
                .is_some_and(|drag| drag.active && !drag.ghost_external)
            {
                frame = Some(self.apply_drag_target(now, None));
            } else if let Some((pointer, _)) = self.active_drag_grab() {
                frame = Some(self.apply_drag_target(now, Some(pointer)));
            }
        }
        let grab = self.active_drag_grab();
        let cell = self.size_profile().cell;
        let mut moving = false;
        if let Some(drag) = self.content_order_drag.as_mut() {
            if let Some((pointer, grab_offset_x)) = grab {
                drag.physics.track(pointer - grab_offset_x, enabled);
            }
            moving |= drag.physics.step(dt);
            if let Some((_, offset)) = grab {
                let width = drag.spans[drag.from].1.min(cell);
                drag.physics
                    .constrain_follow((width * 0.5 - offset.abs()).max(DRAG_THRESHOLD_PX));
            }
        }
        let landing = self
            .landing
            .as_mut()
            .is_some_and(|landing| landing.physics.step(dt));
        if !landing {
            self.landing = None;
        }
        (moving || landing, frame)
    }

    /// Hands a dropped or cancelled item back to its resting cell: the slide
    /// spring carries it on from where it is displayed, with its velocity,
    /// while the lift lowers. With motion off it lands at once.
    pub(crate) fn land_content_item(
        &mut self,
        source: layout::ContentItem,
        mut physics: DragPhysics,
    ) {
        let enabled = self.animations_effective();
        let pose = physics.pose();
        if enabled
            && let Some(cell) = self
                .live_content_cells()
                .into_iter()
                .find(|cell| cell.item == source)
            && let Some((offset, velocity)) = self.content_slide_mut(source)
        {
            // Replace, rather than accumulate, any residual offset.
            *offset =
                (pose.center - cell.center()).clamp(SPRING_SLIDE.min_bound, SPRING_SLIDE.max_bound);
            // Release into the same spring as the neighbouring slots. A
            // high-speed flick must not carry the icon beyond the next cell.
            let spill = cell.axis.main_span(cell.rect);
            let speed = (spill.1 - spill.0).max(0.0) * SPRING_SLIDE.omega;
            *velocity = pose.center_vel.clamp(-speed, speed);
        }
        physics.land(enabled);
        self.landing = physics.in_motion().then_some(Landing {
            item: source,
            physics,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 1.0 / 60.0;

    fn settle(physics: &mut DragPhysics) -> usize {
        let mut frames = 0;
        while physics.step(DT) {
            frames += 1;
            assert!(frames < 600, "drag physics never settled");
        }
        frames
    }

    #[test]
    fn stack_ghost_stays_centered_when_the_lift_outgrows_the_viewport() {
        // A side dock can shrink to 48 DIPs. The Extra Large icon fits at rest.
        let (start, end) = crate::dock::pill_viewport(0.0, 48.0);
        let left = DragPose::raised(-20.0);
        let right = DragPose::raised(80.0);
        assert_eq!(left.ghost_center(start, end, 44.0), 23.0);
        assert_eq!(right.ghost_center(start, end, 44.0), 25.0);
        for dim in [end - start, 44.0 * 1.12, 96.0] {
            assert_eq!(left.ghost_center(start, end, dim), 24.0);
            assert_eq!(right.ghost_center(start, end, dim), 24.0);
        }
        assert_eq!(left.ghost_center(11.5, 12.5, 44.0), 12.0);
        assert_eq!(DragPose::raised(72.0).ghost_center(20.0, 180.0, 48.0), 72.0);
    }

    #[test]
    fn a_new_drag_rests_at_its_cell_and_needs_no_frames() {
        let physics = DragPhysics::new(120.0);
        assert!(!physics.in_motion());
        assert!(!physics.raised());
        assert_eq!(
            physics.pose(),
            DragPose {
                center: 120.0,
                center_vel: 0.0,
                lift: 0.0,
                lift_vel: 0.0
            }
        );
    }

    #[test]
    fn tracking_lifts_smoothly_then_settles_to_zero_frames() {
        let mut physics = DragPhysics::new(0.0);
        physics.track(80.0, true);
        assert!(physics.in_motion() && physics.raised());
        physics.step(DT);
        let first = physics.pose();
        assert!(first.center > 0.0 && first.center < 80.0, "{first:?}");
        assert!(first.lift > 0.0 && first.lift < 1.0, "lift pops: {first:?}");
        let frames = settle(&mut physics);
        assert!(frames < 30, "follow lags {frames} frames");
        assert_eq!(physics.pose().center, 80.0);
        assert_eq!(physics.pose().lift, 1.0);
        assert!(!physics.in_motion(), "a held, settled drag needs no frames");
        assert!(!physics.step(DT));
    }

    #[test]
    fn rapid_retargets_keep_velocity_continuous() {
        let mut physics = DragPhysics::new(0.0);
        physics.track(100.0, true);
        for _ in 0..3 {
            physics.step(DT);
        }
        let before = physics.pose();
        physics.track(-40.0, true);
        let after = physics.pose();
        assert_eq!(
            (before.center, before.center_vel),
            (after.center, after.center_vel)
        );
        assert!(after.center_vel > 0.0);
    }

    #[test]
    fn reduced_motion_jumps_without_any_frame() {
        let mut physics = DragPhysics::new(10.0);
        physics.track(64.0, false);
        assert!(!physics.in_motion());
        assert_eq!(physics.pose(), DragPose::raised(64.0));
        physics.land(false);
        assert!(!physics.in_motion());
        assert_eq!(physics.pose().lift, 0.0);
    }

    #[test]
    fn landing_lowers_without_popping_and_freezes_the_position() {
        let mut physics = DragPhysics::new(0.0);
        physics.track(50.0, true);
        settle(&mut physics);
        physics.land(true);
        assert!(physics.in_motion());
        let mut previous = physics.pose().lift;
        assert_eq!(previous, 1.0);
        while physics.step(DT) {
            let pose = physics.pose();
            assert!(pose.lift <= previous, "a gentle landing never bounces");
            assert!(previous - pose.lift < 0.25, "lift drops too fast");
            assert_eq!(pose.center, 50.0);
            previous = pose.lift;
        }
        assert_eq!(physics.pose().lift, 0.0);
        assert!(!physics.in_motion());
    }
}
