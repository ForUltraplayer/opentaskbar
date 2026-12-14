//! Shared spring motion of the dock, the island cards and the flyouts: pure
//! math with no window, GPU or `windows` crate dependency.
//!
//! A spring either plays on the compositor clock as an 8-segment cubic Hermite
//! [`Curve`] (the UI thread only arms one settle timer), or is stepped once per
//! frame with [`step_scalar_spring`] while it follows the pointer. Both paths
//! use the same closed-form solution, so they are frame-rate independent and
//! settle exactly on the target. A settled channel reports inactive, which is
//! the single gate that lets the frame producer stop (zero idle frames).

use std::time::{Duration, Instant};

/// Upper bound of a simulated settle; a valid spring settles far earlier.
const MAX_SETTLE_SECS: f32 = 4.0;
/// Simulation step of [`settle_secs`].
const SETTLE_PROBE_DT: f32 = 1.0 / 480.0;

fn finite_or(value: f32, fallback: f32) -> f32 {
    if value.is_finite() { value } else { fallback }
}

fn after(start: Instant, millis: f32) -> Instant {
    start + Duration::from_secs_f32((millis.max(0.0)) / 1000.0)
}

/// Tuning of one [`step_scalar_spring`] animation channel.
#[derive(Clone, Copy, Debug)]
pub struct ScalarSpringParams {
    /// Natural angular frequency in rad/s (e.g. 22.0..32.0).
    pub omega: f32,
    /// Damping ratio: below `0.999` is under-damped, otherwise critically damped.
    pub zeta: f32,
    /// Lowest value the spring may report.
    pub min_bound: f32,
    /// Highest value the spring may report.
    pub max_bound: f32,
    /// Strict finite settle position cutoff.
    pub pos_eps: f32,
    /// Strict finite settle velocity cutoff.
    pub vel_eps: f32,
}

/// The named spring tunings every surface shares. A preset fixes frequency and
/// damping; [`MotionPreset::spring`] adds the bounds and settle epsilons of the
/// animated unit (DIPs, scale or progress).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MotionPreset {
    /// ω 30, ζ 0.90 (~170 ms): indicators, chip states, highlights, selection.
    Snappy,
    /// ω 26, ζ 0.86 (~210 ms): neighbour displacement, reflow, drop settle and
    /// card open (the island `CARD_OPEN` tuning).
    Fluid,
    /// ω 16, ζ 1.0 (~300 ms): tucks, fades and the drop of a lifted item.
    Gentle,
    /// ω 32, ζ 1.0 (~120 ms): a press going down. The release keeps its own
    /// under-damped tuning so it can bounce.
    TactilePress,
    /// ω 48, ζ 0.92 (~90 ms): a dragged item following the pointer; short
    /// enough to stay unnoticed while it filters input jitter.
    DragFollow,
    /// ω 30, ζ 0.78 (~200 ms): the lift (scale, elevation, shadow) of a grab.
    Lift,
}

impl MotionPreset {
    /// `(omega, zeta)` of the preset.
    #[must_use]
    pub const fn omega_zeta(self) -> (f32, f32) {
        match self {
            Self::Snappy => (30.0, 0.90),
            Self::Fluid => (26.0, 0.86),
            Self::Gentle => (16.0, 1.0),
            Self::TactilePress => (32.0, 1.0),
            Self::DragFollow => (48.0, 0.92),
            Self::Lift => (30.0, 0.78),
        }
    }

    /// The preset as spring parameters of one unit.
    #[must_use]
    pub const fn spring(
        self,
        min_bound: f32,
        max_bound: f32,
        pos_eps: f32,
        vel_eps: f32,
    ) -> ScalarSpringParams {
        let (omega, zeta) = self.omega_zeta();
        ScalarSpringParams {
            omega,
            zeta,
            min_bound,
            max_bound,
            pos_eps,
            vel_eps,
        }
    }
}

