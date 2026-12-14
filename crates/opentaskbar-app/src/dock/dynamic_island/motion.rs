//! Zero-redraw motion state of the redesigned island cards.
//!
//! Every channel here is plain `Copy` data: springs and timed tweens that the
//! card hosts turn into DirectComposition property curves (offset, scale matrix,
//! opacity, clip). A motion frame never repaints a D2D surface and never
//! allocates; a data change still repaints at most once.
//!
//! The native path converts a spring into an 8-segment cubic Hermite curve
//! ([`spring_curve`]) that the compositor plays on its own clock, so the UI
//! thread only arms one settle timer. When the native path is unavailable (the
//! glass host is active), the same channels are stepped on the CPU with
//! [`step_scalar_spring`]. [`CardMotionState::timer_request`] is the single
//! source of the timer each host arms, and it reports `None` once settled.
//!
//! The Clock card and every card not listed in [`motion_profile`] stay on the
//! legacy path ([`MotionProfile::Legacy`]) with unchanged motion and pixels.

use std::time::{Duration, Instant};

use crate::dock::layout::{
    SPRING_PRESS_DOWN, SPRING_PRESS_RELEASE, ScalarSpringParams, step_scalar_spring,
};
use crate::widgets::registry;

/// Motion language of one card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MotionProfile {
    /// Redesigned cards: compositor-driven micro-animations.
    PrG,
    /// Clock and every other card: the existing motion, bit for bit.
    Legacy,
}

/// Motion profile of `widget_id`; unknown ids keep the legacy path.
#[must_use]
pub(crate) fn motion_profile(widget_id: &str) -> MotionProfile {
    match registry::canonical_widget_id(widget_id) {
        "awake" | "battery" | "brightness" | "calendar" | "clipboardhistory" | "countdown"
        | "crypto" | "currency" | "dayprogress" | "weekprogress" | "monthprogress"
        | "yearprogress" | "dev_datafast" | "dev_dub" => MotionProfile::PrG,
        _ => MotionProfile::Legacy,
    }
}

const fn dip_spring(omega: f32, zeta: f32, min_bound: f32, max_bound: f32) -> ScalarSpringParams {
    ScalarSpringParams {
        omega,
        zeta,
        min_bound,
        max_bound,
        pos_eps: 0.25,
        vel_eps: 2.0,
    }
}

/// Open glide, perpendicular to the dock edge (DIPs).
pub(crate) const CARD_OPEN: ScalarSpringParams = dip_spring(26.0, 0.86, -64.0, 64.0);
/// Edge-anchored open scale.
pub(crate) const CARD_OPEN_SCALE: ScalarSpringParams = ScalarSpringParams {
    omega: 26.0,
    zeta: 0.86,
    min_bound: 0.90,
    max_bound: 1.02,
    pos_eps: 0.0005,
    vel_eps: 0.005,
};
/// Card height morph; critically damped so the clip never passes the target.
pub(crate) const CARD_HEIGHT: ScalarSpringParams = dip_spring(36.0, 1.0, 0.0, 4096.0);
/// Vertical settle of incoming card content.
pub(crate) const CONTENT_SETTLE: ScalarSpringParams = dip_spring(28.0, 0.9, -64.0, 64.0);
/// Toggle thumb travel; the small overshoot reads as a click.
pub(crate) const TOGGLE_THUMB: ScalarSpringParams = dip_spring(30.0, 0.72, -8.0, 64.0);
/// Active pill indicator position and width.
pub(crate) const PILL_INDICATOR: ScalarSpringParams = dip_spring(32.0, 0.82, -4096.0, 4096.0);
/// Hover plate position and size.
pub(crate) const HOVER_PLATE: ScalarSpringParams = dip_spring(36.0, 1.0, -4096.0, 4096.0);

