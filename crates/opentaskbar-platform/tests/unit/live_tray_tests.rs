use super::*;

#[derive(Default)]
struct PacketSpec<'a> {
    message: u32,
    hwnd: u32,
    uid: u32,
    flags: u32,
    callback_message: u32,
    icon_handle: u32,
    tooltip: Option<&'a str>,
    state: Option<(u32, u32)>,
    version: Option<u32>,
    guid: Option<[u8; 16]>,
}

fn build_shell_tray_packet(spec: PacketSpec<'_>) -> Vec<u8> {
    let mut buf = vec![0u8; 964];
    buf[0..4].copy_from_slice(&SHELL_TRAY_SIGNATURE.to_le_bytes());
    buf[4..8].copy_from_slice(&spec.message.to_le_bytes());
    // NOTIFYICONDATA32W cbSize = 956
    buf[NID_OFFSET_CBSIZE..NID_OFFSET_CBSIZE + 4].copy_from_slice(&956u32.to_le_bytes());
    buf[NID_OFFSET_HWND..NID_OFFSET_HWND + 4].copy_from_slice(&spec.hwnd.to_le_bytes());
    buf[NID_OFFSET_UID..NID_OFFSET_UID + 4].copy_from_slice(&spec.uid.to_le_bytes());
    buf[NID_OFFSET_FLAGS..NID_OFFSET_FLAGS + 4].copy_from_slice(&spec.flags.to_le_bytes());
    buf[NID_OFFSET_CALLBACK..NID_OFFSET_CALLBACK + 4]
        .copy_from_slice(&spec.callback_message.to_le_bytes());
    buf[NID_OFFSET_ICON..NID_OFFSET_ICON + 4].copy_from_slice(&spec.icon_handle.to_le_bytes());
    if let Some(tip) = spec.tooltip {
        for (i, unit) in tip.encode_utf16().take(NID_TIP_CHARS - 1).enumerate() {
            let off = NID_OFFSET_TIP + i * 2;
            buf[off..off + 2].copy_from_slice(&unit.to_le_bytes());
        }
    }
    if let Some((s, m)) = spec.state {
        buf[NID_OFFSET_STATE..NID_OFFSET_STATE + 4].copy_from_slice(&s.to_le_bytes());
        buf[NID_OFFSET_STATE_MASK..NID_OFFSET_STATE_MASK + 4].copy_from_slice(&m.to_le_bytes());
    }
    if let Some(v) = spec.version {
        buf[NID_OFFSET_VERSION..NID_OFFSET_VERSION + 4].copy_from_slice(&v.to_le_bytes());
    }
    if let Some(g) = spec.guid {
        buf[NID_OFFSET_GUID..NID_OFFSET_GUID + 16].copy_from_slice(&g);
    }
    buf
}

#[test]
fn parse_shell_tray_data_rejects_bad_signature_and_truncated_buffers() {
    assert!(parse_shell_tray_data(&[]).is_none());
    assert!(parse_shell_tray_data(&[0u8; 31]).is_none());
    let mut bad = build_shell_tray_packet(PacketSpec {
        message: NIM_ADD,
        hwnd: 0x100,
        uid: 1,
        flags: NIF_MESSAGE,
        callback_message: 0x8001,
        ..Default::default()
    });
    bad[0] = 0xFF;
    assert!(parse_shell_tray_data(&bad).is_none());
}

#[test]
fn native_packet_offsets_match_windows_bindings() {
    use std::mem::{offset_of, size_of};
    use windows_sys::Win32::UI::Shell::NOTIFYICONDATAW;

    let layout = if size_of::<usize>() == 8 {
        assert_eq!(size_of::<NOTIFYICONDATAW>(), 976);
        TRAY_PACKET_64
    } else {
        assert_eq!(size_of::<NOTIFYICONDATAW>(), 956);
        TRAY_PACKET_32
    };
    assert_eq!(layout.hwnd, 8 + offset_of!(NOTIFYICONDATAW, hWnd));
    assert_eq!(layout.uid, 8 + offset_of!(NOTIFYICONDATAW, uID));
    assert_eq!(layout.flags, 8 + offset_of!(NOTIFYICONDATAW, uFlags));
    assert_eq!(
        layout.callback,
        8 + offset_of!(NOTIFYICONDATAW, uCallbackMessage)
    );
    assert_eq!(layout.icon, 8 + offset_of!(NOTIFYICONDATAW, hIcon));
    assert_eq!(layout.tip, 8 + offset_of!(NOTIFYICONDATAW, szTip));
    assert_eq!(layout.state, 8 + offset_of!(NOTIFYICONDATAW, dwState));
    assert_eq!(
        layout.state_mask,
        8 + offset_of!(NOTIFYICONDATAW, dwStateMask)
    );
    assert_eq!(layout.version, 8 + offset_of!(NOTIFYICONDATAW, Anonymous));
    assert_eq!(layout.guid, 8 + offset_of!(NOTIFYICONDATAW, guidItem));
}