/// Advances `(value, vel)` toward `target` over `dt`, returning `true` while still moving.
/// Snaps to rest and returns `false` once within `(pos_eps, vel_eps)` or when
/// the state, target, or tuning is invalid. Non-finite frame times use 16 ms.
///
/// The step is the exact closed-form solution, so it is frame-rate independent.
/// Ratios of `0.999` and above use the critically damped form; lower ones are
/// under-damped and floored at `0.05`. A target outside the bounds is clamped to
/// them so the spring can still settle, and velocity pushing into a bound is
/// dropped on contact. A NaN `target` holds the current finite value, or uses zero
/// if the current value is also non-finite. Invalid bounds use the full finite
/// `f32` range for the snap.
pub fn step_scalar_spring(
    value: &mut f32,
    vel: &mut f32,
    target: f32,
    dt: f32,
    params: ScalarSpringParams,
) -> bool {
    let dt = if dt.is_finite() {
        dt.clamp(0.001, 0.05)
    } else {
        0.016
    };
    let valid_bounds = params.min_bound.is_finite()
        && params.max_bound.is_finite()
        && params.min_bound <= params.max_bound;
    let (min_bound, max_bound) = if valid_bounds {
        (params.min_bound, params.max_bound)
    } else {
        (f32::MIN, f32::MAX)
    };
    let bounded = |v: f32| v.clamp(min_bound, max_bound);

    let inputs_finite = [
        *value,
        *vel,
        target,
        params.omega,
        params.zeta,
        params.pos_eps,
        params.vel_eps,
    ]
    .iter()
    .all(|v| v.is_finite());
    if !valid_bounds
        || !inputs_finite
        || params.omega <= 0.0
        || params.pos_eps < 0.0
        || params.vel_eps < 0.0
    {
        let rest = if !target.is_nan() {
            target
        } else if value.is_finite() {
            *value
        } else {
            0.0
        };
        *value = bounded(rest);
        *vel = 0.0;
        return false;
    }

    let goal = bounded(target);
    if *value == goal && *vel == 0.0 {
        return false;
    }
    let omega = params.omega;
    let offset = *value - goal;
    let velocity = *vel;
    let (next_offset, next_velocity) = if params.zeta < 0.999 {
        let zeta = params.zeta.max(0.05);
        let sigma = zeta * omega;
        let omega_d = omega * (1.0 - zeta * zeta).sqrt();
        let decay = (-sigma * dt).exp();
        let (sin, cos) = (omega_d * dt).sin_cos();
        let c = (velocity + sigma * offset) / omega_d;
        (
            decay * (offset * cos + c * sin),
            decay * (velocity * cos - (omega_d * offset + sigma * c) * sin),
        )
    } else {
        // x(t) = (x0 + (v0 + omega*x0) t) e^(-omega t).
        let decay = (-omega * dt).exp();
        let b = velocity + omega * offset;
        (
            (offset + b * dt) * decay,
            (velocity - omega * b * dt) * decay,
        )
    };

    let raw = goal + next_offset;
    // Extreme but finite inputs can still overflow the intermediate terms.
    if !raw.is_finite() || !next_velocity.is_finite() {
        *value = goal;
        *vel = 0.0;
        return false;
    }
    let next = bounded(raw);
    let into_bound = (raw > next && next_velocity > 0.0) || (raw < next && next_velocity < 0.0);
    *value = next;
    *vel = if into_bound { 0.0 } else { next_velocity };

    if (*value - goal).abs() <= params.pos_eps && vel.abs() <= params.vel_eps {
        *value = goal;
        *vel = 0.0;
        return false;
    }
    true
}