/// Open glide distance (DIPs).
pub(crate) const OPEN_SLIDE_DIPS: f32 = 8.0;
/// Open scale start.
pub(crate) const OPEN_SCALE_FROM: f32 = 0.96;
/// Close scale end.
pub(crate) const CLOSE_SCALE_TO: f32 = 0.97;
/// Open opacity duration: content reads while the position still settles.
pub(crate) const OPEN_ALPHA_MS: f32 = 140.0;
/// Close duration of every channel (the existing close curve).
pub(crate) const CLOSE_MS: f32 = 130.0;
/// Outgoing content fade.
pub(crate) const CONTENT_OUT_MS: f32 = 90.0;
/// Outgoing content horizontal drift (DIPs).
pub(crate) const CONTENT_OUT_SHIFT_DIPS: f32 = 4.0;
/// Incoming content fade and its delay.
pub(crate) const CONTENT_IN_MS: f32 = 160.0;
pub(crate) const CONTENT_IN_DELAY_MS: f32 = 40.0;
/// Incoming content rise (DIPs).
pub(crate) const CONTENT_RISE_DIPS: f32 = 6.0;
/// Incoming content horizontal hint in the navigation direction (DIPs).
pub(crate) const CONTENT_HINT_DIPS: f32 = 8.0;
/// Toggle track color crossfade (the shared hover duration).
pub(crate) const TRACK_MS: f32 = 120.0;
/// Hover plate fade in and out.
pub(crate) const PLATE_IN_MS: f32 = 120.0;
pub(crate) const PLATE_OUT_MS: f32 = 90.0;
/// Press plate opacity step.
pub(crate) const PRESS_ALPHA_MS: f32 = 60.0;
/// Press scale of a held primary button.
pub(crate) const PRESS_SCALE: f32 = 0.97;
/// Discrete progress changes (countdown, day progress) and the battery gauge.
pub(crate) const FILL_MS: f32 = 260.0;
pub(crate) const BATTERY_FILL_MS: f32 = 320.0;
/// Two toggles (Awake main and keep-display), two fills.
pub(crate) const TOGGLES: usize = 2;
pub(crate) const FILLS: usize = 2;

/// Upper bound of a simulated settle; a valid spring settles far earlier.
const MAX_SETTLE_SECS: f32 = 4.0;
/// Simulation step of [`settle_secs`].
const SETTLE_PROBE_DT: f32 = 1.0 / 480.0;

fn ms(duration: Duration) -> f32 {
    duration.as_secs_f32() * 1000.0
}

fn after(start: Instant, millis: f32) -> Instant {
    start + Duration::from_secs_f32((millis.max(0.0)) / 1000.0)
}

fn finite_or(value: f32, fallback: f32) -> f32 {
    if value.is_finite() { value } else { fallback }
}

