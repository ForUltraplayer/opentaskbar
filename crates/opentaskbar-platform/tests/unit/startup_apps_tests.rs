use super::*;
use std::os::windows::process::CommandExt;
use windows_sys::Win32::System::Threading::CREATE_SUSPENDED;

const fn secs(value: u64) -> Duration {
    Duration::from_secs(value)
}

#[test]
fn dock_starts_only_after_explorer_stopped_starting_apps() {
    let mut queue = StartupQueue::new(&[1, 2], Duration::ZERO);
    assert!(!queue.is_finished(secs(0), &[1, 2]));
    assert!(!queue.is_finished(secs(9), &[1, 2]));
    // Another startup app begins the quiet period again.
    assert!(!queue.is_finished(secs(9), &[1, 2, 3]));
    assert!(!queue.is_finished(secs(18), &[1, 2, 3]));
    // An app that exits, or a failed snapshot, is not a new start.
    assert!(queue.is_finished(secs(19), &[]));
}

#[test]
fn quiet_time_before_the_wait_counts_until_another_app_starts() {
    let mut queue = StartupQueue::new(&[1], secs(7));
    assert!(!queue.is_finished(secs(2), &[1]));
    assert!(queue.is_finished(secs(3), &[1]));

    let mut queue = StartupQueue::new(&[1], secs(7));
    assert!(!queue.is_finished(secs(2), &[1, 2]));
    assert!(!queue.is_finished(secs(11), &[1, 2]));
    assert!(queue.is_finished(secs(12), &[1, 2]));

    // Explorer has long finished: no wait at all.
    assert!(StartupQueue::new(&[1], QUIET_PERIOD).is_finished(Duration::ZERO, &[1]));
}

#[test]
fn endless_starts_cannot_hold_the_dock_back() {
    let mut queue = StartupQueue::new(&[], Duration::ZERO);
    for second in 0..60 {
        assert!(!queue.is_finished(secs(u64::from(second)), &[second]));
    }
    assert!(queue.is_finished(MAX_WAIT, &[60]));
}

#[test]
fn only_launches_at_sign_in_wait() {
    let children = [5, 7];
    let signing_in = Some(secs(30));
    // The Run entry is a child of Explorer; the logon task is not.
    assert!(is_sign_in_launch(false, 7, &children, signing_in));
    assert!(is_sign_in_launch(true, 9, &children, signing_in));
    // Started by another program, or long after sign-in.
    assert!(!is_sign_in_launch(false, 9, &children, signing_in));
    assert!(!is_sign_in_launch(
        false,
        7,
        &children,
        Some(SIGN_IN_WINDOW)
    ));
    assert!(!is_sign_in_launch(true, 9, &children, None));
}

#[test]
fn process_queries_see_the_live_system() {
    assert!(native_tray::process_age(std::process::id()).is_some_and(|age| age < secs(3600)));
    // Suspended, so it cannot exit before the snapshot.
    let mut child = std::process::Command::new(std::env::current_exe().expect("test path"))
        .creation_flags(CREATE_SUSPENDED)
        .spawn()
        .expect("the test program starts");
    let listed = child_processes(std::process::id()).contains(&child.id());
    child.kill().expect("the child is running");
    child.wait().expect("the child exits");
    assert!(listed);
}