/// Closed-form spring state `(offset, velocity)` `t` seconds after `(x0, v0)`,
/// as an offset from the goal; the same solution as [`step_scalar_spring`].
#[must_use]
pub fn spring_offset_at(x0: f32, v0: f32, t: f32, params: ScalarSpringParams) -> (f32, f32) {
    let omega = params.omega;
    if params.zeta < 0.999 {
        let zeta = params.zeta.max(0.05);
        let sigma = zeta * omega;
        let omega_d = omega * (1.0 - zeta * zeta).sqrt();
        let decay = (-sigma * t).exp();
        let (sin, cos) = (omega_d * t).sin_cos();
        let c = (v0 + sigma * x0) / omega_d;
        (
            decay * (x0 * cos + c * sin),
            decay * (v0 * cos - (omega_d * x0 + sigma * c) * sin),
        )
    } else {
        let decay = (-omega * t).exp();
        let b = v0 + omega * x0;
        ((x0 + b * t) * decay, (v0 - omega * b * t) * decay)
    }
}

fn params_valid(params: ScalarSpringParams) -> bool {
    [params.omega, params.zeta, params.pos_eps, params.vel_eps]
        .iter()
        .all(|v| v.is_finite())
        && params.omega > 0.0
        && params.pos_eps >= 0.0
        && params.vel_eps >= 0.0
}

/// Seconds until a spring from `(x0, v0)` toward `x1` is within its epsilons.
#[must_use]
pub fn settle_secs(x0: f32, v0: f32, x1: f32, params: ScalarSpringParams) -> f32 {
    if ![x0, v0, x1].iter().all(|v| v.is_finite()) || !params_valid(params) {
        return 0.0;
    }
    let (offset, vel) = (x0 - x1, v0);
    if offset.abs() <= params.pos_eps && vel.abs() <= params.vel_eps {
        return 0.0;
    }
    let mut t = 0.0;
    while t < MAX_SETTLE_SECS {
        t += SETTLE_PROBE_DT;
        let (x, v) = spring_offset_at(offset, vel, t, params);
        if x.abs() <= params.pos_eps && v.abs() <= params.vel_eps {
            return t;
        }
    }
    MAX_SETTLE_SECS
}

/// Pixel-snaps a physical-pixel position only once its channel is at rest
/// (`vel == 0.0`, which every settled spring reports exactly). While moving the
/// sub-pixel value is kept, so a spring tail never steps in whole pixels, and
/// resting edges and text stay crisp.
#[must_use]
pub fn snap_if_rest(px: f32, vel: f32) -> f32 {
    if vel == 0.0 && px.is_finite() {
        px.round()
    } else {
        px
    }
}

/// One `AddCubic(begin, c0, c1, c2, c3)` segment: `c0 + c1·u + c2·u² + c3·u³`,
/// `u = t − begin` in seconds.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CubicSeg {
    pub begin: f32,
    pub c0: f32,
    pub c1: f32,
    pub c2: f32,
    pub c3: f32,
}

impl CubicSeg {
    /// A segment holding `value` from `begin`.
    #[must_use]
    pub fn constant(begin: f32, value: f32) -> Self {
        Self {
            begin,
            c0: value,
            ..Self::default()
        }
    }

    #[must_use]
    pub fn eval(&self, t: f32) -> f32 {
        let u = t - self.begin;
        self.c0 + u * (self.c1 + u * (self.c2 + u * self.c3))
    }

    /// `a + b·self`: a linear map of the curve, still exact.
    #[must_use]
    pub fn affine(self, a: f32, b: f32) -> Self {
        Self {
            begin: self.begin,
            c0: a + b * self.c0,
            c1: b * self.c1,
            c2: b * self.c2,
            c3: b * self.c3,
        }
    }
}

/// A fixed-size compositor curve: up to 8 cubic segments, then `End(end, value)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Curve {
    pub segs: [CubicSeg; 8],
    pub len: usize,
    pub end: f32,
    pub value: f32,
}

impl Curve {
    /// A curve that holds `value` from the start.
    #[must_use]
    pub fn hold(value: f32) -> Self {
        Self {
            segs: [CubicSeg::constant(0.0, value); 8],
            len: 1,
            end: 0.0,
            value,
        }
    }