#[test]
fn parse_native_64_bit_packet_uses_aligned_fields() {
    // Offsets are from the 64-bit NOTIFYICONDATAW layout, including the
    // eight-byte shell header and alignment padding.
    let mut packet = vec![0u8; 984];
    packet[0..4].copy_from_slice(&SHELL_TRAY_SIGNATURE.to_le_bytes());
    packet[4..8].copy_from_slice(&NIM_SETVERSION.to_le_bytes());
    packet[8..12].copy_from_slice(&976u32.to_le_bytes());
    packet[16..24].copy_from_slice(&0x1234_5678_u64.to_le_bytes());
    packet[24..28].copy_from_slice(&7u32.to_le_bytes());
    packet[28..32]
        .copy_from_slice(&(NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_STATE | NIF_GUID).to_le_bytes());
    packet[32..36].copy_from_slice(&0x8001u32.to_le_bytes());
    packet[40..48].copy_from_slice(&0x8765_4321_u64.to_le_bytes());
    packet[48..52].copy_from_slice(&[b'T', 0, b'S', 0]);
    packet[304..308].copy_from_slice(&NIS_HIDDEN.to_le_bytes());
    packet[308..312].copy_from_slice(&NIS_HIDDEN.to_le_bytes());
    packet[824..828].copy_from_slice(&NOTIFYICON_VERSION_4.to_le_bytes());
    packet[960..976].copy_from_slice(&[
        0x24, 0x19, 0xED, 0xFB, 0x0E, 0x0F, 0xE6, 0x4A, 0x87, 0xD3, 0x24, 0x6D, 0xCD, 0x41, 0xEE,
        0xE1,
    ]);

    let parsed = parse_shell_tray_data(&packet).expect("valid 64-bit packet");
    assert_eq!(parsed.hwnd, 0x1234_5678);
    assert_eq!(parsed.uid, 7);
    assert_eq!(parsed.callback_message, Some(0x8001));
    assert_eq!(parsed.tooltip.as_deref(), Some("TS"));
    assert_eq!(parsed.hidden, Some(true));
    assert_eq!(parsed.version, Some(4));
    assert_eq!(
        parsed.guid.as_deref(),
        Some("fbed1924-0f0e-4ae6-87d3-246dcd41eee1")
    );

    packet[4..8].copy_from_slice(&NIM_ADD.to_le_bytes());
    assert_eq!(
        parse_shell_tray_data(&packet).and_then(|event| event.icon_handle),
        Some(0x8765_4321)
    );
    assert!(parse_shell_tray_data(&packet[..983]).is_none());
}

#[test]
fn overlapping_legacy_sizes_resolve_the_handle_alignment() {
    let mut narrow = build_shell_tray_packet(PacketSpec {
        message: NIM_ADD,
        hwnd: 0x1234,
        uid: 7,
        flags: NIF_MESSAGE,
        callback_message: 0x8001,
        ..Default::default()
    });
    narrow[8..12].copy_from_slice(&952u32.to_le_bytes());
    narrow.truncate(960);
    let parsed = parse_shell_tray_data(&narrow).expect("valid 32-bit V3 packet");
    assert_eq!(
        (parsed.hwnd, parsed.uid, parsed.callback_message),
        (0x1234, 7, Some(0x8001))
    );

    let mut wide = vec![0u8; 960];
    wide[0..4].copy_from_slice(&SHELL_TRAY_SIGNATURE.to_le_bytes());
    wide[8..12].copy_from_slice(&952u32.to_le_bytes());
    wide[16..24].copy_from_slice(&0x1234u64.to_le_bytes());
    wide[24..28].copy_from_slice(&7u32.to_le_bytes());
    wide[28..32].copy_from_slice(&NIF_MESSAGE.to_le_bytes());
    wide[32..36].copy_from_slice(&0x8001u32.to_le_bytes());
    let parsed = parse_shell_tray_data(&wide).expect("valid 64-bit V2 packet");
    assert_eq!(
        (parsed.hwnd, parsed.uid, parsed.callback_message),
        (0x1234, 7, Some(0x8001))
    );
    assert_eq!(parsed.guid, None);
}

#[test]
fn parse_shell_tray_data_extracts_guid_tooltip_state_and_version() {
    let guid_bytes = [
        0x24, 0x19, 0xED, 0xFB, 0x0E, 0x0F, 0xE6, 0x4A, 0x87, 0xD3, 0x24, 0x6D, 0xCD, 0x41, 0xEE,
        0xE1,
    ];
    let packet = build_shell_tray_packet(PacketSpec {
        message: NIM_ADD,
        hwnd: 0x0012_3456,
        uid: 7,
        flags: NIF_MESSAGE | NIF_TIP | NIF_STATE | NIF_GUID,
        callback_message: 0x0403,
        tooltip: Some("Tailscale: Connected"),
        state: Some((0, NIS_HIDDEN)),
        guid: Some(guid_bytes),
        ..Default::default()
    });
    let parsed = parse_shell_tray_data(&packet).expect("valid packet");
    assert_eq!(parsed.message, NIM_ADD);
    assert_eq!(parsed.hwnd, 0x0012_3456);
    assert_eq!(parsed.uid, 7);
    assert_eq!(parsed.callback_message, Some(0x0403));
    assert_eq!(parsed.tooltip.as_deref(), Some("Tailscale: Connected"));
    assert_eq!(parsed.hidden, Some(false));
    assert_eq!(
        parsed.guid.as_deref(),
        Some("fbed1924-0f0e-4ae6-87d3-246dcd41eee1")
    );

    let ver_packet = build_shell_tray_packet(PacketSpec {
        message: NIM_SETVERSION,
        hwnd: 0x0012_3456,
        uid: 7,
        flags: NIF_GUID,
        version: Some(NOTIFYICON_VERSION_4),
        guid: Some(guid_bytes),
        ..Default::default()
    });
    let ver = parse_shell_tray_data(&ver_packet).expect("valid version packet");
    assert_eq!(ver.version, Some(NOTIFYICON_VERSION_4));
}

