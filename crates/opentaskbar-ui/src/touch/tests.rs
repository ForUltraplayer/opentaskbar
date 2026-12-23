//! Behaviour tests for the pure [`super::TouchRecognizer`] state machine.
//!
//! Every test injects its own clock (`base + Duration`), so timing boundaries
//! are exact and no sleeps are involved.

use super::{
    FLICK_MIN_VELOCITY, LONG_PRESS, TAP_SLOP_DIPS, TouchEvent, TouchGesture, TouchRecognizer,
};
use std::time::{Duration, Instant};

fn at(base: Instant, millis: u64) -> Instant {
    base + Duration::from_millis(millis)
}

fn approx_eq(actual: f32, expected: f32) -> bool {
    (actual - expected).abs() <= 0.001
}

// ---------------------------------------------------------------------------
// Single contact: tap / long-press / drag.
// ---------------------------------------------------------------------------

#[test]
fn quick_still_lift_is_a_tap() {
    let base = Instant::now();
    let mut recognizer = TouchRecognizer::default();
    assert_eq!(
        recognizer.feed(
            TouchEvent::Down {
                id: 1,
                x: 20.0,
                y: 40.0
            },
            base
        ),
        None
    );
    assert_eq!(
        recognizer.feed(TouchEvent::Up { id: 1 }, at(base, 120)),
        Some(TouchGesture::Tap { x: 20.0, y: 40.0 })
    );
}

#[test]
fn still_hold_past_long_press_is_a_long_press() {
    let base = Instant::now();
    let mut recognizer = TouchRecognizer::default();
    recognizer.feed(
        TouchEvent::Down {
            id: 1,
            x: 5.0,
            y: 7.0,
        },
        base,
    );
    assert_eq!(
        recognizer.feed(
            TouchEvent::Up { id: 1 },
            at(base, LONG_PRESS.as_millis() as u64)
        ),
        Some(TouchGesture::LongPress { x: 5.0, y: 7.0 })
    );
}

#[test]
fn hold_just_under_long_press_is_a_tap() {
    let base = Instant::now();
    let mut recognizer = TouchRecognizer::default();
    recognizer.feed(
        TouchEvent::Down {
            id: 1,
            x: 0.0,
            y: 0.0,
        },
        base,
    );
    assert_eq!(
        recognizer.feed(
            TouchEvent::Up { id: 1 },
            at(base, LONG_PRESS.as_millis() as u64 - 1)
        ),
        Some(TouchGesture::Tap { x: 0.0, y: 0.0 })
    );
}

#[test]
fn movement_past_slop_becomes_a_drag() {
    let base = Instant::now();
    let mut recognizer = TouchRecognizer::default();
    recognizer.feed(
        TouchEvent::Down {
            id: 1,
            x: 0.0,
            y: 0.0,
        },
        base,
    );
    assert_eq!(
        recognizer.feed(
            TouchEvent::Move {
                id: 1,
                x: 30.0,
                y: 0.0
            },
            at(base, 50)
        ),
        Some(TouchGesture::DragBegan { x: 30.0, y: 0.0 })
    );
    assert_eq!(
        recognizer.feed(
            TouchEvent::Move {
                id: 1,
                x: 60.0,
                y: 0.0
            },
            at(base, 90)
        ),
        Some(TouchGesture::DragMoved { x: 60.0, y: 0.0 })
    );
    assert_eq!(
        recognizer.feed(TouchEvent::Up { id: 1 }, at(base, 200)),
        Some(TouchGesture::DragEnded { x: 60.0, y: 0.0 })
    );
}

#[test]
fn movement_exactly_at_slop_stays_a_tap() {
    let base = Instant::now();
    let mut recognizer = TouchRecognizer::default();
    recognizer.feed(
        TouchEvent::Down {
            id: 1,
            x: 0.0,
            y: 0.0,
        },
        base,
    );
    // Exactly TAP_SLOP_DIPS away: still a tap (the slop is exclusive).
    assert_eq!(
        recognizer.feed(
            TouchEvent::Move {
                id: 1,
                x: TAP_SLOP_DIPS,
                y: 0.0
            },
            at(base, 30)
        ),
        None
    );
    assert_eq!(
        recognizer.feed(TouchEvent::Up { id: 1 }, at(base, 100)),
        Some(TouchGesture::Tap {
            x: TAP_SLOP_DIPS,
            y: 0.0
        })
    );
}

#[test]
fn movement_just_past_slop_starts_a_drag() {
    let base = Instant::now();
    let mut recognizer = TouchRecognizer::default();
    recognizer.feed(
        TouchEvent::Down {
            id: 1,
            x: 0.0,
            y: 0.0,
        },
        base,
    );
    assert_eq!(
        recognizer.feed(
            TouchEvent::Move {
                id: 1,
                x: TAP_SLOP_DIPS + 0.5,
                y: 0.0
            },
            at(base, 30)
        ),
        Some(TouchGesture::DragBegan {
            x: TAP_SLOP_DIPS + 0.5,
            y: 0.0
        })
    );
}