/// Closed-form spring state `(offset, velocity)` `t` seconds after `(x0, v0)`,
/// as an offset from the goal; the same solution as [`step_scalar_spring`].
fn spring_offset_at(x0: f32, v0: f32, t: f32, params: ScalarSpringParams) -> (f32, f32) {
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
pub(crate) fn settle_secs(x0: f32, v0: f32, x1: f32, params: ScalarSpringParams) -> f32 {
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

/// One `AddCubic(begin, c0, c1, c2, c3)` segment: `c0 + c1·u + c2·u² + c3·u³`,
/// `u = t − begin` in seconds.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct CubicSeg {
    pub begin: f32,
    pub c0: f32,
    pub c1: f32,
    pub c2: f32,
    pub c3: f32,
}

impl CubicSeg {
    fn constant(begin: f32, value: f32) -> Self {
        Self {
            begin,
            c0: value,
            ..Self::default()
        }
    }

    #[must_use]
    pub(crate) fn eval(&self, t: f32) -> f32 {
        let u = t - self.begin;
        self.c0 + u * (self.c1 + u * (self.c2 + u * self.c3))
    }

    /// `a + b·self`: a linear map of the curve, still exact.
    #[must_use]
    pub(crate) fn affine(self, a: f32, b: f32) -> Self {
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
pub(crate) struct Curve {
    pub segs: [CubicSeg; 8],
    pub len: usize,
    pub end: f32,
    pub value: f32,
}

impl Curve {
    fn hold(value: f32) -> Self {
        Self {
            segs: [CubicSeg::constant(0.0, value); 8],
            len: 1,
            end: 0.0,
            value,
        }
    }

    #[must_use]
    pub(crate) fn segments(&self) -> &[CubicSeg] {
        &self.segs[..self.len.min(8)]
    }

    /// Value at `t` seconds, as the compositor plays it.
    #[must_use]
    pub(crate) fn sample(&self, t: f32) -> f32 {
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
    pub(crate) fn affine(mut self, a: f32, b: f32) -> Self {
        for seg in &mut self.segs {
            *seg = seg.affine(a, b);
        }
        self.value = a + b * self.value;
        self
    }

    /// Shifts the curve `delay` seconds later, holding its first value before.
    fn delayed(self, delay: f32) -> Self {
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
pub(crate) fn spring_segments(
    x0: f32,
    x1: f32,
    params: ScalarSpringParams,
    t_settle: f32,
) -> [CubicSeg; 8] {
    spring_curve(x0, 0.0, x1, params, t_settle).segs
}

/// [`spring_segments`] from a moving state `(x0, v0)`, with its end value.
#[must_use]
pub(crate) fn spring_curve(
    x0: f32,
    v0: f32,
    x1: f32,
    params: ScalarSpringParams,
    t_settle: f32,
) -> Curve {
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

/// Easing of a timed channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ease {
    OutCubic,
    InQuad,
    Linear,
}

impl Ease {
    #[must_use]
    pub(crate) fn apply(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Self::OutCubic => 1.0 - (1.0 - t).powi(3),
            Self::InQuad => t * t,
            Self::Linear => t,
        }
    }
}

/// A spring channel (DIPs, scale or progress), stepped on the CPU or sampled
/// in closed form while the compositor plays its curve.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SpringChannel {
    pub value: f32,
    pub vel: f32,
    pub target: f32,
    pub params: ScalarSpringParams,
    pub active: bool,
    /// Start of the current flight, for closed-form sampling.
    origin: Option<(Instant, f32, f32)>,
    settle: f32,
}

impl SpringChannel {
    #[must_use]
    pub(crate) fn new(value: f32, params: ScalarSpringParams) -> Self {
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

    /// Retargets from the state at `now`; snaps when motion is off or the input is invalid.
    pub(crate) fn set_target(&mut self, target: f32, now: Instant, enabled: bool) {
        self.sample(now);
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

    /// Jumps to a value without motion (e.g. the start of an open).
    pub(crate) fn jump(&mut self, value: f32) {
        self.target = finite_or(value, self.target);
        self.snap();
    }

    pub(crate) fn snap(&mut self) {
        self.value = finite_or(self.target, 0.0);
        self.target = self.value;
        self.vel = 0.0;
        self.active = false;
        self.origin = None;
    }

    /// CPU step: the existing closed-form spring. Returns `true` while moving.
    pub(crate) fn step(&mut self, dt: f32) -> bool {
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
    pub(crate) fn sample(&mut self, now: Instant) {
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

    /// When the current flight settles, if it is in flight.
    #[must_use]
    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.origin
            .filter(|_| self.active)
            .map(|(start, _, _)| after(start, self.settle * 1000.0))
    }

    /// The compositor curve of the current flight, timed from `now`.
    #[must_use]
    pub(crate) fn curve(&self) -> Curve {
        if !self.active {
            return Curve::hold(self.value);
        }
        let settle = settle_secs(self.value, self.vel, self.target, self.params);
        spring_curve(self.value, self.vel, self.target, self.params, settle)
    }
}

/// A timed channel: opacity, progress fill, close glide.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TweenChannel {
    pub from: f32,
    pub to: f32,
    pub start: Option<Instant>,
    pub delay_ms: f32,
    pub dur_ms: f32,
    pub ease: Ease,
}

impl TweenChannel {
    #[must_use]
    pub(crate) const fn at(value: f32) -> Self {
        Self {
            from: value,
            to: value,
            start: None,
            delay_ms: 0.0,
            dur_ms: 0.0,
            ease: Ease::Linear,
        }
    }

    /// Starts `from → to`; snaps when motion is off or the input is invalid.
    pub(crate) fn start(&mut self, from: f32, to: f32, dur_ms: f32, ease: Ease, now: Instant) {
        self.start_delayed(from, to, 0.0, dur_ms, ease, now);
    }

    pub(crate) fn start_delayed(
        &mut self,
        from: f32,
        to: f32,
        delay_ms: f32,
        dur_ms: f32,
        ease: Ease,
        now: Instant,
    ) {
        let to = finite_or(to, finite_or(from, self.to));
        let from = finite_or(from, to);
        *self = Self {
            from,
            to,
            start: None,
            delay_ms: finite_or(delay_ms, 0.0).max(0.0),
            dur_ms: finite_or(dur_ms, 0.0).max(0.0),
            ease,
        };
        if self.dur_ms > 0.0 && (to - from).abs() > f32::EPSILON {
            self.start = Some(now);
        }
    }

    #[must_use]
    pub(crate) fn value(&self, now: Instant) -> f32 {
        let Some(start) = self.start else {
            return self.to;
        };
        let elapsed = ms(now.saturating_duration_since(start)) - self.delay_ms;
        if elapsed <= 0.0 {
            return self.from;
        }
        let t = elapsed / self.dur_ms;
        if t >= 1.0 {
            return self.to;
        }
        self.from + (self.to - self.from) * self.ease.apply(t)
    }

    #[must_use]
    pub(crate) fn is_active(&self, now: Instant) -> bool {
        self.start
            .is_some_and(|start| ms(now.saturating_duration_since(start)) < self.total_ms())
    }

    fn total_ms(&self) -> f32 {
        self.delay_ms + self.dur_ms
    }

    #[must_use]
    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.start.map(|start| after(start, self.total_ms()))
    }

    /// Freezes the value at `now`.
    pub(crate) fn hold_at(&mut self, now: Instant) {
        *self = Self::at(self.value(now));
    }

    pub(crate) fn snap(&mut self) {
        *self = Self::at(self.to);
    }

    /// Ends the tween once its time is up.
    fn settle(&mut self, now: Instant) {
        if self.start.is_some() && !self.is_active(now) {
            self.snap();
        }
    }

    /// The compositor curve, timed from `now`: exact for every [`Ease`].
    #[must_use]
    pub(crate) fn curve(&self, now: Instant) -> Curve {
        let Some(start) = self.start.filter(|_| self.is_active(now)) else {
            return Curve::hold(self.to);
        };
        let elapsed = ms(now.saturating_duration_since(start));
        let delay = (self.delay_ms - elapsed).max(0.0) / 1000.0;
        let done = (elapsed - self.delay_ms).max(0.0) / self.dur_ms;
        let d = self.dur_ms / 1000.0;
        let delta = self.to - self.from;
        // Full-span polynomial in s = time since the tween began, then shifted.
        let (c0, c1, c2, c3) = match self.ease {
            Ease::Linear => (self.from, delta / d, 0.0, 0.0),
            Ease::InQuad => (self.from, 0.0, delta / (d * d), 0.0),
            Ease::OutCubic => (
                self.from,
                3.0 * delta / d,
                -3.0 * delta / (d * d),
                delta / (d * d * d),
            ),
        };
        let s = done * d;
        let seg = CubicSeg {
            begin: 0.0,
            c0: c0 + s * (c1 + s * (c2 + s * c3)),
            c1: c1 + s * (2.0 * c2 + 3.0 * s * c3),
            c2: c2 + 3.0 * s * c3,
            c3,
        };
        let mut segs = [CubicSeg::default(); 8];
        segs[0] = seg;
        Curve {
            segs,
            len: 1,
            end: d - s,
            value: self.to,
        }
        .delayed(delay)
    }
}

/// Who plays the curves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Driver {
    /// The compositor; the host arms one settle timer.
    Native,
    /// The UI thread steps the channels (glass host active).
    Stepped,
}

/// The timer a host must have armed after a motion call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TimerRequest {
    None,
    OneShot(u32),
    Periodic(u32),
}

/// What [`CardMotionState::start_height`] did with a new height.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HeightStart {
    /// Applied at once (motion off, or a popup asked to shrink).
    Snapped,
    /// Waits until the open glide settles.
    Pending,
    /// The morph runs.
    Started,
}

/// Root pose of the card popup.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CardPose {
    /// Distance from the resting position, away from the dock (DIPs).
    pub slide: f32,
    /// Edge-anchored scale.
    pub scale: f32,
    pub alpha: f32,
}

/// Root pose curves of an open or close, for one compositor commit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PoseCurves {
    pub slide: Curve,
    pub scale: Curve,
    pub alpha: Curve,
}