#[test]
fn store_updates_tooltip_in_place_without_duplicating_and_keeps_distinct_uids() {
    let mut store = LiveTrayStore::default();
    let add = parse_shell_tray_data(&build_shell_tray_packet(PacketSpec {
        message: NIM_ADD,
        hwnd: 0x1000,
        uid: 1,
        flags: NIF_MESSAGE | NIF_TIP,
        callback_message: 0x8001,
        tooltip: Some("Steam - eşitleme"),
        ..Default::default()
    }))
    .unwrap();
    store.apply(add, 25480, r"C:\Program Files (x86)\Steam\steam.exe".into());

    // Tooltip update via NIM_MODIFY must update in place, not duplicate.
    let modify = parse_shell_tray_data(&build_shell_tray_packet(PacketSpec {
        message: NIM_MODIFY,
        hwnd: 0x1000,
        uid: 1,
        flags: NIF_TIP,
        tooltip: Some("Steam"),
        ..Default::default()
    }))
    .unwrap();
    store.apply(
        modify,
        25480,
        r"C:\Program Files (x86)\Steam\steam.exe".into(),
    );

    assert_eq!(store.visible_icons().len(), 1);
    assert_eq!(store.visible_icons()[0].tooltip, "Steam");
    assert_eq!(store.visible_icons()[0].callback_message, 0x8001);

    // Second distinct icon (different UID) from the same exe must be preserved.
    let second = parse_shell_tray_data(&build_shell_tray_packet(PacketSpec {
        message: NIM_ADD,
        hwnd: 0x1000,
        uid: 2,
        flags: NIF_MESSAGE | NIF_TIP,
        callback_message: 0x8002,
        tooltip: Some("Steam Secondary"),
        ..Default::default()
    }))
    .unwrap();
    store.apply(
        second,
        25480,
        r"C:\Program Files (x86)\Steam\steam.exe".into(),
    );
    assert_eq!(store.visible_icons().len(), 2);

    // Setting NIS_HIDDEN hides the icon without losing its registration.
    let hide = parse_shell_tray_data(&build_shell_tray_packet(PacketSpec {
        message: NIM_MODIFY,
        hwnd: 0x1000,
        uid: 2,
        flags: NIF_STATE,
        state: Some((NIS_HIDDEN, NIS_HIDDEN)),
        ..Default::default()
    }))
    .unwrap();
    store.apply(
        hide,
        25480,
        r"C:\Program Files (x86)\Steam\steam.exe".into(),
    );
    assert_eq!(store.visible_icons().len(), 1);

    // NIM_DELETE removes the icon cleanly.
    let del = parse_shell_tray_data(&build_shell_tray_packet(PacketSpec {
        message: NIM_DELETE,
        hwnd: 0x1000,
        uid: 1,
        ..Default::default()
    }))
    .unwrap();
    store.apply(del, 25480, String::new());
    assert_eq!(
        store.visible_icons().len(),
        0,
        "deleted icon must disappear"
    );
}

#[test]
fn store_cap_refuses_new_visible_icons_but_evicts_hidden_orphans() {
    let mut store = LiveTrayStore::default();
    let add = |uid: u32| {
        parse_shell_tray_data(&build_shell_tray_packet(PacketSpec {
            message: NIM_ADD,
            hwnd: 0x2000,
            uid,
            flags: NIF_MESSAGE | NIF_TIP,
            callback_message: 0x8001,
            tooltip: Some("app"),
            ..Default::default()
        }))
        .unwrap()
    };
    for uid in 1..=MAX_LIVE_TRAY_ICONS as u32 {
        store.apply(add(uid), 100, r"C:\Apps\app.exe".into());
    }
    assert_eq!(store.visible_icons().len(), MAX_LIVE_TRAY_ICONS);

    // At the cap with nothing hidden, a new registration is refused instead
    // of evicting a live visible icon.
    store.apply(add(999), 100, r"C:\Apps\app.exe".into());
    assert_eq!(store.visible_icons().len(), MAX_LIVE_TRAY_ICONS);
    assert!(store.visible_icons().iter().all(|icon| icon.uid != 999));

    // Hiding one icon makes it the eviction victim for the next new icon.
    let hide = parse_shell_tray_data(&build_shell_tray_packet(PacketSpec {
        message: NIM_MODIFY,
        hwnd: 0x2000,
        uid: 1,
        flags: NIF_STATE,
        state: Some((NIS_HIDDEN, NIS_HIDDEN)),
        ..Default::default()
    }))
    .unwrap();
    store.apply(hide, 100, r"C:\Apps\app.exe".into());
    store.apply(add(999), 100, r"C:\Apps\app.exe".into());
    assert_eq!(store.visible_icons().len(), MAX_LIVE_TRAY_ICONS);
    assert!(store.visible_icons().iter().any(|icon| icon.uid == 999));
}

#[test]
fn registration_version_is_preserved_on_modify_and_reset_on_add() {
    let mut store = LiveTrayStore::default();
    let apply = |store: &mut LiveTrayStore, message, version| {
        let event = parse_shell_tray_data(&build_shell_tray_packet(PacketSpec {
            message,
            hwnd: 0x1000,
            uid: 1,
            flags: NIF_MESSAGE,
            callback_message: 0x8001,
            version,
            ..Default::default()
        }))
        .unwrap();
        store.apply(event, 1234, "example.exe".into());
    };
    // An icon registered before the observer may send a modification first.
    apply(&mut store, NIM_MODIFY, None);
    assert_eq!(store.visible_icons()[0].version, None);
    apply(&mut store, NIM_ADD, None);
    assert_eq!(store.visible_icons()[0].version, Some(0));
    apply(&mut store, NIM_SETVERSION, Some(NOTIFYICON_VERSION_4));
    apply(&mut store, NIM_MODIFY, None);
    assert_eq!(store.visible_icons()[0].version, Some(NOTIFYICON_VERSION_4));
    apply(&mut store, NIM_ADD, None);
    assert_eq!(store.visible_icons()[0].version, Some(0));
}

