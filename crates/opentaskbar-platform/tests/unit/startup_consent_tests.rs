use super::*;
use std::cell::Cell;

#[test]
fn only_the_exact_opt_in_round_trips_when_the_executable_moves() {
    let old = r"C:\Program Files\OpenTaskbar\OpenTaskbar.exe";
    let new = r"D:\应用\OpenTaskbar-2.exe";
    for request in [false, true] {
        let saved = run_command(old, request);
        let repaired = run_command(new, prompt_requested(&saved));
        assert_eq!(prompt_requested(&repaired), request);
        assert_eq!(parse_run_command(&repaired).0.as_deref(), Some(new));
    }
    assert_eq!(run_command(old, false), format!("\"{old}\""));
    for extra in [
        "--other",
        "--prompt-at-logon --other",
        "--prompt-at-logon-extra",
    ] {
        assert!(!prompt_requested(&format!("\"{old}\" {extra}")));
    }
}

#[test]
fn concurrent_fallback_and_running_dock_never_prompt() {
    let asked = Cell::new(false);
    for (dock_free, prompt_free) in [(true, false), (false, true)] {
        let lock = hand_off(
            || dock_free.then_some(()),
            || prompt_free.then_some(()),
            || {
                asked.set(true);
                true
            },
        );
        assert!(lock.is_none());
        assert!(!asked.get());
    }
}

#[test]
fn only_the_child_runs_when_consent_succeeds() {
    let acquisitions = Cell::new(0);
    let lock = hand_off(
        || {
            acquisitions.set(acquisitions.get() + 1);
            Some(())
        },
        || Some(()),
        || true,
    );
    assert!(lock.is_none());
    assert_eq!(acquisitions.get(), 1);
}

#[test]
fn cancellation_reclaims_the_dock_unless_a_manual_launch_won() {
    for manual_launch in [false, true] {
        let acquired = Cell::new(false);
        let lock = hand_off(
            || (!acquired.replace(true) || !manual_launch).then_some(()),
            || Some(()),
            || false,
        );
        assert_eq!(lock.is_some(), !manual_launch);
    }
}

#[test]
fn acknowledgement_requires_a_live_request_for_this_process_and_user() {
    use windows_sys::Win32::Foundation::WAIT_TIMEOUT;
    use windows_sys::Win32::System::Threading::WaitForSingleObject;

    let parent = std::process::id();
    assert!(open_ready_event(parent).is_none());
    let ready = create_ready_event(parent).expect("create a per-user logon event");
    assert!(create_ready_event(parent).is_none());
    let child = open_ready_event(parent).expect("open this account's logon event");
    // SAFETY: the test owns both handles throughout these nonblocking checks.
    unsafe {
        assert_eq!(WaitForSingleObject(ready.as_raw_handle(), 0), WAIT_TIMEOUT);
        assert_ne!(SetEvent(child.as_raw_handle()), 0);
        assert_eq!(WaitForSingleObject(ready.as_raw_handle(), 0), WAIT_OBJECT_0);
    }
    drop(child);
    drop(ready);
    assert!(open_ready_event(parent).is_none());
}