    #[must_use]
    pub fn segments(&self) -> &[CubicSeg] {
        &self.segs[..self.len.min(8)]
    }

    /// Value at `t` seconds, as the compositor plays it.
    #[must_use]
    pub fn sample(&self, t: f32) -> f32 {
        if t >= self.end {
            return self.value;
        }
        self.segments()
            .iter()
            .rev()
            .find(|seg| t >= seg.begin)
            .map_or(self.segs[0].c0, |seg| seg.eval(t))
    }

    #[must_use]
    pub fn affine(mut self, a: f32, b: f32) -> Self {
        for seg in &mut self.segs {
            *seg = seg.affine(a, b);
        }
        self.value = a + b * self.value;
        self
    }

    /// Shifts the curve `delay` seconds later, holding its first value before.
    #[must_use]
    pub fn delayed(self, delay: f32) -> Self {
        if delay <= 0.0 || self.len >= 8 {
            return self;
        }
        let mut segs = [CubicSeg::default(); 8];
        segs[0] = CubicSeg::constant(0.0, self.segs[0].c0);
        for (i, seg) in self.segments().iter().enumerate() {
            segs[i + 1] = CubicSeg {
                begin: seg.begin + delay,
                ..*seg
            };
        }
        Self {
            segs,
            len: self.len + 1,
            end: self.end + delay,
            value: self.value,
        }
    }
}

/// The 8-segment Hermite curve of a spring from rest at `x0` to `x1`, settling
/// at `t_settle`. Segment bounds `T·(i/8)^1.5` crowd the fast start.
#[must_use]
pub fn spring_segments(
    x0: f32,
    x1: f32,
    params: ScalarSpringParams,
    t_settle: f32,
) -> [CubicSeg; 8] {
    spring_curve(x0, 0.0, x1, params, t_settle).segs
}

/// [`spring_segments`] from a moving state `(x0, v0)`, with its end value.
#[must_use]
pub fn spring_curve(x0: f32, v0: f32, x1: f32, params: ScalarSpringParams, t_settle: f32) -> Curve {
    if ![x0, v0, x1, t_settle].iter().all(|v| v.is_finite()) || t_settle <= 0.0 {
        return Curve::hold(finite_or(x1, 0.0));
    }
    let bound = |i: usize| t_settle * (i as f32 / 8.0).powf(1.5);
    let state = |t: f32| {
        let (x, v) = spring_offset_at(x0 - x1, v0, t, params);
        (x1 + x, v)
    };
    let mut segs = [CubicSeg::default(); 8];
    for (i, seg) in segs.iter_mut().enumerate() {
        let (ta, tb) = (bound(i), bound(i + 1));
        let h = tb - ta;
        let (pa, va) = state(ta);
        let (pb, vb) = state(tb);
        let slope = (pb - pa) / h;
        *seg = CubicSeg {
            begin: ta,
            c0: pa,
            c1: va,
            c2: (3.0 * slope - 2.0 * va - vb) / h,
            c3: (va + vb - 2.0 * slope) / (h * h),
        };
    }
    Curve {
        segs,
        len: 8,
        end: t_settle,
        value: x1,
    }
}

/// One spring channel (DIPs, scale or progress). Native flights are sampled
/// in closed form while the compositor plays [`MotionChannel::curve`]; stepped
/// channels advance once per frame with [`MotionChannel::step`]. Retargeting
/// keeps position and velocity, so overlapping changes never jump.
#[derive(Clone, Copy, Debug)]
pub struct MotionChannel {
    pub value: f32,
    pub vel: f32,
    pub target: f32,
    pub params: ScalarSpringParams,
    pub active: bool,
    /// Start of the current native flight, for closed-form sampling.
    origin: Option<(Instant, f32, f32)>,
    settle: f32,
}