#[test]
fn a_repeated_add_lists_the_icon_and_keeps_its_protocol() {
    let mut store = LiveTrayStore::default();
    let mut send = |message, version| {
        let event = parse_shell_tray_data(&build_shell_tray_packet(PacketSpec {
            message,
            hwnd: 0x1000,
            uid: 1,
            flags: NIF_MESSAGE | NIF_TIP,
            callback_message: 0x8001,
            tooltip: Some("Running before the dock"),
            version,
            ..Default::default()
        }))
        .unwrap();
        if message == NIM_ADD {
            store.apply_repeated_add(event, 1234, "example.exe".into());
        } else {
            store.apply(event, 1234, "example.exe".into());
        }
        store.visible_icons()[0].clone()
    };
    let icon = send(NIM_ADD, None);
    assert_eq!(icon.tooltip, "Running before the dock");
    assert_eq!((icon.callback_message, icon.version), (0x8001, None));
    assert_eq!(send(NIM_SETVERSION, Some(4)).version, Some(4));
    assert_eq!(send(NIM_ADD, None).version, Some(4));
}

#[test]
fn a_repeated_add_only_fills_in_what_is_unknown() {
    let guid = Some("01234567-89ab-cdef-0123-456789abcdef".to_owned());
    let add = |hwnd, callback_message, tooltip: Option<&str>| ParsedTrayEvent {
        message: NIM_ADD,
        hwnd,
        uid: 1,
        guid: guid.clone(),
        callback_message,
        tooltip: tooltip.map(str::to_owned),
        hidden: Some(callback_message == Some(0x9999)),
        ..Default::default()
    };
    let mut store = LiveTrayStore::default();
    store.apply(add(0x1000, Some(0x8001), None), 1234, "a.exe".into());
    // Explorer still posts to the first callback and still shows the icon.
    let refused = add(0x1000, Some(0x9999), Some("Name"));
    assert!(store.apply_repeated_add(refused, 1234, "a.exe".into()));
    let icon = store.visible_icons()[0].clone();
    assert_eq!((icon.callback_message, &*icon.tooltip), (0x8001, "Name"));

    // The GUID stays with the window that registered it, whoever else asks for it.
    for (hwnd, pid) in [(0x2000, 5678), (0x2000, 1234)] {
        let refused = add(hwnd, Some(0x9999), Some("Other"));
        assert!(!store.apply_repeated_add(refused, pid, "a.exe".into()));
        assert_eq!(store.visible_icons(), std::slice::from_ref(&icon));
    }
}

#[test]
fn an_icon_older_than_the_observer_reveals_its_protocol_in_an_update() {
    let first_update = |flags, version| {
        let mut store = LiveTrayStore::default();
        let event = parse_shell_tray_data(&build_shell_tray_packet(PacketSpec {
            message: NIM_MODIFY,
            hwnd: 0x1000,
            uid: 1,
            flags: NIF_MESSAGE | flags,
            callback_message: 0x8001,
            version,
            ..Default::default()
        }))
        .unwrap();
        store.apply(event, 1234, "example.exe".into());
        store
    };
    let version = |flags, version| first_update(flags, version).visible_icons()[0].version;
    assert_eq!(version(0, Some(4)), Some(4));
    assert_eq!(version(0, Some(3)), Some(3));
    assert_eq!(version(NIF_SHOWTIP, None), Some(4));
    // Zero is what an app leaves behind that never fills the field in.
    assert_eq!(version(0, Some(0)), None);
    // With a balloon the field is its timeout.
    assert_eq!(version(NIF_INFO, Some(4)), None);

    // What the app declares itself wins over the hint.
    let mut store = first_update(0, Some(4));
    for (message, declared, expected) in [
        (NIM_SETVERSION, Some(3), 3),
        (NIM_MODIFY, Some(4), 3),
        (NIM_ADD, Some(4), 0),
        (NIM_MODIFY, Some(4), 0),
    ] {
        let event = parse_shell_tray_data(&build_shell_tray_packet(PacketSpec {
            message,
            hwnd: 0x1000,
            uid: 1,
            version: declared,
            ..Default::default()
        }))
        .unwrap();
        store.apply(event, 1234, "example.exe".into());
        assert_eq!(store.visible_icons()[0].version, Some(expected));
    }
}

#[test]
fn primary_activation_uses_registered_icon_id_and_protocol() {
    let point = POINT { x: -120, y: 840 };
    assert_eq!(
        primary_activation_messages(42, 0, point, false),
        vec![(42, WM_LBUTTONDOWN as isize), (42, WM_LBUTTONUP as isize)],
    );
    assert_eq!(
        primary_activation_messages(42, 0, point, true),
        vec![(42, WM_LBUTTONDBLCLK as isize), (42, WM_LBUTTONUP as isize)],
    );
    assert_eq!(
        primary_activation_messages(42, NOTIFYICON_VERSION_3, point, false),
        vec![
            (42, WM_LBUTTONDOWN as isize),
            (42, WM_LBUTTONUP as isize),
            (42, WM_USER as isize),
        ],
    );
    let packed = pack_point_wparam(point);
    assert_eq!(
        primary_activation_messages(42, NOTIFYICON_VERSION_4, point, false),
        vec![
            (packed, pack_v4_lparam(WM_LBUTTONDOWN, 42)),
            (packed, pack_v4_lparam(WM_LBUTTONUP, 42)),
            (packed, pack_v4_lparam(WM_USER, 42)),
        ],
    );
    assert_eq!(
        primary_activation_messages(42, NOTIFYICON_VERSION_4, point, true),
        vec![
            (packed, pack_v4_lparam(WM_LBUTTONDBLCLK, 42)),
            (packed, pack_v4_lparam(WM_LBUTTONUP, 42)),
            (packed, pack_v4_lparam(WM_USER, 42)),
        ],
    );
}

