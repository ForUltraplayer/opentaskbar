//! Behavior tests for the TTL sample memo (WIDGET-08).
#![allow(clippy::cast_lossless)]

use std::cell::Cell;
use std::time::{Duration, Instant};

use super::*;

#[test]
fn reads_in_one_refresh_share_one_sample() {
    let memo: TtlMemo<u32> = TtlMemo::new(Duration::from_millis(10));
    let now = Instant::now();
    let samples = Cell::new(0);
    let sample = || {
        samples.set(samples.get() + 1);
        42
    };
    // Two widgets (plus a tooltip) built in the same refresh reuse the first reading.
    assert_eq!(memo.get_or_sample_at(now, sample), 42);
    assert_eq!(
        memo.get_or_sample_at(now + Duration::from_millis(5), sample),
        42
    );
    assert_eq!(
        memo.get_or_sample_at(now + Duration::from_millis(9), sample),
        42
    );
    assert_eq!(samples.get(), 1);
}

#[test]
fn expired_sample_is_taken_again() {
    let memo: TtlMemo<u32> = TtlMemo::new(Duration::from_millis(10));
    let now = Instant::now();
    let samples = Cell::new(0);
    let sample = || {
        samples.set(samples.get() + 1);
        samples.get()
    };
    assert_eq!(memo.get_or_sample_at(now, sample), 1);
    assert_eq!(
        memo.get_or_sample_at(now + Duration::from_millis(10), sample),
        2
    );
    assert_eq!(samples.get(), 2);
}

#[test]
fn invalidate_forces_the_next_read_to_sample() {
    let memo: TtlMemo<u32> = TtlMemo::new(Duration::from_secs(60));
    let now = Instant::now();
    let samples = Cell::new(0);
    let sample = || {
        samples.set(samples.get() + 1);
        samples.get()
    };
    assert_eq!(memo.get_or_sample_at(now, sample), 1);
    memo.invalidate();
    assert_eq!(memo.get_or_sample_at(now, sample), 2);
    assert_eq!(samples.get(), 2);
}

#[test]
fn a_clock_going_backwards_is_treated_as_fresh() {
    let memo: TtlMemo<u32> = TtlMemo::new(Duration::from_secs(1));
    let now = Instant::now();
    let samples = Cell::new(0);
    let sample = || {
        samples.set(samples.get() + 1);
        samples.get()
    };
    assert_eq!(memo.get_or_sample_at(now, sample), 1);
    assert_eq!(
        memo.get_or_sample_at(now.checked_sub(Duration::from_secs(1)).unwrap(), sample),
        1
    );
    assert_eq!(samples.get(), 1);
}
