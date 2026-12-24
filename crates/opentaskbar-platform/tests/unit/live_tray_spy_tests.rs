use std::os::windows::io::AsRawHandle;

use super::{
    LAST_PROCESS_IMAGE, SHELL_TRAY_MAX_BYTES, SHELL_TRAY_MIN_BYTES, process_image_path,
    shell_tray_payload_size_supported, taskbar_was_replaced, tray_process_image_path,
};

#[test]
fn a_dpi_change_of_the_same_taskbar_keeps_the_known_tray_icons() {
    let tray = (0x1_0020, 4_100);
    assert!(!taskbar_was_replaced(Some(tray), Some(tray)));

    // Explorer restarted, rebuilt its taskbar, appeared for the first time or is gone.
    let restarted = (tray.0, 5_200);
    let rebuilt = (0x3_0040, tray.1);
    assert!(taskbar_was_replaced(Some(tray), Some(restarted)));
    assert!(taskbar_was_replaced(Some(tray), Some(rebuilt)));
    assert!(taskbar_was_replaced(None, Some(tray)));
    assert!(taskbar_was_replaced(Some(tray), None));
}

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