#[test]
fn context_menu_messages_follow_legacy_and_v4_protocols() {
    let pt = POINT { x: -120, y: 840 };

    let legacy = context_menu_messages(42, 0, pt);
    assert_eq!(
        legacy,
        vec![(42, WM_RBUTTONDOWN as isize), (42, WM_RBUTTONUP as isize),]
    );
    assert_eq!(
        context_menu_messages(42, NOTIFYICON_VERSION_3, pt),
        vec![
            (42, WM_RBUTTONDOWN as isize),
            (42, WM_RBUTTONUP as isize),
            (42, WM_CONTEXTMENU as isize),
        ]
    );

    let v4 = context_menu_messages(42, NOTIFYICON_VERSION_4, pt);
    let expected_wp = pack_point_wparam(pt);
    assert_eq!(
        v4,
        vec![
            (expected_wp, pack_v4_lparam(WM_RBUTTONDOWN, 42)),
            (expected_wp, pack_v4_lparam(WM_RBUTTONUP, 42)),
            (expected_wp, pack_v4_lparam(WM_CONTEXTMENU, 42)),
        ]
    );
}

#[test]
fn known_versions_send_only_their_protocol_and_unknown_keeps_v4_encoding() {
    let pt = POINT { x: -120, y: 840 };
    let menu =
        |version| messages_for_version(version, |version| context_menu_messages(42, version, pt));
    // Known versions (including true v0) must send only their own sequence.
    for version in [0, NOTIFYICON_VERSION_3, NOTIFYICON_VERSION_4] {
        assert_eq!(menu(Some(version)), context_menu_messages(42, version, pt));
    }
    // Truly unknown protocol gets legacy v0 plus the v4-encoded trailing event.
    assert_eq!(
        menu(None),
        vec![
            (42, WM_RBUTTONDOWN as isize),
            (42, WM_RBUTTONUP as isize),
            (pack_point_wparam(pt), pack_v4_lparam(WM_CONTEXTMENU, 42)),
        ]
    );
    // Primary and keyboard activation stay strictly v0 for Some(0) and include v4 for None.
    let primary = |version| {
        messages_for_version(version, |version| {
            primary_activation_messages(42, version, pt, false)
        })
    };
    assert_eq!(
        primary(Some(0)),
        primary_activation_messages(42, 0, pt, false)
    );
    assert_eq!(
        primary(None),
        vec![
            (42, WM_LBUTTONDOWN as isize),
            (42, WM_LBUTTONUP as isize),
            (pack_point_wparam(pt), pack_v4_lparam(WM_USER, 42)),
        ]
    );
    let keyboard = |version| {
        messages_for_version(version, |version| {
            if version >= NOTIFYICON_VERSION_4 {
                vec![(pack_point_wparam(pt), pack_v4_lparam(WM_USER + 1, 42))]
            } else if version >= NOTIFYICON_VERSION_3 {
                vec![(42, (WM_USER + 1) as isize)]
            } else {
                primary_activation_messages(42, version, pt, false)
            }
        })
    };
    assert_eq!(
        keyboard(Some(0)),
        primary_activation_messages(42, 0, pt, false)
    );
    assert_eq!(
        keyboard(Some(NOTIFYICON_VERSION_3)),
        vec![(42, (WM_USER + 1) as isize)]
    );
    assert_eq!(
        keyboard(None),
        vec![
            (42, WM_LBUTTONDOWN as isize),
            (42, WM_LBUTTONUP as isize),
            (pack_point_wparam(pt), pack_v4_lparam(WM_USER + 1, 42)),
        ]
    );
    // Middle-click for an unknown protocol must keep the v4-encoded WM_MBUTTONUP
    // (with HIWORD(lParam) == uID) instead of stripping it on the low word alone.
    let middle = |version, uid: u32, point: POINT| {
        messages_for_version(version, |version| {
            [WM_MBUTTONDOWN, WM_MBUTTONUP]
                .into_iter()
                .map(|event| {
                    if version >= NOTIFYICON_VERSION_4 {
                        (pack_point_wparam(point), pack_v4_lparam(event, uid))
                    } else {
                        (uid as usize, event as isize)
                    }
                })
                .collect()
        })
    };
    assert_eq!(
        middle(Some(0), 42, pt),
        vec![(42, WM_MBUTTONDOWN as isize), (42, WM_MBUTTONUP as isize)]
    );
    assert_eq!(
        middle(None, 42, pt),
        vec![
            (42, WM_MBUTTONDOWN as isize),
            (42, WM_MBUTTONUP as isize),
            (pack_point_wparam(pt), pack_v4_lparam(WM_MBUTTONUP, 42)),
        ]
    );
    // Only an exact `(wParam, lParam)` duplicate is skipped.
    assert_eq!(
        middle(None, 0, POINT { x: 0, y: 0 }),
        vec![(0, WM_MBUTTONDOWN as isize), (0, WM_MBUTTONUP as isize)]
    );
}