/// A hover or press plate rectangle `(x, y, w, h)` in DIPs.
pub(crate) type PlateRect = (f32, f32, f32, f32);

/// Plate curves for one commit: rectangle (DIPs), opacity and press wash.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PlateCurves {
    pub rect: [Curve; 4],
    pub alpha: Curve,
    pub press: Curve,
}

/// All motion of one card. `Copy`: heap ownership is impossible by type.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CardMotionState {
    /// Open glide `[slide, scale]`.
    pub open: [SpringChannel; 2],
    pub open_alpha: TweenChannel,
    /// Close glide `[slide, scale, alpha]`, when closing.
    pub close: Option<[TweenChannel; 3]>,
    pub height: SpringChannel,
    pub pending_height: Option<f32>,
    /// Popup cards only grow while open.
    pub grow_only: bool,
    /// Incoming content `[rise, hint]` and `[outgoing, incoming]` opacity.
    pub content_in: [SpringChannel; 2],
    pub content_alpha: [TweenChannel; 2],
    pub content_out_x: TweenChannel,
    /// Toggle thumbs (travel DIPs) and their track-on opacity.
    pub thumb: [SpringChannel; TOGGLES],
    pub track: [TweenChannel; TOGGLES],
    /// Active pill `[x, w]`.
    pub pill: [SpringChannel; 2],
    pub pill_shown: bool,
    /// Hover plate `[x, y, w, h]` and opacity.
    pub plate: [SpringChannel; 4],
    pub plate_alpha: TweenChannel,
    pub press: SpringChannel,
    pub press_alpha: TweenChannel,
    pub fill: [TweenChannel; FILLS],
    pub driver: Driver,
    pub enabled: bool,
}