#[test]
fn small_wiggle_within_slop_never_starts_a_drag() {
    let base = Instant::now();
    let mut recognizer = TouchRecognizer::default();
    recognizer.feed(
        TouchEvent::Down {
            id: 1,
            x: 0.0,
            y: 0.0,
        },
        base,
    );
    for step in [3.0, -4.0, 5.0, -2.0] {
        assert_eq!(
            recognizer.feed(
                TouchEvent::Move {
                    id: 1,
                    x: step,
                    y: 0.0
                },
                at(base, 20)
            ),
            None
        );
    }
    assert_eq!(
        recognizer.feed(TouchEvent::Up { id: 1 }, at(base, 100)),
        Some(TouchGesture::Tap { x: -2.0, y: 0.0 })
    );
}

// ---------------------------------------------------------------------------
// Two-finger pan, flick velocity and two-finger tap.
// ---------------------------------------------------------------------------

#[test]
fn two_finger_pan_emits_centroid_deltas() {
    let base = Instant::now();
    let mut recognizer = TouchRecognizer::default();
    recognizer.feed(
        TouchEvent::Down {
            id: 1,
            x: 0.0,
            y: 0.0,
        },
        base,
    );
    recognizer.feed(
        TouchEvent::Down {
            id: 2,
            x: 100.0,
            y: 0.0,
        },
        base,
    );
    // Moving one finger shifts the centroid by half the finger movement.
    assert_eq!(
        recognizer.feed(
            TouchEvent::Move {
                id: 1,
                x: 10.0,
                y: 0.0
            },
            at(base, 20)
        ),
        Some(TouchGesture::PanMoved { dx: 5.0, dy: 0.0 })
    );
    // Moving the second finger completes the 10 DIP pan step.
    assert_eq!(
        recognizer.feed(
            TouchEvent::Move {
                id: 2,
                x: 110.0,
                y: 0.0
            },
            at(base, 30)
        ),
        Some(TouchGesture::PanMoved { dx: 5.0, dy: 0.0 })
    );
}

#[test]
fn fast_pan_release_reports_flick_velocity() {
    let base = Instant::now();
    let mut recognizer = TouchRecognizer::default();
    recognizer.feed(
        TouchEvent::Down {
            id: 1,
            x: 0.0,
            y: 0.0,
        },
        base,
    );
    recognizer.feed(
        TouchEvent::Down {
            id: 2,
            x: 100.0,
            y: 0.0,
        },
        base,
    );
    // Two fast 25 DIP centroid steps 10 ms apart: 2500 DIPs/s per step, but
    // the release velocity spans first->last sample = (150-75)/10ms = 7500.
    recognizer.feed(
        TouchEvent::Move {
            id: 1,
            x: 50.0,
            y: 0.0,
        },
        at(base, 10),
    );
    recognizer.feed(
        TouchEvent::Move {
            id: 2,
            x: 150.0,
            y: 0.0,
        },
        at(base, 10),
    );
    recognizer.feed(
        TouchEvent::Move {
            id: 1,
            x: 100.0,
            y: 0.0,
        },
        at(base, 20),
    );
    recognizer.feed(
        TouchEvent::Move {
            id: 2,
            x: 200.0,
            y: 0.0,
        },
        at(base, 20),
    );
    // First finger lifts: the pan ends with the release velocity.
    match recognizer.feed(TouchEvent::Up { id: 1 }, at(base, 30)) {
        Some(TouchGesture::PanEnded {
            velocity_x,
            velocity_y,
        }) => {
            assert!(approx_eq(velocity_x, 7500.0), "got {velocity_x}");
            assert!(approx_eq(velocity_y, 0.0), "got {velocity_y}");
            assert!(velocity_x > FLICK_MIN_VELOCITY);
        }
        other => panic!("expected PanEnded, got {other:?}"),
    }
    // The remaining finger lifts quietly: no second decision.
    assert_eq!(
        recognizer.feed(TouchEvent::Up { id: 2 }, at(base, 40)),
        None
    );
}