#[cfg(not(feature = "store"))]
#[test]
fn store_guid_owner_matches_checks_pid_hwnd_and_path() {
    let guid = "01234567-89ab-cdef-0123-456789abcdef";
    let mut store = LiveTrayStore::default();
    assert_eq!(store.guid_owner_matches(guid, 1234, 0x1000, "a.exe"), None);
    let event = ParsedTrayEvent {
        message: NIM_ADD,
        hwnd: 0x1000,
        uid: 1,
        guid: Some(guid.to_owned()),
        callback_message: Some(0x8001),
        ..Default::default()
    };
    store.apply(event, 1234, r"C:\Apps\A.exe".into());
    assert_eq!(
        store.guid_owner_matches(guid, 1234, 0x1000, r"c:\apps\a.exe"),
        Some(true)
    );
    assert_eq!(
        store.guid_owner_matches(guid, 5678, 0x1000, r"C:\Apps\A.exe"),
        Some(false)
    );
    assert_eq!(
        store.guid_owner_matches(guid, 1234, 0x2000, r"C:\Apps\A.exe"),
        Some(false)
    );
    assert_eq!(
        store.guid_owner_matches(guid, 1234, 0x1000, r"C:\Apps\Other.exe"),
        Some(false)
    );
}

#[cfg(not(feature = "store"))]
#[test]
fn desktop_swipes_preserve_the_query_and_both_command_directions() {
    use spy::{DesktopGesture, desktop_gesture};

    assert_eq!(desktop_gesture(0x5C6, 0, 0), Some(DesktopGesture::Query));
    // Down shows the desktop, up restores the same set of windows.
    assert_eq!(desktop_gesture(0x579, 3, 0), Some(DesktopGesture::Post(3)));
    assert_eq!(desktop_gesture(0x579, 2, 0), Some(DesktopGesture::Post(2)));
}

#[cfg(not(feature = "store"))]
#[test]
fn desktop_swipes_reject_unrelated_messages_and_unknown_payloads() {
    for (msg, wparam, lparam) in [
        (0x5C6, 1, 0),
        (0x5C6, 0, 1),
        (0x579, 1, 0),
        (0x579, 4, 0),
        (0x579, 3, -1),
        (0x579, 0x10002, 0),
        (0x578, 3, 0),
        (0x5C7, 0, 0),
    ] {
        assert_eq!(spy::desktop_gesture(msg, wparam, lparam), None);
    }
}

#[cfg(not(feature = "store"))]
#[test]
fn rapid_start_and_immediate_stop_never_deadlocks() {
    for _ in 0..3 {
        assert!(start());
        stop();
        assert!(!is_running());
    }
}

#[cfg(not(feature = "store"))]
#[test]
#[ignore = "live interactive Windows desktop diagnostic"]
fn live_windows_tray_discovery_diagnostic() {
    let started = start();
    assert!(started, "live_tray spy must start");
    std::thread::sleep(std::time::Duration::from_millis(800));
    let icons = snapshot();
    println!("=== LIVE TRAY SNAPSHOT ({} icons) ===", icons.len());
    for icon in &icons {
        println!(
            "  pid={} hwnd=0x{:x} uid={} ver={:?} cb=0x{:x} guid={:?} tip={:?} exe={}",
            icon.pid,
            icon.hwnd,
            icon.uid,
            icon.version,
            icon.callback_message,
            icon.guid,
            icon.tooltip,
            icon.exe_path
        );
    }
    stop();
    assert!(!is_running(), "live_tray spy must stop cleanly");
}

/// Store builds compile the `Shell_TrayWnd` spy out entirely: the live table is
/// always empty and this process never registers a `Shell_TrayWnd` class.
#[cfg(feature = "store")]
#[test]
fn store_build_never_registers_a_shell_tray_wnd_class() {
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetClassInfoExW, WNDCLASSEXW};

    assert_eq!(snapshot(), Vec::new());
    assert!(!is_running());
    assert!(cached_snapshot().is_empty());
    assert!(observed_pin_keys().is_empty());
    assert_eq!(taskbar_generation(), 0);
    let class = crate::win32_helpers::wide("Shell_TrayWnd");
    let mut info = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        // SAFETY: plain-old-data Win32 struct; zero is a valid bit pattern.
        ..unsafe { std::mem::zeroed() }
    };
    // SAFETY: `class` is NUL-terminated and `info` is a valid out parameter.
    let registered = unsafe {
        GetClassInfoExW(
            GetModuleHandleW(std::ptr::null()),
            class.as_ptr(),
            &raw mut info,
        )
    };
    assert_eq!(registered, 0, "store build must not register Shell_TrayWnd");
}

#[cfg(not(feature = "store"))]
#[test]
fn reassert_trigger_accepts_foreground_and_reorder_from_explorer() {
    assert!(is_reassert_trigger(
        spy::EVENT_SYSTEM_FOREGROUND,
        0,
        0x55,
        0x10
    ));
    assert!(is_reassert_trigger(spy::EVENT_OBJECT_REORDER, -4, 0, 0x10));
}

#[cfg(not(feature = "store"))]
#[test]
fn reassert_trigger_accepts_show_only_for_the_explorer_tray_window() {
    assert!(is_reassert_trigger(
        spy::EVENT_OBJECT_SHOW,
        spy::OBJID_WINDOW,
        0x10,
        0x10
    ));
    // File Explorer menus / tooltips in the same process.
    assert!(!is_reassert_trigger(
        spy::EVENT_OBJECT_SHOW,
        spy::OBJID_WINDOW,
        0x77,
        0x10
    ));
    // Caret / child objects of the tray itself.
    assert!(!is_reassert_trigger(spy::EVENT_OBJECT_SHOW, -8, 0x10, 0x10));
    // Unknown tray handle must never match a null event hwnd.
    assert!(!is_reassert_trigger(
        spy::EVENT_OBJECT_SHOW,
        spy::OBJID_WINDOW,
        0,
        0
    ));
    // Hide / destroy do not raise anything above the spy.
    assert!(!is_reassert_trigger(0x8003, spy::OBJID_WINDOW, 0x10, 0x10));
}

