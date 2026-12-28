use std::os::windows::io::AsRawHandle;

use windows_sys::Win32::Foundation::POINT;

use super::super::{
    LiveTrayIcon, NIM_MODIFY, SHELL_TRAY_SIGNATURE, format_guid_bytes, pack_point_wparam,
};
use super::{
    LAST_PROCESS_IMAGE, NIM_ADD, NIM_DELETE, ParsedTrayEvent, SHELL_TRAY_MAX_BYTES,
    SHELL_TRAY_MIN_BYTES, clicked_icon, is_repeated_add, process_image_path,
    shell_tray_payload_size_supported, taskbar_was_replaced, tray_process_image_path,
};

#[test]
fn a_refused_add_of_an_icon_explorer_already_shows_is_kept() {
    let event = |message, guid: Option<&str>| ParsedTrayEvent {
        message,
        guid: guid.map(str::to_owned),
        ..Default::default()
    };
    let guid = Some("01234567-89ab-cdef-0123-456789abcdef");
    // A window and icon ID are refused only as a duplicate.
    assert!(is_repeated_add(&event(NIM_ADD, None), |_| panic!(
        "no GUID to look up"
    )));
    // A GUID may belong to another executable, so its owner has to be known.
    assert!(is_repeated_add(&event(NIM_ADD, guid), |asked| Some(asked) == guid));
    assert!(!is_repeated_add(&event(NIM_ADD, guid), |_| false));
    // Any other refused message concerns an icon Explorer does not know.
    for message in [NIM_MODIFY, NIM_DELETE] {
        assert!(!is_repeated_add(&event(message, None), |_| true));
    }
}

#[test]
fn the_app_that_was_clicked_learns_where_its_icon_is() {
    let guid = [
        0x74, 0xEB, 0x5E, 0xCF, 0xFB, 0x90, 0x1E, 0x44, 0xBF, 0x17, 0x72, 0x84, 0x02, 0x0E, 0xF0,
        0x5C,
    ];
    let request = |corner: u32, hwnd: u32, uid: u32, guid: [u8; 16]| {
        let mut bytes = Vec::new();
        for field in [SHELL_TRAY_SIGNATURE, corner, 40, 0, hwnd, uid] {
            bytes.extend(field.to_le_bytes());
        }
        bytes.extend(guid);
        bytes
    };
    let icon = LiveTrayIcon {
        hwnd: 0x2_0BB2,
        uid: 3,
        guid: format_guid_bytes(&guid),
        callback_message: 0x8001,
        version: Some(0),
        tooltip: String::new(),
        image: None,
        hidden: false,
        pid: 1234,
        exe_path: "example.exe".into(),
    };
    // On a monitor to the left of the primary one.
    let point = POINT { x: -500, y: 1290 };
    let clicked = clicked_icon::ClickedIcon::new(&icon, point);
    let top_left = Some(pack_point_wparam(POINT { x: -512, y: 1278 }));
    let bottom_right = Some(pack_point_wparam(POINT { x: -488, y: 1302 }));
    // An app names its icon by GUID or by window and icon ID.
    for (hwnd, uid, guid) in [(0, 0, guid), (0x2_0BB2, 3, [0; 16])] {
        assert_eq!(clicked.corner(&request(1, hwnd, uid, guid)), top_left);
        assert_eq!(clicked.corner(&request(2, hwnd, uid, guid)), bottom_right);
    }
    // Another icon of the same window, also one that shares the ID but not the GUID, another
    // app, an unknown question, a bad signature, a bad cbSize, and a cut request.
    let mut bad_sig = request(1, 0x2_0BB2, 3, guid);
    bad_sig[0] ^= 1;
    let mut bad_cb_size = request(1, 0x2_0BB2, 3, guid);
    bad_cb_size[8..12].copy_from_slice(&39u32.to_le_bytes());
    let mut oversized_cb_size = request(1, 0x2_0BB2, 3, guid);
    oversized_cb_size[8..12].copy_from_slice(&41u32.to_le_bytes());
    for other in [
        request(1, 0x2_0BB2, 3, [7; 16]),
        request(1, 0x2_0BB2, 4, [0; 16]),
        request(1, 0x3_0BB2, 3, [7; 16]),
        request(3, 0x2_0BB2, 3, guid),
        bad_sig,
        bad_cb_size,
        oversized_cb_size,
        request(1, 0x2_0BB2, 3, guid)[..39].to_vec(),
    ] {
        assert_eq!(clicked.corner(&other), None);
    }
    // Extreme coordinates saturate instead of overflowing.
    let extreme = clicked_icon::ClickedIcon::new(
        &icon,
        POINT {
            x: i32::MIN,
            y: i32::MAX,
        },
    );
    assert_eq!(
        extreme.corner(&request(1, 0, 0, guid)),
        Some(pack_point_wparam(POINT {
            x: i32::MIN,
            y: i32::MAX - 12,
        }))
    );
    assert_eq!(
        extreme.corner(&request(2, 0, 0, guid)),
        Some(pack_point_wparam(POINT {
            x: i32::MIN + 12,
            y: i32::MAX,
        }))
    );
    // Two icons without a GUID have nothing in common.
    let plain = clicked_icon::ClickedIcon::new(&LiveTrayIcon { guid: None, ..icon }, point);
    assert!(plain.is(0x2_0BB2, 3, None));
    assert!(!plain.is(0x3_0BB2, 3, None));
}

#[test]
fn delete_without_guid_does_not_forget_a_guid_icon_sharing_hwnd_and_uid() {
    let guid = "cf5eeb74-90fb-441e-bf17-7284020ef05c";
    let base_icon = LiveTrayIcon {
        hwnd: 0x2_0BB2,
        uid: 3,
        guid: Some(guid.into()),
        callback_message: 0x8001,
        version: Some(4),
        tooltip: String::new(),
        image: None,
        hidden: false,
        pid: 1234,
        exe_path: "example.exe".into(),
    };
    let delete = |hwnd, uid, guid: Option<&str>| ParsedTrayEvent {
        message: NIM_DELETE,
        hwnd,
        uid,
        guid: guid.map(str::to_owned),
        ..Default::default()
    };
    let point = POINT { x: 100, y: 100 };
    let guid_clicked = clicked_icon::ClickedIcon::new(&base_icon, point);
    assert!(guid_clicked.matches_delete(&delete(0, 0, Some(guid))));
    assert!(guid_clicked.matches_delete(&delete(0x2_0BB2, 3, Some(&guid.to_ascii_uppercase()))));
    assert!(!guid_clicked.matches_delete(&delete(0x2_0BB2, 3, None)));
    assert!(!guid_clicked.matches_delete(&delete(
        0x2_0BB2,
        3,
        Some("00000000-0000-0000-0000-000000000001")
    )));

    let plain_clicked = clicked_icon::ClickedIcon::new(
        &LiveTrayIcon {
            guid: None,
            ..base_icon
        },
        point,
    );
    assert!(plain_clicked.matches_delete(&delete(0x2_0BB2, 3, None)));
    assert!(!plain_clicked.matches_delete(&delete(0x2_0BB2, 4, None)));
    assert!(!plain_clicked.matches_delete(&delete(0x3_0BB2, 3, None)));
    assert!(!plain_clicked.matches_delete(&delete(0x2_0BB2, 3, Some(guid))));
}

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
