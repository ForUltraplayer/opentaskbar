use std::os::windows::io::AsRawHandle;

use super::{
    LAST_PROCESS_IMAGE, SHELL_TRAY_MAX_BYTES, SHELL_TRAY_MIN_BYTES, process_image_path,
    shell_tray_payload_size_supported, tray_process_image_path,
};

#[test]
fn shell_tray_payload_size_is_bounded() {
    let min = SHELL_TRAY_MIN_BYTES as u32;
    assert!(!shell_tray_payload_size_supported(min - 1));
    assert!(shell_tray_payload_size_supported(min));
    assert!(shell_tray_payload_size_supported(SHELL_TRAY_MAX_BYTES));
    assert!(!shell_tray_payload_size_supported(SHELL_TRAY_MAX_BYTES + 1));
}

#[test]
fn tray_process_path_reuses_the_live_owner_handle() {
    let pid = std::process::id();
    let expected = process_image_path(pid);
    assert_ne!(expected, "");
    assert!(tray_process_image_path(pid).eq_ignore_ascii_case(&expected));
    let handle = LAST_PROCESS_IMAGE.with(|cached| {
        cached
            .borrow()
            .as_ref()
            .map(|(_, handle, _)| handle.as_raw_handle())
    });
    assert!(handle.is_some());
    assert!(tray_process_image_path(pid).eq_ignore_ascii_case(&expected));
    LAST_PROCESS_IMAGE.with(|cached| {
        assert_eq!(
            cached
                .borrow()
                .as_ref()
                .map(|(_, handle, _)| handle.as_raw_handle()),
            handle
        );
        *cached.borrow_mut() = None;
    });
}

#[test]
fn unknown_tray_owner_has_no_process_path() {
    assert!(tray_process_image_path(0).bytes().next().is_none());
}