#[cfg(not(feature = "store"))]
#[test]
fn spy_needs_raise_only_when_another_tray_window_is_on_top() {
    // Explorer re-raised its taskbar above the spy (the observed bug).
    assert!(spy_needs_raise(0x10, 0x20));
    // Spy still owns the slot `Shell_NotifyIconW` delivers to.
    assert!(!spy_needs_raise(0x20, 0x20));
    // No tray window found or spy not created yet.
    assert!(!spy_needs_raise(0, 0x20));
    assert!(!spy_needs_raise(0x10, 0));
}

#[cfg(not(feature = "store"))]
#[test]
fn observer_checks_slow_down_and_stop_after_startup() {
    use std::time::Duration;
    for (ms, interval) in [
        (0, Some(500)),
        (29_999, Some(500)),
        (30_000, Some(2_000)),
        (119_999, Some(2_000)),
        (120_000, None),
        (3_600_000, None),
    ] {
        assert_eq!(spy::startup_interval(Duration::from_millis(ms)), interval);
    }
}

#[cfg(not(feature = "store"))]
#[test]
fn reassert_budget_caps_a_burst_and_recovers_after_the_window() {
    use std::time::{Duration, Instant};

    let mut budget = ReassertBudget::default();
    let t0 = Instant::now();
    for i in 0..spy::REASSERT_BURST_MAX {
        assert!(budget.allow(t0 + Duration::from_millis(u64::from(i))));
    }
    assert!(!budget.allow(t0 + Duration::from_millis(500)));
    assert!(budget.allow(t0 + spy::REASSERT_BURST_WINDOW));
    assert!(budget.allow(t0 + spy::REASSERT_BURST_WINDOW + Duration::from_millis(1)));
}

#[test]
fn artwork_is_replaced_including_transparent_frames_and_preserved_on_tooltip_changes() {
    let path = r"C:\Apps\Tray.exe";
    let mut store = LiveTrayStore::default();
    let packet = |message, flags| {
        build_shell_tray_packet(PacketSpec {
            message,
            flags,
            hwnd: 0x1000,
            uid: 7,
            icon_handle: 0x1234,
            ..Default::default()
        })
    };
    let mut add = parse_shell_tray_data(&packet(NIM_ADD, NIF_ICON | NIF_MESSAGE)).unwrap();
    assert_eq!(add.icon_handle, Some(0x1234));
    let opaque = crate::icon_cache::RawIcon {
        width: 1,
        height: 1,
        pixels: std::sync::Arc::from([12, 34, 56, 255]),
    };
    add.image = Some(opaque.clone());
    store.apply(add, 1234, path.into());
    let tip = parse_shell_tray_data(&packet(NIM_MODIFY, NIF_TIP)).unwrap();
    assert_eq!(tip.icon_handle, None);
    store.apply(tip, 1234, path.into());
    assert_eq!(store.visible_icons()[0].image.as_ref(), Some(&opaque));
    let mut modify = parse_shell_tray_data(&packet(NIM_MODIFY, NIF_ICON)).unwrap();
    let transparent = crate::icon_cache::RawIcon {
        width: 1,
        height: 1,
        pixels: std::sync::Arc::from([0, 0, 0, 0]),
    };
    modify.image = Some(transparent.clone());
    store.apply(modify, 1234, path.into());
    assert_eq!(store.visible_icons()[0].image.as_ref(), Some(&transparent));
    let delete = parse_shell_tray_data(&packet(NIM_DELETE, 0)).unwrap();
    store.apply(delete, 1234, path.into());
    assert_eq!(store.visible_icons(), [] as [LiveTrayIcon; 0]);
    assert!(
        store
            .observed_pin_keys()
            .contains(r"path:c:\apps\tray.exe|7")
    );
    store.clear();
    assert!(store.observed_pin_keys().is_empty());
}

#[cfg(not(feature = "store"))]
#[test]
fn validation_probes_run_without_the_store_lock_and_prune_dead_icons() {
    use std::cell::Cell;
    use std::sync::Mutex;

    let mut store = LiveTrayStore::default();
    store.apply(
        parse_shell_tray_data(&build_shell_tray_packet(PacketSpec {
            message: NIM_ADD,
            hwnd: 0x1000,
            uid: 7,
            flags: NIF_MESSAGE,
            callback_message: 0x8001,
            ..Default::default()
        }))
        .unwrap(),
        1234,
        r"C:\Apps\Tray.exe".into(),
    );
    let store = Mutex::new(store);

    let probed = Cell::new(0);
    let icons = validated_visible_icons(&store, |candidate| {
        probed.set(probed.get() + 1);
        assert!(
            store.try_lock().is_ok(),
            "liveness probes must run without the store lock"
        );
        assert_eq!(candidate.hwnd, 0x1000);
        false
    });
    assert_eq!(probed.get(), 1);
    assert_eq!(icons, [] as [LiveTrayIcon; 0]);
    let remaining = store.lock().unwrap().visible_icons();
    assert_eq!(remaining, [] as [LiveTrayIcon; 0]);
}