impl MotionChannel {
    #[must_use]
    pub fn new(value: f32, params: ScalarSpringParams) -> Self {
        let value = finite_or(value, 0.0);
        Self {
            value,
            vel: 0.0,
            target: value,
            params,
            active: false,
            origin: None,
            settle: 0.0,
        }
    }

    /// Retargets a native flight from the state at `now`; snaps when motion is
    /// off (reduced motion) or the input is invalid.
    pub fn set_target(&mut self, target: f32, now: Instant, enabled: bool) {
        self.set_target_with(target, self.params, now, enabled);
    }

    /// [`MotionChannel::set_target`] with a new tuning: the current flight is
    /// sampled with the OLD tuning first, so a mid-flight direction change
    /// (a faster or slower preset taking over) keeps the exact position and
    /// velocity the compositor is playing and never snaps.
    pub fn set_target_with(
        &mut self,
        target: f32,
        params: ScalarSpringParams,
        now: Instant,
        enabled: bool,
    ) {
        self.sample(now);
        self.params = params;
        if !target.is_finite() || !params_valid(self.params) {
            let rest = if target.is_finite() {
                target
            } else {
                finite_or(self.value, 0.0)
            };
            self.target = rest;
            self.snap();
            return;
        }
        self.target = target.clamp(self.params.min_bound, self.params.max_bound);
        if !enabled {
            self.snap();
            return;
        }
        self.settle = settle_secs(self.value, self.vel, self.target, self.params);
        if self.settle <= 0.0 {
            self.snap();
            return;
        }
        self.origin = Some((now, self.value, self.vel));
        self.active = true;
    }

    /// Retargets a stepped channel (one that follows the pointer every frame)
    /// without building a flight; snaps when motion is off (reduced motion),
    /// the input is invalid or the channel is already within its epsilons.
    pub fn aim(&mut self, target: f32, enabled: bool) {
        self.origin = None;
        if !target.is_finite() || !params_valid(self.params) {
            self.target = finite_or(self.value, 0.0);
            self.snap();
            return;
        }
        self.target = target.clamp(self.params.min_bound, self.params.max_bound);
        self.active = enabled
            && ((self.value - self.target).abs() > self.params.pos_eps
                || self.vel.abs() > self.params.vel_eps);
        if !self.active {
            self.snap();
        }
    }

    /// Jumps to a value without motion (e.g. the start of an open).
    pub fn jump(&mut self, value: f32) {
        self.target = finite_or(value, self.target);
        self.snap();
    }

    pub fn snap(&mut self) {
        self.value = finite_or(self.target, 0.0);
        self.target = self.value;
        self.vel = 0.0;
        self.active = false;
        self.origin = None;
    }

    /// CPU step: the closed-form spring. Returns `true` while moving.
    pub fn step(&mut self, dt: f32) -> bool {
        if !self.active {
            return false;
        }
        self.origin = None;
        self.active =
            step_scalar_spring(&mut self.value, &mut self.vel, self.target, dt, self.params);
        if !self.active || !self.value.is_finite() {
            self.snap();
        }
        self.active
    }

    /// Updates `value` and `vel` from the closed form at `now` (native path).
    pub fn sample(&mut self, now: Instant) {
        let Some((start, x0, v0)) = self.origin.filter(|_| self.active) else {
            return;
        };
        let t = now.saturating_duration_since(start).as_secs_f32();
        if t >= self.settle {
            self.snap();
            return;
        }
        let (x, v) = spring_offset_at(x0 - self.target, v0, t, self.params);
        self.value = (self.target + x).clamp(self.params.min_bound, self.params.max_bound);
        self.vel = v;
    }

    /// When the current native flight settles, if it is in flight.
    #[must_use]
    pub fn deadline(&self) -> Option<Instant> {
        self.origin
            .filter(|_| self.active)
            .map(|(start, _, _)| after(start, self.settle * 1000.0))
    }