impl CardMotionState {
    /// A settled card; `enabled` is the app animation gate (`animations_effective()`).
    #[must_use]
    pub(crate) fn new(enabled: bool) -> Self {
        Self {
            open: [
                SpringChannel::new(0.0, CARD_OPEN),
                SpringChannel::new(1.0, CARD_OPEN_SCALE),
            ],
            open_alpha: TweenChannel::at(1.0),
            close: None,
            height: SpringChannel::new(0.0, CARD_HEIGHT),
            pending_height: None,
            grow_only: false,
            content_in: [
                SpringChannel::new(0.0, CONTENT_SETTLE),
                SpringChannel::new(0.0, CONTENT_SETTLE),
            ],
            content_alpha: [TweenChannel::at(0.0), TweenChannel::at(1.0)],
            content_out_x: TweenChannel::at(0.0),
            thumb: [SpringChannel::new(0.0, TOGGLE_THUMB); TOGGLES],
            track: [TweenChannel::at(0.0); TOGGLES],
            pill: [
                SpringChannel::new(0.0, PILL_INDICATOR),
                SpringChannel::new(0.0, PILL_INDICATOR),
            ],
            pill_shown: false,
            plate: [SpringChannel::new(0.0, HOVER_PLATE); 4],
            plate_alpha: TweenChannel::at(0.0),
            press: SpringChannel::new(1.0, SPRING_PRESS_RELEASE),
            press_alpha: TweenChannel::at(0.0),
            fill: [TweenChannel::at(0.0); FILLS],
            driver: Driver::Native,
            enabled,
        }
    }