#[cfg(not(feature = "store"))]
#[test]
fn a_registration_replaced_after_the_check_survives_pruning() {
    let mut store = LiveTrayStore::default();
    let packet = |hwnd| {
        build_shell_tray_packet(PacketSpec {
            message: NIM_ADD,
            hwnd,
            uid: 7,
            flags: NIF_MESSAGE,
            callback_message: 0x8001,
            ..Default::default()
        })
    };
    store.apply(
        parse_shell_tray_data(&packet(0x1000)).unwrap(),
        1234,
        r"C:\Apps\Tray.exe".into(),
    );
    let candidates = store.validation_candidates();
    // The HWND is recycled and re-registered by another process before the
    // earlier check's result is applied.
    store.apply(
        parse_shell_tray_data(&packet(0x1000)).unwrap(),
        5678,
        r"C:\Apps\New.exe".into(),
    );
    store.prune_failed(&candidates);
    let icons = store.visible_icons();
    assert_eq!(icons.len(), 1);
    assert_eq!(icons[0].pid, 5678);
}

#[test]
#[cfg(not(feature = "store"))]
fn failed_update_posts_prune_only_the_attempted_subscription() {
    // hwnd 1 failed with its current message, hwnd 2 failed but was
    // re-subscribed with a newer message while the post was in flight, hwnd 3
    // delivered, and hwnd 4 was never registered.
    let mut targets = std::collections::HashMap::from([(1usize, 10u32), (2, 20), (3, 30)]);
    spy::retain_delivered(&mut targets, &[(1, 10), (2, 21), (4, 40)]);
    assert_eq!(targets, std::collections::HashMap::from([(2, 20), (3, 30)]));
}

#[test]
fn a_reused_hicon_can_publish_different_pixels() {
    let mut store = LiveTrayStore::default();
    let packet = |message| {
        parse_shell_tray_data(&build_shell_tray_packet(PacketSpec {
            message,
            flags: NIF_ICON,
            hwnd: 0x1000,
            uid: 7,
            icon_handle: 42,
            ..Default::default()
        }))
        .unwrap()
    };
    let image = |pixel| crate::icon_cache::RawIcon {
        width: 1,
        height: 1,
        pixels: std::sync::Arc::from([pixel, 0, 0, 255]),
    };
    let mut add = packet(NIM_ADD);
    add.image = Some(image(12));
    store.apply(add, 1234, String::new());
    let mut modify = packet(NIM_MODIFY);
    assert_eq!(modify.icon_handle, Some(42));
    modify.image = Some(image(34));
    store.apply(modify, 1234, String::new());
    assert_eq!(store.visible_icons()[0].image, Some(image(34)));
}

#[cfg(not(feature = "store"))]
#[test]
fn startup_wait_ends_on_readiness_budget_or_stop() {
    use std::time::Duration;

    // Keep waiting while the shell is still initializing.
    assert!(spy::startup_should_wait(Duration::ZERO, false, false));
    // Stop as soon as the taskbar content exists.
    assert!(!spy::startup_should_wait(Duration::ZERO, true, false));
    // A dock stop must abort the wait immediately.
    assert!(!spy::startup_should_wait(Duration::ZERO, false, true));
    // The budget is bounded and fail-open at the deadline.
    assert!(spy::startup_should_wait(
        spy::STARTUP_SHELL_WAIT_MAX
            .checked_sub(Duration::from_millis(1))
            .expect("the startup wait budget is non-zero"),
        false,
        false
    ));
    assert!(!spy::startup_should_wait(
        spy::STARTUP_SHELL_WAIT_MAX,
        false,
        false
    ));
}

#[test]
fn updates_report_only_changed_registration_fields_and_pixels() {
    let mut store = LiveTrayStore::default();
    let event = |message| {
        parse_shell_tray_data(&build_shell_tray_packet(PacketSpec {
            message,
            flags: NIF_ICON | NIF_TIP | NIF_MESSAGE | NIF_STATE,
            hwnd: 0x1000,
            uid: 7,
            icon_handle: 42,
            callback_message: 0x8001,
            tooltip: Some("status"),
            state: Some((0, NIS_HIDDEN)),
            ..Default::default()
        }))
        .unwrap()
    };
    let image = |pixel| crate::icon_cache::RawIcon {
        width: 1,
        height: 1,
        pixels: std::sync::Arc::from([pixel, 0, 0, 255]),
    };
    let mut add = event(NIM_ADD);
    add.image = Some(image(12));
    assert!(store.apply(add, 1234, String::new()));

    let mut same = event(NIM_MODIFY);
    same.image = Some(image(12));
    assert!(!store.apply(same, 1234, String::new()));

    let mut different = event(NIM_MODIFY);
    different.image = Some(image(34));
    assert!(store.apply(different, 1234, String::new()));
    let mut tooltip = event(NIM_MODIFY);
    tooltip.tooltip = Some("new status".into());
    assert!(store.apply(tooltip, 1234, String::new()));
    let mut hidden = event(NIM_MODIFY);
    hidden.hidden = Some(true);
    assert!(store.apply(hidden, 1234, String::new()));
    assert!(store.apply(event(NIM_DELETE), 1234, String::new()));
    assert!(!store.apply(event(NIM_DELETE), 1234, String::new()));
}

#[test]
fn changing_a_sender_path_records_the_new_pin_keys() {
    let mut store = LiveTrayStore::default();
    let event = |message| {
        parse_shell_tray_data(&build_shell_tray_packet(PacketSpec {
            message,
            hwnd: 0x1000,
            uid: 7,
            ..Default::default()
        }))
        .unwrap()
    };
    assert!(store.apply(event(NIM_ADD), 1234, r"C:\Apps\First.exe".into()));
    assert!(!store.apply(event(NIM_MODIFY), 1234, r"C:\Apps\First.exe".into()));
    assert!(store.apply(event(NIM_MODIFY), 5678, r"C:\Apps\Second.exe".into()));
    let keys = store.observed_pin_keys();
    assert!(keys.contains(r"path:c:\apps\first.exe|7"));
    assert!(keys.contains(r"path:c:\apps\second.exe|7"));
}