    /// The compositor curve of the current flight, timed from `now`.
    #[must_use]
    pub fn curve(&self) -> Curve {
        if !self.active {
            return Curve::hold(self.value);
        }
        let settle = settle_secs(self.value, self.vel, self.target, self.params);
        spring_curve(self.value, self.vel, self.target, self.params, settle)
    }
}

/// A fixed group of channels stepped together. [`MotionSet::any_active`] is
/// the single gate of the frame producer: a settled set requests no frames.
#[derive(Clone, Copy, Debug)]
pub struct MotionSet<const N: usize> {
    pub channels: [MotionChannel; N],
}

impl<const N: usize> MotionSet<N> {
    #[must_use]
    pub const fn new(channels: [MotionChannel; N]) -> Self {
        Self { channels }
    }

    /// Whether any channel still moves.
    #[must_use]
    pub fn any_active(&self) -> bool {
        self.channels.iter().any(|channel| channel.active)
    }

    /// Steps every channel by `dt`; returns `true` while any still moves.
    pub fn step(&mut self, dt: f32) -> bool {
        let mut moving = false;
        for channel in &mut self.channels {
            moving |= channel.step(dt);
        }
        moving
    }

    /// Ends every flight at its target.
    pub fn snap_all(&mut self) {
        for channel in &mut self.channels {
            channel.snap();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRESETS: [MotionPreset; 6] = [
        MotionPreset::Snappy,
        MotionPreset::Fluid,
        MotionPreset::Gentle,
        MotionPreset::TactilePress,
        MotionPreset::DragFollow,
        MotionPreset::Lift,
    ];

    fn dips(preset: MotionPreset) -> ScalarSpringParams {
        preset.spring(-4096.0, 4096.0, 0.05, 0.5)
    }

    fn settle_frames(channel: &mut MotionChannel, dt: f32) -> usize {
        let mut frames = 0;
        while channel.step(dt) {
            frames += 1;
            assert!(frames < 10_000, "spring never settled");
        }
        frames
    }

    #[test]
    fn presets_match_the_motion_table() {
        assert_eq!(MotionPreset::Snappy.omega_zeta(), (30.0, 0.90));
        assert_eq!(MotionPreset::Fluid.omega_zeta(), (26.0, 0.86));
        assert_eq!(MotionPreset::Gentle.omega_zeta(), (16.0, 1.0));
        assert_eq!(MotionPreset::TactilePress.omega_zeta(), (32.0, 1.0));
        assert_eq!(MotionPreset::DragFollow.omega_zeta(), (48.0, 0.92));
        assert_eq!(MotionPreset::Lift.omega_zeta(), (30.0, 0.78));
        let params = MotionPreset::Fluid.spring(-1.0, 2.0, 0.25, 2.0);
        assert_eq!(
            (
                params.min_bound,
                params.max_bound,
                params.pos_eps,
                params.vel_eps
            ),
            (-1.0, 2.0, 0.25, 2.0)
        );
    }

    #[test]
    fn every_preset_settles_exactly_on_target() {
        for preset in PRESETS {
            for dt in [1.0 / 30.0, 1.0 / 60.0, 1.0 / 144.0] {
                let mut channel = MotionChannel::new(0.0, dips(preset));
                channel.aim(96.0, true);
                assert!(channel.active, "{preset:?} did not start");
                let frames = settle_frames(&mut channel, dt);
                assert!(frames as f32 * dt < 0.75, "{preset:?} too slow at {dt}");
                assert_eq!(channel.value, 96.0);
                assert_eq!(channel.vel, 0.0);
                assert!(!channel.active);
            }
        }
    }

    #[test]
    fn follow_settles_faster_than_fluid_and_gentle() {
        let secs = |preset| settle_secs(0.0, 0.0, 96.0, dips(preset));
        assert!(secs(MotionPreset::DragFollow) < secs(MotionPreset::Fluid));
        assert!(secs(MotionPreset::Fluid) < secs(MotionPreset::Gentle));
        assert!(secs(MotionPreset::DragFollow) < 0.3);
    }

    #[test]
    fn reduced_motion_jumps_without_a_flight() {
        let t0 = Instant::now();
        let mut native = MotionChannel::new(0.0, dips(MotionPreset::Fluid));
        native.set_target(40.0, t0, false);
        assert_eq!(
            (native.value, native.vel, native.active),
            (40.0, 0.0, false)
        );
        assert_eq!(native.deadline(), None);
        assert_eq!(native.curve(), Curve::hold(40.0));

        let mut stepped = MotionChannel::new(0.0, dips(MotionPreset::DragFollow));
        stepped.aim(-12.5, false);
        assert_eq!(
            (stepped.value, stepped.vel, stepped.active),
            (-12.5, 0.0, false)
        );
        assert!(!stepped.step(1.0 / 60.0));
    }

    #[test]
    fn aim_at_the_current_rest_starts_nothing() {
        let mut channel = MotionChannel::new(10.0, dips(MotionPreset::DragFollow));
        channel.aim(10.01, true);
        assert!(!channel.active);
        assert_eq!(channel.value, 10.01);
        channel.aim(f32::NAN, true);
        assert!(!channel.active);
        assert_eq!(channel.value, 10.01);
    }

    #[test]
    fn retarget_keeps_position_and_velocity() {
        let mut channel = MotionChannel::new(0.0, dips(MotionPreset::Fluid));
        channel.aim(100.0, true);
        for _ in 0..4 {
            channel.step(1.0 / 60.0);
        }
        let (value, vel) = (channel.value, channel.vel);
        assert!(vel > 0.0);
        channel.aim(-50.0, true);
        assert_eq!((channel.value, channel.vel), (value, vel));
        assert!(channel.active);
    }

    #[test]
    fn retarget_with_new_tuning_keeps_the_playing_state() {
        // A reveal flight (Fluid) interrupted mid-flight by a hide (Gentle):
        // the sampled state must come from the OLD tuning, and the new flight
        // must start exactly there with the new one.
        let t0 = Instant::now();
        let fluid = dips(MotionPreset::Fluid);
        let gentle = dips(MotionPreset::Gentle);
        let mut channel = MotionChannel::new(1.0, fluid);
        channel.set_target(0.0, t0, true);
        let mid = t0 + Duration::from_millis(60);
        channel.sample(mid);
        let (value, vel) = (channel.value, channel.vel);
        assert!(value > 0.0 && value < 1.0 && vel < 0.0);

        channel.set_target_with(1.0, gentle, mid, true);
        assert!(
            (channel.value - value).abs() < 1e-4 && (channel.vel - vel).abs() < 1e-4,
            "retarget must not jump: {} {} -> {} {}",
            value,
            vel,
            channel.value,
            channel.vel
        );
        // The new curve also starts on the sampled state (c0 = position,
        // c1 = velocity of the first segment), so the compositor never snaps.
        let curve = channel.curve();
        assert!((curve.segments()[0].c0 - value).abs() < 1e-4);
        assert!((curve.segments()[0].c1 - vel).abs() < 1e-3);
        assert_eq!(
            (channel.params.omega, channel.params.zeta),
            (gentle.omega, gentle.zeta)
        );
    }

    #[test]
    fn channel_step_is_bit_identical_to_the_raw_spring() {
        for preset in PRESETS {
            let params = dips(preset);
            let mut channel = MotionChannel::new(3.0, params);
            channel.aim(-77.0, true);
            let (mut value, mut vel) = (3.0_f32, 0.0_f32);
            for frame in 0..200 {
                let dt = if frame % 3 == 0 {
                    1.0 / 144.0
                } else {
                    1.0 / 60.0
                };
                let raw = step_scalar_spring(&mut value, &mut vel, -77.0, dt, params);
                assert_eq!(channel.step(dt), raw);
                assert_eq!(channel.value.to_bits(), value.to_bits());
                assert_eq!(channel.vel.to_bits(), vel.to_bits());
                if !raw {
                    break;
                }
            }
        }
    }

    #[test]
    fn closed_form_matches_the_stepped_spring() {
        let params = dips(MotionPreset::Fluid);
        let (mut value, mut vel) = (0.0_f32, 0.0_f32);
        for frame in 1..=6 {
            step_scalar_spring(&mut value, &mut vel, 64.0, 1.0 / 60.0, params);
            let (x, v) = spring_offset_at(-64.0, 0.0, frame as f32 / 60.0, params);
            assert!((64.0 + x - value).abs() < 1e-3);
            assert!((v - vel).abs() < 0.05);
        }
    }

    #[test]
    fn spring_curve_starts_at_the_state_and_ends_on_target() {
        let params = dips(MotionPreset::Fluid);
        let settle = settle_secs(8.0, 0.0, 0.0, params);
        let curve = spring_curve(8.0, 0.0, 0.0, params, settle);
        assert_eq!(curve.len, 8);
        assert!((curve.sample(0.0) - 8.0).abs() < 1e-5);
        assert_eq!(curve.sample(settle), 0.0);
        assert_eq!(spring_segments(8.0, 0.0, params, settle), curve.segs);
        assert_eq!(
            spring_curve(f32::NAN, 0.0, 3.0, params, 0.2),
            Curve::hold(3.0)
        );
        let delayed = Curve::hold(2.0).delayed(0.05);
        assert_eq!((delayed.len, delayed.end), (2, 0.05));
        assert_eq!(delayed.sample(0.0), 2.0);
    }

    #[test]
    fn snap_if_rest_rounds_only_at_rest() {
        assert_eq!(snap_if_rest(12.4, 0.0), 12.0);
        assert_eq!(snap_if_rest(12.6, 0.0), 13.0);
        assert_eq!(snap_if_rest(-3.5, 0.0), -4.0);
        assert_eq!(snap_if_rest(12.4, 0.3), 12.4);
        assert_eq!(snap_if_rest(12.4, -1e-6), 12.4);
        assert!(snap_if_rest(f32::NAN, 0.0).is_nan());
    }

    #[test]
    fn settled_set_reports_no_activity() {
        let mut set = MotionSet::new([
            MotionChannel::new(0.0, dips(MotionPreset::DragFollow)),
            MotionChannel::new(0.0, MotionPreset::Lift.spring(0.0, 1.0, 0.002, 0.02)),
        ]);
        assert!(!set.any_active());
        set.channels[0].aim(150.0, true);
        set.channels[1].aim(1.0, true);
        assert!(set.any_active());
        let mut frames = 0;
        while set.step(1.0 / 60.0) {
            frames += 1;
            assert!(frames < 600, "set never settled");
        }
        assert!(!set.any_active());
        assert_eq!(set.channels[0].value, 150.0);
        assert_eq!(set.channels[1].value, 1.0);
        assert!(!set.step(1.0 / 60.0), "a settled set requests no frames");

        set.channels[0].aim(0.0, true);
        set.snap_all();
        assert!(!set.any_active());
        assert_eq!(set.channels[0].value, 0.0);
    }

    #[test]
    fn native_flight_samples_to_rest_and_clears_its_deadline() {
        let t0 = Instant::now();
        let mut channel = MotionChannel::new(0.0, dips(MotionPreset::Fluid));
        channel.set_target(24.0, t0, true);
        let deadline = channel.deadline().expect("flight armed");
        channel.sample(t0 + Duration::from_millis(30));
        assert!(channel.active && channel.value > 0.0 && channel.value < 24.0);
        channel.sample(deadline + Duration::from_millis(1));
        assert!(!channel.active);
        assert_eq!(channel.value, 24.0);
        assert_eq!(channel.deadline(), None);
    }
}