#[test]
fn pan_that_stops_before_lift_has_no_flick_velocity() {
    let base = Instant::now();
    let mut recognizer = TouchRecognizer::default();
    recognizer.feed(
        TouchEvent::Down {
            id: 1,
            x: 0.0,
            y: 0.0,
        },
        base,
    );
    recognizer.feed(
        TouchEvent::Down {
            id: 2,
            x: 100.0,
            y: 0.0,
        },
        base,
    );
    recognizer.feed(
        TouchEvent::Move {
            id: 1,
            x: 50.0,
            y: 0.0,
        },
        at(base, 10),
    );
    recognizer.feed(
        TouchEvent::Move {
            id: 2,
            x: 150.0,
            y: 0.0,
        },
        at(base, 20),
    );
    // The user stops, then lifts 300 ms later: every sample aged out of the
    // flick window, so the release velocity is zero (no inertia).
    match recognizer.feed(TouchEvent::Up { id: 1 }, at(base, 320)) {
        Some(TouchGesture::PanEnded {
            velocity_x,
            velocity_y,
        }) => {
            assert!(approx_eq(velocity_x, 0.0), "got {velocity_x}");
            assert!(approx_eq(velocity_y, 0.0), "got {velocity_y}");
        }
        other => panic!("expected PanEnded, got {other:?}"),
    }
}

#[test]
fn two_finger_lift_without_movement_is_a_two_finger_tap() {
    let base = Instant::now();
    let mut recognizer = TouchRecognizer::default();
    recognizer.feed(
        TouchEvent::Down {
            id: 1,
            x: 0.0,
            y: 0.0,
        },
        base,
    );
    recognizer.feed(
        TouchEvent::Down {
            id: 2,
            x: 100.0,
            y: 0.0,
        },
        base,
    );
    // First finger lift decides the two-finger gesture; the position is the
    // remaining finger's.
    assert_eq!(
        recognizer.feed(TouchEvent::Up { id: 1 }, at(base, 80)),
        Some(TouchGesture::TwoFingerTap { x: 100.0, y: 0.0 })
    );
    // The remaining finger lifts quietly: no extra decision.
    assert_eq!(
        recognizer.feed(TouchEvent::Up { id: 2 }, at(base, 120)),
        None
    );
}

#[test]
fn zero_delta_pan_move_emits_nothing() {
    let base = Instant::now();
    let mut recognizer = TouchRecognizer::default();
    recognizer.feed(
        TouchEvent::Down {
            id: 1,
            x: 0.0,
            y: 0.0,
        },
        base,
    );
    recognizer.feed(
        TouchEvent::Down {
            id: 2,
            x: 100.0,
            y: 0.0,
        },
        base,
    );
    // Both fingers "move" to the same positions: centroid unchanged.
    assert_eq!(
        recognizer.feed(
            TouchEvent::Move {
                id: 1,
                x: 0.0,
                y: 0.0
            },
            at(base, 20)
        ),
        None
    );
    assert_eq!(
        recognizer.feed(
            TouchEvent::Move {
                id: 2,
                x: 100.0,
                y: 0.0
            },
            at(base, 30)
        ),
        None
    );
}

#[test]
fn third_finger_joins_the_pan_without_a_false_delta() {
    let base = Instant::now();
    let mut recognizer = TouchRecognizer::default();
    recognizer.feed(
        TouchEvent::Down {
            id: 1,
            x: 0.0,
            y: 0.0,
        },
        base,
    );
    recognizer.feed(
        TouchEvent::Down {
            id: 2,
            x: 100.0,
            y: 0.0,
        },
        base,
    );
    // Adding a third finger re-anchors the centroid and emits nothing; without
    // the re-anchor the first move would read the centroid jump as a huge
    // false pan delta (66.7 instead of the true 16.7 DIP movement).
    assert_eq!(
        recognizer.feed(
            TouchEvent::Down {
                id: 3,
                x: 200.0,
                y: 0.0
            },
            base
        ),
        None
    );
    let expected = 50.0 / 3.0;
    for (id, x, millis) in [(1u32, 50.0f32, 20u64), (3, 250.0, 30), (2, 150.0, 40)] {
        match recognizer.feed(TouchEvent::Move { id, x, y: 0.0 }, at(base, millis)) {
            Some(TouchGesture::PanMoved { dx, dy }) => {
                assert!(
                    approx_eq(dx, expected),
                    "step {id}: dx {dx}, expected {expected}"
                );
                assert!(approx_eq(dy, 0.0), "step {id}: dy {dy}");
            }
            other => panic!("step {id}: expected PanMoved, got {other:?}"),
        }
    }
}

// ---------------------------------------------------------------------------
// Handoff, cancel and malformed events.
// ---------------------------------------------------------------------------

