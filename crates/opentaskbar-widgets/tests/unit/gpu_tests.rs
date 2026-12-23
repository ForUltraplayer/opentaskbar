use std::time::{Duration, Instant};

use super::*;

#[test]
fn gpu_sample_expires_exactly_at_the_two_second_boundary() {
    let now = Instant::now();
    let ago = |duration| now.checked_sub(duration).unwrap();
    assert!(gpu_sample_expired(None, now), "an unsampled cache is stale");
    assert!(!gpu_sample_expired(Some(now), now));
    assert!(!gpu_sample_expired(
        Some(ago(Duration::from_millis(1999))),
        now
    ));
    assert!(gpu_sample_expired(Some(ago(Duration::from_secs(2))), now));
    assert!(gpu_sample_expired(Some(ago(Duration::from_secs(9))), now));
}

#[test]
fn queued_gpu_wakeups_coalesce_into_the_running_sample() {
    let (tx, rx) = std::sync::mpsc::channel();
    tx.send(()).expect("queue a wake-up");
    tx.send(()).expect("queue a second wake-up");
    assert!(rx.recv().is_ok());
    drain_gpu_requests(&rx);
    assert!(
        rx.try_recv().is_err(),
        "wake-ups queued behind the running sample must be drained"
    );
}

#[test]
fn busiest_engine_node_preserves_first_seen_ties() {
    let items = [
        ("pid_1_luid_A_phys_0_eng_0_engtype_Copy".to_owned(), 3.0),
        ("pid_2_luid_B_phys_0_eng_0_engtype_3D".to_owned(), 5.0),
        ("pid_3_luid_A_phys_0_eng_0_engtype_Copy".to_owned(), 2.0),
    ];
    assert_eq!(busiest_engine_node(&items), Some((5.0, "Copy")));
}

#[test]
fn busiest_engine_node_ignores_invalid_and_nonpositive_groups() {
    let items = [
        ("_Total".to_owned(), 100.0),
        ("pid_1_luid_A_phys_0_eng_0_engtype_Copy".to_owned(), 0.0),
        ("pid_2_luid_B_phys_0_eng_0_engtype_3D".to_owned(), f64::NAN),
    ];
    assert_eq!(busiest_engine_node(&items), None);
}
