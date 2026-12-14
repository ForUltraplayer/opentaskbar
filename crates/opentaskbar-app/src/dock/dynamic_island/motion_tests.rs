//! Deterministic tests of the card motion state: pure math, injected instants,
//! no sleep, window or GPU.

use std::time::{Duration, Instant};

use super::*;

const RATES: [f32; 3] = [30.0, 60.0, 144.0];

/// `(name, params, from, to, settle budget at 60 Hz in ms)`.
fn channels() -> [(&'static str, ScalarSpringParams, f32, f32, f32); 7] {
    [
        ("CARD_OPEN", CARD_OPEN, OPEN_SLIDE_DIPS, 0.0, 217.0),
        (
            "CARD_OPEN_SCALE",
            CARD_OPEN_SCALE,
            OPEN_SCALE_FROM,
            1.0,
            217.0,
        ),
        ("CARD_HEIGHT", CARD_HEIGHT, 150.0, 256.0, 283.0),
        (
            "CONTENT_SETTLE",
            CONTENT_SETTLE,
            CONTENT_RISE_DIPS,
            0.0,
            200.0,
        ),
        ("TOGGLE_THUMB", TOGGLE_THUMB, 0.0, 16.0, 267.0),
        ("PILL_INDICATOR", PILL_INDICATOR, 0.0, 92.0, 300.0),
        ("HOVER_PLATE", HOVER_PLATE, 0.0, 44.0, 250.0),
    ]
}

fn at(t0: Instant, millis: f32) -> Instant {
    t0 + Duration::from_secs_f32(millis / 1000.0)
}

fn stepped(value: f32, target: f32, params: ScalarSpringParams, t0: Instant) -> SpringChannel {
    let mut spring = SpringChannel::new(value, params);
    spring.set_target(target, t0, true);
    spring
}

fn closed_form(x0: f32, x1: f32, params: ScalarSpringParams, t: f32) -> f32 {
    x1 + spring_offset_at(x0 - x1, 0.0, t, params).0
}

#[test]
fn every_channel_settles_within_budget() {
    let t0 = Instant::now();
    for (name, params, from, to, budget_ms) in channels() {
        for hz in RATES {
            let dt = 1.0 / hz;
            let mut spring = stepped(from, to, params, t0);
            let mut frames = 0u32;
            while spring.step(dt) {
                frames += 1;
                assert!(frames < 10_000, "{name} never settles at {hz} Hz");
            }
            frames += 1;
            let max_frames = (budget_ms * 1.1 / (dt * 1000.0)).ceil() as u32;
            assert!(
                frames <= max_frames,
                "{name} @ {hz} Hz: {frames} frames > {max_frames}"
            );
            assert_eq!(spring.value, to, "{name} @ {hz} Hz ends on target");
            assert_eq!(spring.vel, 0.0, "{name} @ {hz} Hz ends at rest");
            assert!(!spring.active);
        }
    }
}

#[test]
fn spring_is_frame_rate_independent() {
    let t0 = Instant::now();
    let horizon = 0.1;
    for (name, params, from, to, _) in channels() {
        let sample = |hz: f32| {
            let dt = 1.0 / hz;
            let mut spring = stepped(from, to, params, t0);
            let mut t = 0.0;
            while t + dt <= horizon + 1e-6 {
                spring.step(dt);
                t += dt;
            }
            if horizon - t > 1e-4 {
                spring.step(horizon - t);
            }
            spring.value
        };
        let delta = (to - from).abs();
        let diff = (sample(60.0) - sample(144.0)).abs();
        assert!(diff <= 1e-3 * delta, "{name}: {diff} > {}", 1e-3 * delta);
    }
}

#[test]
fn overshoot_stays_inside_spec() {
    let t0 = Instant::now();
    for (name, params, from, to, _) in channels() {
        let limit = match name {
            "CARD_HEIGHT" | "HOVER_PLATE" | "CONTENT_SETTLE" => 0.0,
            "CARD_OPEN" => 0.05,
            "TOGGLE_THUMB" => 0.7,
            "PILL_INDICATOR" => 1.1,
            _ => continue,
        };
        for hz in RATES {
            let mut spring = stepped(from, to, params, t0);
            let dir = (to - from).signum();
            let mut overshoot: f32 = 0.0;
            while spring.step(1.0 / hz) {
                overshoot = overshoot.max((spring.value - to) * dir);
            }
            assert!(
                overshoot <= limit,
                "{name} @ {hz} Hz overshoots {overshoot} > {limit}"
            );
        }
    }
}

#[test]
fn hermite_segments_track_closed_form() {
    for (name, params, from, to, _) in channels() {
        let settle = settle_secs(from, 0.0, to, params);
        assert!(settle > 0.0, "{name} moves");
        let segs = spring_segments(from, to, params, settle);
        let curve = spring_curve(from, 0.0, to, params, settle);
        assert_eq!(curve.segs, segs);
        assert_eq!(curve.value, to, "{name}: End value is the target");
        assert!((curve.end - settle).abs() < 1e-6);
        assert_eq!(segs[0].begin, 0.0);
        for pair in segs.windows(2) {
            assert!(pair[1].begin > pair[0].begin, "{name}: bounds increase");
        }
        let tolerance = 1.5e-3 * (to - from).abs() + 0.01;
        for (i, seg) in segs.iter().enumerate() {
            let end = segs.get(i + 1).map_or(settle, |next| next.begin);
            for k in 0..50 {
                let t = seg.begin + (end - seg.begin) * k as f32 / 49.0;
                let deviation = (seg.eval(t) - closed_form(from, to, params, t)).abs();
                assert!(
                    deviation <= tolerance,
                    "{name} seg {i} t={t}: {deviation} > {tolerance}"
                );
            }
        }
        assert_eq!(curve.sample(settle + 0.01), to);
    }
}

fn exercise_every_channel(motion: &mut CardMotionState, now: Instant) {
    motion.start_open(now);
    motion.start_height(150.0, 256.0, now);
    motion.start_content_switch(1.0, now);
    motion.toggle(0, true, 16.0, now);
    motion.toggle(1, true, 16.0, now);
    motion.select_pill(10.0, 40.0, now);
    motion.select_pill(102.0, 40.0, now);
    motion.set_plate(Some((10.0, 20.0, 80.0, 28.0)), now);
    motion.set_plate(Some((100.0, 20.0, 80.0, 28.0)), now);
    motion.set_press(true, now);
    motion.set_fill(0, 0.5, FILL_MS, now);
    motion.run_countdown_fill(1, 0.6, 540.0, now);
}

#[test]
fn disabled_motion_snaps_every_channel() {
    let t0 = Instant::now();
    let mut motion = CardMotionState::new(false);
    exercise_every_channel(&mut motion, t0);
    assert!(!motion.has_active_animations(t0));
    assert_eq!(motion.timer_request(t0, 16), TimerRequest::None);
    assert_eq!(motion.open[0].value, 0.0);
    assert_eq!(motion.open[1].value, 1.0);
    assert_eq!(motion.open_alpha.value(t0), 1.0);
    assert_eq!(motion.height.value, 256.0);
    assert_eq!(motion.content_in[0].value, 0.0);
    assert_eq!(motion.content_alpha[1].value(t0), 1.0);
    assert_eq!(motion.thumb[0].value, 16.0);
    assert_eq!(motion.track[1].value(t0), 1.0);
    assert_eq!((motion.pill[0].value, motion.pill[1].value), (102.0, 40.0));
    assert_eq!(motion.plate[0].value, 100.0);
    assert_eq!(motion.plate_alpha.value(t0), 1.0);
    assert_eq!(motion.press.value, PRESS_SCALE);
    assert_eq!(motion.fill[0].value(t0), 0.5);
    assert_eq!(motion.fill[1].value(t0), 0.6);
    motion.start_close(t0);
    assert_eq!(motion.pose(t0).alpha, 0.0);
    assert!(!motion.has_active_animations(t0));

    // Turning the gate off mid-flight snaps at once.
    let mut live = CardMotionState::new(true);
    exercise_every_channel(&mut live, t0);
    assert!(live.has_active_animations(t0));
    live.set_enabled(false);
    assert!(!live.has_active_animations(t0));
    assert_eq!(live.timer_request(t0, 16), TimerRequest::None);
    assert_eq!(live.height.value, 256.0);
}

/// A host that arms and disarms exactly as [`TimerRequest`] says.
#[derive(Default)]
struct TimerSink {
    armed: u32,
    disarmed: u32,
    live: bool,
}

impl TimerSink {
    fn apply(&mut self, request: TimerRequest) {
        match (self.live, request) {
            (false, TimerRequest::OneShot(_) | TimerRequest::Periodic(_)) => {
                self.armed += 1;
                self.live = true;
            }
            (true, TimerRequest::None) => {
                self.disarmed += 1;
                self.live = false;
            }
            _ => {}
        }
    }
}

#[test]
fn settled_state_disarms_timer() {
    let t0 = Instant::now();
    // Native: one settle timer for the open and the thumb together.
    let mut motion = CardMotionState::new(true);
    let mut sink = TimerSink::default();
    motion.start_open(t0);
    motion.toggle(0, true, 16.0, t0);
    let request = motion.timer_request(t0, 16);
    sink.apply(request);
    let settle_ms = [
        settle_secs(OPEN_SLIDE_DIPS, 0.0, 0.0, CARD_OPEN),
        settle_secs(OPEN_SCALE_FROM, 0.0, 1.0, CARD_OPEN_SCALE),
        settle_secs(0.0, 0.0, 16.0, TOGGLE_THUMB),
    ]
    .into_iter()
    .map(|s| s * 1000.0)
    .chain([OPEN_ALPHA_MS, TRACK_MS])
    .fold(0.0, f32::max);
    let TimerRequest::OneShot(one_shot) = request else {
        panic!("native path arms a one-shot timer: {request:?}");
    };
    assert!(
        one_shot.abs_diff(settle_ms.ceil() as u32 + 1) <= 1,
        "{one_shot} vs {settle_ms}"
    );
    let fire = at(t0, one_shot as f32);
    assert!(!motion.step(fire, 0.016));
    sink.apply(motion.timer_request(fire, 16));
    for i in 1..=10 {
        let later = at(fire, 16.0 * i as f32);
        motion.step(later, 0.016);
        sink.apply(motion.timer_request(later, 16));
        assert!(!motion.has_active_animations(later));
    }
    assert_eq!((sink.armed, sink.disarmed), (1, 1));
    assert_eq!(motion.pose(fire).alpha, 1.0);
    assert_eq!(motion.thumb[0].value, 16.0);

    // Stepped (glass host): a periodic timer, gone on the settling frame.
    let mut motion = CardMotionState::new(true);
    motion.set_driver(Driver::Stepped);
    let mut sink = TimerSink::default();
    motion.start_open(t0);
    motion.toggle(0, true, 16.0, t0);
    assert_eq!(motion.timer_request(t0, 16), TimerRequest::Periodic(16));
    sink.apply(motion.timer_request(t0, 16));
    let mut now = t0;
    for _ in 0..200 {
        now = at(now, 16.0);
        motion.step(now, 0.016);
        sink.apply(motion.timer_request(now, 16));
    }
    assert!(!motion.has_active_animations(now));
    assert_eq!((sink.armed, sink.disarmed), (1, 1));
}

#[test]
fn motion_state_is_copy() {
    const _: fn() = || {
        fn is_copy<T: Copy>() {}
        is_copy::<CardMotionState>();
        is_copy::<SpringChannel>();
        is_copy::<TweenChannel>();
        is_copy::<PoseCurves>();
    };
    let motion = CardMotionState::new(true);
    let copy = motion;
    assert_eq!(copy.enabled, motion.enabled);
}

#[test]
fn clock_keeps_legacy_profile() {
    assert_eq!(motion_profile("clock"), MotionProfile::Legacy);
    for id in [
        "awake",
        "battery",
        "brightness",
        "calendar",
        "clipboardhistory",
        "countdown",
        "crypto",
        "currency",
        "dayprogress",
        "weekprogress",
        "monthprogress",
        "yearprogress",
        "dev_datafast",
        "dev_dub",
    ] {
        assert_eq!(motion_profile(id), MotionProfile::PrG, "{id}");
    }
    for id in ["", "weather", "media", "custom:demo", "no-such-widget"] {
        assert_eq!(motion_profile(id), MotionProfile::Legacy, "{id}");
    }
}

#[test]
fn close_mid_open_is_continuous() {
    let t0 = Instant::now();
    for driver in [Driver::Native, Driver::Stepped] {
        let mut motion = CardMotionState::new(true);
        motion.set_driver(driver);
        motion.start_open(t0);
        let mid = at(t0, 108.0);
        if driver == Driver::Stepped {
            let mut now = t0;
            while now < mid {
                now = at(now, 12.0);
                motion.step(now, 0.012);
            }
        }
        let before = motion.pose(mid);
        assert!(before.slide > 0.0 && before.alpha < 1.0, "{before:?}");
        motion.start_close(mid);
        let after = motion.pose(mid);
        assert!((after.slide - before.slide).abs() <= 1e-6, "{driver:?}");
        assert!((after.scale - before.scale).abs() <= 1e-6, "{driver:?}");
        assert!((after.alpha - before.alpha).abs() <= 1e-6, "{driver:?}");
        let curves = motion.pose_curves(mid);
        assert!((curves.alpha.sample(0.0) - before.alpha).abs() <= 1e-6);
        assert!((curves.slide.sample(0.0) - before.slide).abs() <= 1e-6);
        let end = motion.pose(at(mid, CLOSE_MS));
        assert_eq!(
            (end.slide, end.scale, end.alpha),
            (OPEN_SLIDE_DIPS, CLOSE_SCALE_TO, 0.0)
        );
    }
}

#[test]
fn popup_height_only_grows_while_open() {
    let t0 = Instant::now();
    let mut motion = CardMotionState::new(true);
    motion.grow_only = true;
    motion.height.jump(256.0);
    assert_eq!(motion.start_height(256.0, 172.0, t0), HeightStart::Snapped);
    assert_eq!(motion.height.target, 256.0);
    assert!(!motion.has_active_animations(t0));

    let mut motion = CardMotionState::new(true);
    motion.grow_only = true;
    assert_eq!(motion.start_height(150.0, 256.0, t0), HeightStart::Started);
    assert!(motion.height.active && motion.height.target == 256.0);

    // During the open glide the new height waits for it to settle.
    let mut motion = CardMotionState::new(true);
    motion.grow_only = true;
    motion.start_open(t0);
    assert_eq!(motion.start_height(150.0, 256.0, t0), HeightStart::Pending);
    assert_eq!(motion.pending_height, Some(256.0));
    assert_eq!(motion.height.value, 150.0);
    let settled = at(t0, 400.0);
    motion.step(settled, 0.016);
    assert_eq!(motion.pending_height, None);
    assert!(motion.height.active && motion.height.target == 256.0);
    let done = at(settled, 1000.0);
    assert!(!motion.step(done, 0.016));
    assert_eq!(motion.height.value, 256.0);
}

#[test]
fn countdown_linear_fill_is_exact() {
    let t0 = Instant::now();
    let total = 900.0;
    let r0: f32 = 0.6;
    let mut motion = CardMotionState::new(true);
    motion.run_countdown_fill(0, r0, r0 * total, t0);
    let curve = motion.fill[0].curve(t0);
    assert_eq!(curve.len, 1, "one linear curve for the whole countdown");
    let pause = at(t0, 30_000.0);
    let expected = r0 - 30.0 / total;
    assert!((motion.fill[0].value(pause) - expected).abs() <= 1e-6);
    assert!((curve.sample(30.0) - expected).abs() <= 1e-5);
    motion.hold_fill(0, pause);
    assert!((motion.fill[0].value(pause) - expected).abs() <= 1e-6);
    assert!(!motion.has_active_animations(pause));
    assert_eq!(motion.timer_request(pause, 16), TimerRequest::None);
}

#[test]
fn non_finite_inputs_snap() {
    let t0 = Instant::now();
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let mut spring = SpringChannel::new(4.0, TOGGLE_THUMB);
        spring.set_target(bad, t0, true);
        assert!(spring.value.is_finite() && !spring.active);
        let mut spring = stepped(0.0, 16.0, TOGGLE_THUMB, t0);
        for _ in 0..200 {
            spring.step(bad);
            assert!(spring.value.is_finite() && spring.vel.is_finite());
        }
        assert!(!spring.active && spring.value == 16.0);

        let mut motion = CardMotionState::new(true);
        motion.select_pill(0.0, 40.0, t0);
        motion.select_pill(bad, bad, t0);
        motion.set_plate(Some((bad, bad, bad, bad)), t0);
        motion.set_fill(0, bad, FILL_MS, t0);
        motion.run_countdown_fill(1, bad, bad, t0);
        assert_eq!(motion.start_height(150.0, bad, t0), HeightStart::Snapped);
        motion.start_content_switch(bad, t0);
        motion.step(t0, bad);
        assert!(motion.pill.iter().all(|s| s.value.is_finite() && !s.active));
        assert!(motion.fill.iter().all(|f| f.value(t0).is_finite()));
        let late = at(t0, 2000.0);
        motion.step(late, bad);
        assert_eq!(motion.timer_request(late, 16), TimerRequest::None);
        assert!(
            spring_curve(bad, 0.0, 1.0, CARD_OPEN, 0.2)
                .segments()
                .iter()
                .all(|s| s.c0.is_finite())
        );
    }
}