#[test]
fn handoff_reanchors_the_remaining_finger() {
    let base = Instant::now();
    let mut recognizer = TouchRecognizer::default();
    recognizer.feed(
        TouchEvent::Down {
            id: 1,
            x: 0.0,
            y: 0.0,
        },
        base,
    );
    recognizer.feed(
        TouchEvent::Down {
            id: 2,
            x: 100.0,
            y: 0.0,
        },
        base,
    );
    // Finger 1 lifts: two-finger decision fires at finger 2's position, finger
    // 2 is re-anchored.
    assert_eq!(
        recognizer.feed(TouchEvent::Up { id: 1 }, at(base, 50)),
        Some(TouchGesture::TwoFingerTap { x: 100.0, y: 0.0 })
    );
    // Finger 2 wiggles within the fresh slop and lifts quietly: no decision.
    assert_eq!(
        recognizer.feed(
            TouchEvent::Move {
                id: 2,
                x: 105.0,
                y: 0.0
            },
            at(base, 60)
        ),
        None
    );
    assert_eq!(
        recognizer.feed(TouchEvent::Up { id: 2 }, at(base, 90)),
        None
    );
}

#[test]
fn handoff_remaining_finger_can_still_drag() {
    let base = Instant::now();
    let mut recognizer = TouchRecognizer::default();
    recognizer.feed(
        TouchEvent::Down {
            id: 1,
            x: 0.0,
            y: 0.0,
        },
        base,
    );
    recognizer.feed(
        TouchEvent::Down {
            id: 2,
            x: 100.0,
            y: 0.0,
        },
        base,
    );
    recognizer.feed(TouchEvent::Up { id: 1 }, at(base, 50));
    // Finger 2 now drags past the fresh slop: a normal drag begins.
    assert_eq!(
        recognizer.feed(
            TouchEvent::Move {
                id: 2,
                x: 140.0,
                y: 0.0
            },
            at(base, 80)
        ),
        Some(TouchGesture::DragBegan { x: 140.0, y: 0.0 })
    );
    assert_eq!(
        recognizer.feed(TouchEvent::Up { id: 2 }, at(base, 200)),
        Some(TouchGesture::DragEnded { x: 140.0, y: 0.0 })
    );
}

#[test]
fn cancel_resets_all_state() {
    let base = Instant::now();
    let mut recognizer = TouchRecognizer::default();
    // A half-finished two-finger pan.
    recognizer.feed(
        TouchEvent::Down {
            id: 1,
            x: 0.0,
            y: 0.0,
        },
        base,
    );
    recognizer.feed(
        TouchEvent::Down {
            id: 2,
            x: 100.0,
            y: 0.0,
        },
        base,
    );
    recognizer.feed(
        TouchEvent::Move {
            id: 1,
            x: 50.0,
            y: 0.0,
        },
        at(base, 10),
    );
    recognizer.cancel();
    // A fresh single tap must not inherit the cancelled pan.
    recognizer.feed(
        TouchEvent::Down {
            id: 1,
            x: 7.0,
            y: 9.0,
        },
        at(base, 100),
    );
    assert_eq!(
        recognizer.feed(TouchEvent::Up { id: 1 }, at(base, 150)),
        Some(TouchGesture::Tap { x: 7.0, y: 9.0 })
    );
}

#[test]
fn events_for_unknown_ids_are_ignored() {
    let base = Instant::now();
    let mut recognizer = TouchRecognizer::default();
    assert_eq!(
        recognizer.feed(
            TouchEvent::Move {
                id: 9,
                x: 1.0,
                y: 1.0
            },
            base
        ),
        None
    );
    assert_eq!(recognizer.feed(TouchEvent::Up { id: 9 }, base), None);
}

#[test]
fn duplicate_down_refreshes_position_without_emitting() {
    let base = Instant::now();
    let mut recognizer = TouchRecognizer::default();
    recognizer.feed(
        TouchEvent::Down {
            id: 1,
            x: 0.0,
            y: 0.0,
        },
        base,
    );
    // A repeated Down for the live contact only refreshes its position.
    assert_eq!(
        recognizer.feed(
            TouchEvent::Down {
                id: 1,
                x: 5.0,
                y: 6.0
            },
            at(base, 10)
        ),
        None
    );
    assert_eq!(
        recognizer.feed(TouchEvent::Up { id: 1 }, at(base, 100)),
        Some(TouchGesture::Tap { x: 5.0, y: 6.0 })
    );
}

#[test]
fn touch_hundredths_round_to_the_nearest_pixel() {
    use super::win32::hundredths_to_px;
    assert_eq!(hundredths_to_px(0), 0);
    assert_eq!(hundredths_to_px(49), 0);
    assert_eq!(hundredths_to_px(50), 1);
    assert_eq!(hundredths_to_px(1950), 20);
    // Negative screen coordinates (a monitor left of the primary) round
    // symmetrically instead of collapsing toward zero.
    assert_eq!(hundredths_to_px(-49), 0);
    assert_eq!(hundredths_to_px(-50), -1);
    assert_eq!(hundredths_to_px(-1950), -20);
}