    /// Applies the animation gate; turning it off snaps every channel.
    pub(crate) fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        if !enabled {
            self.snap_all();
        }
    }

    pub(crate) fn set_driver(&mut self, driver: Driver) {
        self.driver = driver;
    }

    fn springs_mut(&mut self) -> impl Iterator<Item = &mut SpringChannel> {
        self.open
            .iter_mut()
            .chain(std::iter::once(&mut self.height))
            .chain(self.content_in.iter_mut())
            .chain(self.thumb.iter_mut())
            .chain(self.pill.iter_mut())
            .chain(self.plate.iter_mut())
            .chain(std::iter::once(&mut self.press))
    }

    fn springs(&self) -> impl Iterator<Item = &SpringChannel> {
        self.open
            .iter()
            .chain(std::iter::once(&self.height))
            .chain(self.content_in.iter())
            .chain(self.thumb.iter())
            .chain(self.pill.iter())
            .chain(self.plate.iter())
            .chain(std::iter::once(&self.press))
    }

    fn tweens_mut(&mut self) -> impl Iterator<Item = &mut TweenChannel> {
        std::iter::once(&mut self.open_alpha)
            .chain(self.close.iter_mut().flatten())
            .chain(self.content_alpha.iter_mut())
            .chain(std::iter::once(&mut self.content_out_x))
            .chain(self.track.iter_mut())
            .chain(std::iter::once(&mut self.plate_alpha))
            .chain(std::iter::once(&mut self.press_alpha))
            .chain(self.fill.iter_mut())
    }

    fn tweens(&self) -> impl Iterator<Item = &TweenChannel> {
        std::iter::once(&self.open_alpha)
            .chain(self.close.iter().flatten())
            .chain(self.content_alpha.iter())
            .chain(std::iter::once(&self.content_out_x))
            .chain(self.track.iter())
            .chain(std::iter::once(&self.plate_alpha))
            .chain(std::iter::once(&self.press_alpha))
            .chain(self.fill.iter())
    }

    /// `true` while any channel still moves at `now`.
    #[must_use]
    pub(crate) fn has_active_animations(&self, now: Instant) -> bool {
        self.springs().any(|s| s.active)
            || self.tweens().any(|t| t.is_active(now))
            || self.pending_height.is_some()
    }

    /// Latest end of every running channel.
    #[must_use]
    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.springs()
            .filter_map(SpringChannel::deadline)
            .chain(self.tweens().filter_map(TweenChannel::deadline))
            .max()
    }

    /// The single timer the host keeps armed: `None` once settled.
    #[must_use]
    pub(crate) fn timer_request(&self, now: Instant, stepped_interval_ms: u32) -> TimerRequest {
        if !self.has_active_animations(now) {
            return TimerRequest::None;
        }
        match self.driver {
            Driver::Stepped => TimerRequest::Periodic(stepped_interval_ms.max(1)),
            Driver::Native => {
                let left = self
                    .deadline()
                    .map_or(0.0, |end| ms(end.saturating_duration_since(now)));
                TimerRequest::OneShot(left.ceil() as u32 + 1)
            }
        }
    }

    /// Puts every channel on its target, with no curve and no timer.
    pub(crate) fn snap_all(&mut self) {
        for spring in self.springs_mut() {
            spring.snap();
        }
        for tween in self.tweens_mut() {
            tween.snap();
        }
        if let Some(height) = self.pending_height.take() {
            self.height.jump(height);
        }
    }

    /// Advances every channel to `now`: CPU springs step by `dt`, curves played by
    /// the compositor are sampled in closed form. Returns `true` while moving.
    pub(crate) fn step(&mut self, now: Instant, dt: f32) -> bool {
        let stepped = self.driver == Driver::Stepped;
        for spring in self.springs_mut() {
            if stepped {
                spring.step(dt);
            } else {
                spring.sample(now);
            }
        }
        for tween in self.tweens_mut() {
            tween.settle(now);
        }
        if let Some(height) = self.pending_height
            && !self.opening(now)
        {
            self.pending_height = None;
            self.height.set_target(height, now, self.enabled);
        }
        self.has_active_animations(now)
    }

    // ---- open / close ------------------------------------------------------

    /// `true` while the open glide still runs.
    #[must_use]
    pub(crate) fn opening(&self, now: Instant) -> bool {
        self.close.is_none()
            && (self.open.iter().any(|s| s.active) || self.open_alpha.is_active(now))
    }

    #[must_use]
    pub(crate) fn closing(&self) -> bool {
        self.close.is_some()
    }

    /// Starts the open glide from 8 DIPs out, scale 0.96 and alpha 0.
    pub(crate) fn start_open(&mut self, now: Instant) {
        self.close = None;
        self.open[0].jump(OPEN_SLIDE_DIPS);
        self.open[1].jump(OPEN_SCALE_FROM);
        self.open[0].set_target(0.0, now, self.enabled);
        self.open[1].set_target(1.0, now, self.enabled);
        self.open_alpha
            .start(0.0, 1.0, OPEN_ALPHA_MS, Ease::OutCubic, now);
        if !self.enabled {
            self.open_alpha.snap();
        }
    }

    /// Starts the close from the pose sampled at `now`: no jump mid-open.
    pub(crate) fn start_close(&mut self, now: Instant) {
        let from = self.pose(now);
        for spring in &mut self.open {
            spring.sample(now);
            spring.target = spring.value;
            spring.snap();
        }
        self.open_alpha.hold_at(now);
        let mut close = [TweenChannel::at(0.0); 3];
        close[0].start(from.slide, OPEN_SLIDE_DIPS, CLOSE_MS, Ease::InQuad, now);
        close[1].start(from.scale, CLOSE_SCALE_TO, CLOSE_MS, Ease::InQuad, now);
        close[2].start(from.alpha, 0.0, CLOSE_MS, Ease::InQuad, now);
        if !self.enabled {
            for tween in &mut close {
                tween.snap();
            }
        }
        self.close = Some(close);
    }

    /// Root pose at `now`.
    #[must_use]
    pub(crate) fn pose(&self, now: Instant) -> CardPose {
        if let Some([slide, scale, alpha]) = self.close {
            return CardPose {
                slide: slide.value(now),
                scale: scale.value(now),
                alpha: alpha.value(now),
            };
        }
        let mut open = self.open;
        for spring in &mut open {
            if self.driver == Driver::Native {
                spring.sample(now);
            }
        }
        CardPose {
            slide: open[0].value,
            scale: open[1].value,
            alpha: self.open_alpha.value(now),
        }
    }

    /// Compositor curves of the current open or close, timed from `now`.
    #[must_use]
    pub(crate) fn pose_curves(&self, now: Instant) -> PoseCurves {
        if let Some([slide, scale, alpha]) = self.close {
            return PoseCurves {
                slide: slide.curve(now),
                scale: scale.curve(now),
                alpha: alpha.curve(now),
            };
        }
        let mut open = self.open;
        for spring in &mut open {
            spring.sample(now);
        }
        PoseCurves {
            slide: open[0].curve(),
            scale: open[1].curve(),
            alpha: self.open_alpha.curve(now),
        }
    }

    /// Static plate frame at `now`: rectangle, opacity and press wash.
    #[must_use]
    pub(crate) fn plate_frame(&self, now: Instant) -> (PlateRect, f32, f32) {
        let mut plate = self.plate;
        for spring in &mut plate {
            if self.driver == Driver::Native {
                spring.sample(now);
            }
        }
        (
            (
                plate[0].value,
                plate[1].value,
                plate[2].value,
                plate[3].value,
            ),
            self.plate_alpha.value(now),
            self.press_alpha.value(now),
        )
    }

    /// Plate curves timed from `now`.
    #[must_use]
    pub(crate) fn plate_curves(&self, now: Instant) -> PlateCurves {
        let mut plate = self.plate;
        for spring in &mut plate {
            spring.sample(now);
        }
        PlateCurves {
            rect: plate.map(|spring| spring.curve()),
            alpha: self.plate_alpha.curve(now),
            press: self.press_alpha.curve(now),
        }
    }

    /// Height curve (DIPs) timed from `now`.
    #[must_use]
    pub(crate) fn height_curve(&self, now: Instant) -> Curve {
        let mut height = self.height;
        height.sample(now);
        height.curve()
    }

    // ---- height ------------------------------------------------------------

    /// Morphs the card height `h0 → h1`. A popup ignores shrinking while open; a
    /// change during the open glide waits for it to settle.
    pub(crate) fn start_height(&mut self, h0: f32, h1: f32, now: Instant) -> HeightStart {
        if !h1.is_finite() {
            return HeightStart::Snapped;
        }
        if self.grow_only && h1 < h0 {
            return HeightStart::Snapped;
        }
        if !self.enabled || !h0.is_finite() {
            self.pending_height = None;
            self.height.jump(h1);
            return HeightStart::Snapped;
        }
        if self.opening(now) {
            if !self.height.active {
                self.height.jump(h0);
            }
            self.pending_height = Some(h1);
            return HeightStart::Pending;
        }
        if !self.height.active {
            self.height.jump(h0);
        }
        self.height.set_target(h1, now, true);
        if self.height.active {
            HeightStart::Started
        } else {
            HeightStart::Snapped
        }
    }

    // ---- content switch ----------------------------------------------------

    /// Crossfades to new content; `dir` is the navigation direction (−1, 0, 1).
    pub(crate) fn start_content_switch(&mut self, dir: f32, now: Instant) {
        let dir = finite_or(dir, 0.0).signum();
        self.content_alpha[0].start(1.0, 0.0, CONTENT_OUT_MS, Ease::Linear, now);
        self.content_out_x.start(
            0.0,
            -dir * CONTENT_OUT_SHIFT_DIPS,
            CONTENT_OUT_MS,
            Ease::Linear,
            now,
        );
        self.content_alpha[1].start_delayed(
            0.0,
            1.0,
            CONTENT_IN_DELAY_MS,
            CONTENT_IN_MS,
            Ease::OutCubic,
            now,
        );
        self.content_in[0].jump(CONTENT_RISE_DIPS);
        self.content_in[1].jump(dir * CONTENT_HINT_DIPS);
        self.content_in[0].set_target(0.0, now, self.enabled);
        self.content_in[1].set_target(0.0, now, self.enabled);
        if !self.enabled {
            self.content_alpha[0].snap();
            self.content_alpha[1].snap();
            self.content_out_x.snap();
        }
    }

    // ---- controls ----------------------------------------------------------

    /// Glides toggle `idx` to on/off; `travel` is the thumb travel (DIPs).
    pub(crate) fn toggle(&mut self, idx: usize, on: bool, travel: f32, now: Instant) {
        let (Some(thumb), Some(track)) = (self.thumb.get_mut(idx), self.track.get_mut(idx)) else {
            return;
        };
        let target = if on { travel } else { 0.0 };
        thumb.set_target(target, now, self.enabled);
        let from = track.value(now);
        track.start(from, f32::from(u8::from(on)), TRACK_MS, Ease::OutCubic, now);
        if !self.enabled {
            track.snap();
        }
    }

    /// Places toggle `idx` without motion (first paint, data refresh).
    pub(crate) fn set_toggle(&mut self, idx: usize, on: bool, travel: f32) {
        if let (Some(thumb), Some(track)) = (self.thumb.get_mut(idx), self.track.get_mut(idx)) {
            thumb.jump(if on { travel } else { 0.0 });
            *track = TweenChannel::at(f32::from(u8::from(on)));
        }
    }

    /// Slides the active pill indicator to `(x, w)`; appears in place the first time.
    pub(crate) fn select_pill(&mut self, x: f32, w: f32, now: Instant) {
        if !self.pill_shown {
            self.pill[0].jump(x);
            self.pill[1].jump(w);
            self.pill_shown = true;
            return;
        }
        self.pill[0].set_target(x, now, self.enabled);
        self.pill[1].set_target(w, now, self.enabled);
    }

    /// Moves the hover plate to `rect`, or fades it out. A hidden plate appears in
    /// place; a visible one glides to the new target.
    pub(crate) fn set_plate(&mut self, rect: Option<PlateRect>, now: Instant) {
        let alpha = self.plate_alpha.value(now);
        if let Some((x, y, w, h)) = rect {
            let visible = alpha > 0.001 || self.plate_alpha.is_active(now);
            for (spring, value) in self.plate.iter_mut().zip([x, y, w, h]) {
                if visible {
                    spring.set_target(value, now, self.enabled);
                } else {
                    spring.jump(value);
                }
            }
            if self.plate_alpha.to < 1.0 {
                self.plate_alpha
                    .start(alpha, 1.0, PLATE_IN_MS, Ease::OutCubic, now);
            }
        } else {
            if self.plate_alpha.to > 0.0 {
                self.plate_alpha
                    .start(alpha, 0.0, PLATE_OUT_MS, Ease::OutCubic, now);
            }
            self.set_plate_press(false, now);
        }
        if !self.enabled {
            for spring in &mut self.plate {
                spring.snap();
            }
            self.plate_alpha.snap();
        }
    }

    /// Press-plate opacity only, for hosts that do not bind the press scale spring.
    pub(crate) fn set_plate_press(&mut self, down: bool, now: Instant) {
        let from = self.press_alpha.value(now);
        let to = if down { 1.0 } else { 0.0 };
        if (self.press_alpha.to - to).abs() > f32::EPSILON {
            self.press_alpha
                .start(from, to, PRESS_ALPHA_MS, Ease::OutCubic, now);
        }
        if !self.enabled {
            self.press_alpha.snap();
        }
    }

    /// Press scale and press-plate opacity of the hovered control.
    pub(crate) fn set_press(&mut self, down: bool, now: Instant) {
        self.press.params = if down {
            SPRING_PRESS_DOWN
        } else {
            SPRING_PRESS_RELEASE
        };
        self.press
            .set_target(if down { PRESS_SCALE } else { 1.0 }, now, self.enabled);
        self.set_plate_press(down, now);
    }

    /// Eases fill `idx` to `ratio` (a value channel: no spring, no overshoot).
    pub(crate) fn set_fill(&mut self, idx: usize, ratio: f32, dur_ms: f32, now: Instant) {
        let enabled = self.enabled;
        let Some(fill) = self.fill.get_mut(idx) else {
            return;
        };
        let ratio = finite_or(ratio, fill.to).clamp(0.0, 1.0);
        if (fill.to - ratio).abs() <= f32::EPSILON {
            return;
        }
        let from = fill.value(now);
        fill.start(from, ratio, dur_ms, Ease::OutCubic, now);
        if !enabled {
            fill.snap();
        }
    }

    /// Runs fill `idx` linearly from `ratio` to empty over `remaining_secs`: one
    /// curve for the whole countdown, no per-second tick.
    pub(crate) fn run_countdown_fill(
        &mut self,
        idx: usize,
        ratio: f32,
        remaining_secs: f32,
        now: Instant,
    ) {
        let enabled = self.enabled;
        let Some(fill) = self.fill.get_mut(idx) else {
            return;
        };
        let ratio = finite_or(ratio, 0.0).clamp(0.0, 1.0);
        fill.start(
            ratio,
            0.0,
            finite_or(remaining_secs, 0.0).max(0.0) * 1000.0,
            Ease::Linear,
            now,
        );
        if !enabled {
            *fill = TweenChannel::at(ratio);
        }
    }

    /// Freezes fill `idx` at its exact value (pause, reset).
    pub(crate) fn hold_fill(&mut self, idx: usize, now: Instant) {
        if let Some(fill) = self.fill.get_mut(idx) {
            fill.hold_at(now);
        }
    }
}

#[cfg(test)]
#[path = "motion_tests.rs"]
mod tests;