#[test]
fn toggle_flip_mid_flight_reverses_smoothly() {
    let t0 = Instant::now();
    let dt = 1.0 / 60.0;
    let mut motion = CardMotionState::new(true);
    motion.set_driver(Driver::Stepped);
    motion.toggle(0, true, 16.0, t0);
    let mut now = t0;
    while motion.thumb[0].value < 8.0 {
        now = at(now, dt * 1000.0);
        motion.step(now, dt);
    }
    let (value, vel) = (motion.thumb[0].value, motion.thumb[0].vel);
    assert!(vel > 0.0);
    motion.toggle(0, false, 16.0, now);
    assert_eq!(motion.thumb[0].value, value, "no jump on the flip");
    assert_eq!(motion.thumb[0].vel, vel, "velocity carries over");
    let omega = TOGGLE_THUMB.omega;
    let eps = 0.5 * omega * omega * value * dt * dt + 1e-3;
    now = at(now, dt * 1000.0);
    motion.step(now, dt);
    let moved = (motion.thumb[0].value - value).abs();
    assert!(
        moved <= vel.abs() * dt + eps,
        "{moved} > {}",
        vel * dt + eps
    );
    while motion.step(now, dt) {
        now = at(now, dt * 1000.0);
    }
    assert_eq!(motion.thumb[0].value, 0.0);
}
