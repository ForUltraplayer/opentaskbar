mod frosted_tests;

use super::{
    BorderStyle, MENU_LABEL_SHORTCUT_GAP_DIPS, MENU_MAX_H_DIPS, MENU_MAX_W_DIPS, MENU_W_DIPS,
    MenuAnchor, MenuCloseAction, MenuEdge, MenuEntry, MenuIcon, MenuKeyAction, MenuWheelTarget,
    MenuWndProcGuard, NATIVE_SYS_COMMAND_FLAG, PAD_X_DIPS, SUBMENU_HOVER_GRACE_MS,
    capped_viewport_height_px, clamp_scroll_y, compute_menu_width_dips,
    compute_menu_width_dips_with, compute_popup_origin, create_menu_formats, encode_native_command,
    estimate_text_width_dips, has_renderer, hit_row_index, keyboard_step, measure_entries,
    measure_text_width_dwrite, menu_close_action, menu_key_action, menu_keyboard_target,
    menu_max_width_dips, menu_monitor_point, menu_wheel_target, pt_in_rect, screen_row_rect,
    scroll_y_for_row, selectable_indices, should_close_submenu, show_popup_menu_at_point,
    submenu_should_close_on_scroll, take_explicit_menu_origin, to_app_icon,
    visible_row_bounds_dips, wheel_scroll_delta_px, with_explicit_menu_origin,
};
use crate::win32::MonitorInfo;
use opentaskbar_core::placement::ScreenRect;
use opentaskbar_design::icons::AppIcon;
use windows::Win32::Foundation::RECT as WinRect;

use windows_sys::Win32::Foundation::{POINT, RECT};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_LEFT, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SPACE,
    VK_UP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{WM_CLOSE, WM_KEYDOWN, WM_PAINT};

fn test_work_area(monitor: &MonitorInfo) -> ScreenRect {
    ScreenRect {
        left: monitor.left,
        top: monitor.top,
        right: monitor.right,
        bottom: monitor.bottom,
    }
}

#[test]
fn pointer_hover_does_not_hide_keyboard_focus() {
    assert_eq!(super::menu_row_emphasis(0, Some(0), Some(1)), (true, false));
    assert_eq!(super::menu_row_emphasis(1, Some(0), Some(1)), (true, true));
    assert_eq!(
        super::menu_row_emphasis(2, Some(0), Some(1)),
        (false, false)
    );
    assert_eq!(super::menu_row_emphasis(0, Some(0), None), (true, false));
}

#[test]
fn wndproc_guard_rejects_same_hwnd_reentry_and_allows_others() {
    let first = MenuWndProcGuard::try_enter(0x1234).expect("first entry");
    assert!(MenuWndProcGuard::try_enter(0x1234).is_none());
    let other = MenuWndProcGuard::try_enter(0x5678).expect("different HWND");
    drop(first);
    let again = MenuWndProcGuard::try_enter(0x1234).expect("released HWND");
    drop(other);
    drop(again);
}

#[test]
fn measure_entries_marks_separators_and_hit_testing_is_half_open() {
    use super::MenuEntry;
    let (w, h, rects) = measure_entries(
        &[
            MenuEntry::item(1, super::MenuIcon::Search, "a"),
            MenuEntry::Separator,
        ],
        256.0,
        1.0,
    );
    assert_eq!(w, 256);
    assert!(h > 32);
    assert_eq!(rects.len(), 2);
    assert!(rects[0].is_some());
    assert!(rects[1].is_none());
    let rc = rects[0].unwrap();
    assert!(pt_in_rect(&rc, rc.left, rc.top));
    assert!(!pt_in_rect(&rc, rc.right, rc.top));
    assert!(!pt_in_rect(&rc, rc.left, rc.bottom));
}

#[test]
fn no_icon_entries_hit_test_and_keep_label_alignment() {
    // A no-icon row occupies exactly the same geometry as a glyph row, so its
    // label starts at the same left inset and hit-testing behaves identically.
    let glyph = MenuEntry::item(1, MenuIcon::Search, "Glyph");
    let no_icon = MenuEntry::item(2, MenuIcon::None, "None");
    let (w, _h, rects) = measure_entries(&[glyph, no_icon], 256.0, 1.0);
    assert_eq!(w, 256);
    assert_eq!(rects.len(), 2);
    let (Some(first), Some(second)) = (rects[0], rects[1]) else {
        panic!("both rows must be selectable");
    };
    assert_eq!(first.right - first.left, second.right - second.left);
    assert_eq!(first.bottom - first.top, second.bottom - second.top);
    assert_eq!(second.top, first.bottom);
    let rc = second;
    assert!(pt_in_rect(&rc, rc.left + 36, rc.top + 4));
    assert_eq!(to_app_icon(MenuIcon::None), None);
    assert_eq!(
        selectable_indices(&[MenuEntry::item(1, MenuIcon::None, "x")]),
        vec![0]
    );
}

#[test]
fn app_entry_carries_its_own_image_when_supplied() {
    let bgra: std::sync::Arc<[u8]> = std::sync::Arc::from(vec![255u8; 4 * 32 * 32]);
    let image = super::MenuBitmap::new(32, 32, bgra.clone());
    assert!(image.is_usable());
    let entry = MenuEntry::item_with_image(7, MenuIcon::None, Some(image.clone()), "My App");
    let MenuEntry::Item {
        icon,
        image: got,
        label,
        ..
    } = entry
    else {
        panic!("app row must be an item");
    };
    assert_eq!(icon, MenuIcon::None);
    assert_eq!(label, "My App");
    let got = got.expect("app image must be threaded through");
    assert_eq!((got.width, got.height), (32, 32));
    assert_eq!(got.bgra.len(), bgra.len());

    // A malformed image is treated as absent rather than drawn as garbage.
    let bad_bytes: std::sync::Arc<[u8]> = std::sync::Arc::from(vec![0u8; 4]);
    let bad = super::MenuBitmap::new(32, 32, bad_bytes);
    assert!(!bad.is_usable());
    let entry = MenuEntry::item_with_image(8, MenuIcon::None, Some(bad), "Bad App");
    let MenuEntry::Item { image, .. } = entry else {
        panic!("app row must be an item");
    };
    assert!(image.is_some_and(|img| !img.is_usable()));
}

#[test]
fn async_menu_icon_updates_populate_root_and_submenu_items_without_affecting_others() {
    let good_bgra: std::sync::Arc<[u8]> = std::sync::Arc::from(vec![255u8; 4 * 32 * 32]);
    let good = super::MenuBitmap::new(32, 32, good_bgra);
    let bad = super::MenuBitmap::new(32, 32, vec![0u8; 4]);

    let mut entries = vec![
        MenuEntry::item(10, MenuIcon::None, "New chat"),
        MenuEntry::Separator,
        MenuEntry::submenu(
            MenuIcon::Layers,
            "Recent",
            vec![
                MenuEntry::item(11, MenuIcon::None, "Chat 1"),
                MenuEntry::item(12, MenuIcon::None, "Chat 2"),
            ],
        ),
    ];

    assert!(!super::apply_menu_icon_updates(
        &mut entries,
        &[(999, good.clone())]
    ));
    assert!(!super::apply_menu_icon_updates(&mut entries, &[(10, bad)]));
    assert!(super::apply_menu_icon_updates(
        &mut entries,
        &[(10, good.clone()), (11, good.clone())],
    ));

    let MenuEntry::Item { image: top_img, .. } = &entries[0] else {
        panic!("top-level task must stay an item");
    };
    assert!(top_img.as_ref().is_some_and(super::MenuBitmap::is_usable));

    let MenuEntry::Submenu { items, .. } = &entries[2] else {
        panic!("category must stay a submenu");
    };
    let MenuEntry::Item { image: sub0, .. } = &items[0] else {
        panic!("first submenu child must be an item");
    };
    let MenuEntry::Item { image: sub1, .. } = &items[1] else {
        panic!("second submenu child must be an item");
    };
    assert!(sub0.as_ref().is_some_and(super::MenuBitmap::is_usable));
    assert!(sub1.is_none());
}

#[test]
fn menu_item_image_rect_centers_in_icon_column_and_snaps_across_dpis() {
    for dpi in [1.0_f32, 1.25, 1.5, 2.0] {
        let rc = super::menu_item_image_rect(5.0, 10.0, 42.0, dpi);
        let side = rc.right - rc.left;
        assert!((side - (rc.bottom - rc.top)).abs() < 1e-3);
        // Must fit cleanly inside the 24 DIP icon column [5+6, 5+30] and never overlap text at 5+36.
        assert!(rc.left >= 5.0 + 6.0 - 1.0 / dpi);
        assert!(rc.right <= 5.0 + 30.0 + 1.0 / dpi);
        assert!(rc.right < 5.0 + 36.0);
        // Physical pixel snapping: coordinates * dpi are whole numbers.
        assert!(((rc.left * dpi) - (rc.left * dpi).round()).abs() < 1e-3);
        assert!(((rc.top * dpi) - (rc.top * dpi).round()).abs() < 1e-3);
        assert!(((side * dpi) - (side * dpi).round()).abs() < 1e-3);
    }
}

#[test]
fn native_commands_encode_system_flag_without_losing_the_id() {
    let app = encode_native_command(42, false);
    let sys = encode_native_command(0xF020, true);
    assert_eq!(app, 42);
    assert_ne!(sys & NATIVE_SYS_COMMAND_FLAG, 0);
    assert_eq!(sys & !NATIVE_SYS_COMMAND_FLAG, 0xF020);
}

#[test]
fn native_menu_nested_popups_become_submenus_and_keep_system_flag() {
    use super::{NativeMenuNode, build_native_entries};
    let nodes = vec![
        NativeMenuNode::Command {
            id: 1,
            label: "Open".into(),
            system: false,
        },
        NativeMenuNode::Separator,
        NativeMenuNode::Popup {
            label: "File".into(),
            children: vec![
                NativeMenuNode::Command {
                    id: 7,
                    label: "Save".into(),
                    system: false,
                },
                NativeMenuNode::Popup {
                    label: "Recent".into(),
                    children: vec![NativeMenuNode::Command {
                        id: 0xF060,
                        label: "Close".into(),
                        system: true,
                    }],
                },
            ],
        },
    ];
    let entries = build_native_entries(nodes);
    assert_eq!(entries.len(), 3);
    assert!(matches!(entries[1], MenuEntry::Separator));
    let MenuEntry::Item { id, .. } = entries[0] else {
        panic!("flat command must stay an item");
    };
    assert_eq!(id, encode_native_command(1, false));
    let MenuEntry::Submenu { label, items, .. } = &entries[2] else {
        panic!("popup must become a submenu");
    };
    assert_eq!(label, "File");
    assert_eq!(items.len(), 2);
    let MenuEntry::Submenu { items: nested, .. } = &items[1] else {
        panic!("nested popup must become a nested submenu");
    };
    let MenuEntry::Item { id, .. } = nested[0] else {
        panic!("nested command must stay an item");
    };
    assert_eq!(id, encode_native_command(0xF060, true));
}

#[test]
fn native_menu_item_budget_is_bounded() {
    use super::{NATIVE_MENU_MAX_ITEMS, NativeMenuNode, build_native_entries};
    let nodes = (0..NATIVE_MENU_MAX_ITEMS + 40)
        .map(|i| NativeMenuNode::Command {
            id: i as u32,
            label: format!("Item {i}"),
            system: false,
        })
        .collect();
    let entries = build_native_entries(nodes);
    assert_eq!(entries.len(), NATIVE_MENU_MAX_ITEMS);
}

#[test]
fn native_menu_depth_cap_hoists_deep_commands() {
    use super::{NATIVE_MENU_MAX_DEPTH, NativeMenuNode, build_native_entries};
    let mut node = NativeMenuNode::Command {
        id: 9,
        label: "Deep".into(),
        system: false,
    };
    for level in 0..NATIVE_MENU_MAX_DEPTH + 2 {
        node = NativeMenuNode::Popup {
            label: format!("Level {level}"),
            children: vec![node],
        };
    }
    let entries = build_native_entries(vec![node]);
    // Once the depth cap is reached the nested popups are hoisted rather than
    // dropped, so the command is still reachable.
    let mut current = &entries;
    loop {
        if current.len() != 1 {
            break;
        }
        match &current[0] {
            MenuEntry::Submenu { items, .. } => current = items,
            MenuEntry::Item { id, .. } => {
                assert_eq!(*id, 9);
                return;
            }
            MenuEntry::Separator => panic!("unexpected separator"),
        }
    }
    panic!("deep native command was lost");
}

#[test]
fn submenu_lifetime_keeps_pointer_on_parent_row_or_submenu() {
    let parent = RECT {
        left: 100,
        top: 100,
        right: 356,
        bottom: 400,
    };
    let row = RECT {
        left: 105,
        top: 132,
        right: 351,
        bottom: 164,
    };
    let submenu = RECT {
        left: 354,
        top: 132,
        right: 586,
        bottom: 400,
    };
    let close = |elapsed, pointer| {
        should_close_submenu(
            true,
            elapsed,
            pointer,
            Some(parent),
            Some(row),
            Some(submenu),
            SUBMENU_HOVER_GRACE_MS,
        )
    };

    // Parent row and submenu pane are always safe, regardless of grace.
    assert!(!close(None, Some((200, 148))));
    assert!(!close(None, Some((400, 148))));
    // Half-open rect boundaries: submenu.left is inclusive, row.right is not.
    assert!(!close(None, Some((354, 148))));
    assert!(!close(None, Some((351, 148))));
    // Outside both rects closes immediately, even during grace.
    assert!(close(Some(0), Some((700, 148))));
    // No pointer information cannot keep an orphaned submenu alive.
    assert!(close(Some(0), None));
    // Not open: nothing to close.
    assert!(!should_close_submenu(
        false,
        None,
        Some((700, 148)),
        Some(parent),
        Some(row),
        Some(submenu),
        SUBMENU_HOVER_GRACE_MS,
    ));
}

#[test]
fn submenu_lifetime_grace_covers_parent_padding_gap() {
    let parent = RECT {
        left: 100,
        top: 100,
        right: 356,
        bottom: 400,
    };
    let row = RECT {
        left: 105,
        top: 132,
        right: 351,
        bottom: 164,
    };
    let submenu = RECT {
        left: 354,
        top: 132,
        right: 586,
        bottom: 400,
    };
    // The 3px strip between the row rect and the submenu's left edge is
    // inside the parent pane but in neither hit-test rect.
    let gap = (352, 148);
    assert!(pt_in_rect(&parent, gap.0, gap.1));
    assert!(!pt_in_rect(&row, gap.0, gap.1));
    assert!(!pt_in_rect(&submenu, gap.0, gap.1));
    let close = |elapsed| {
        should_close_submenu(
            true,
            Some(elapsed),
            Some(gap),
            Some(parent),
            Some(row),
            Some(submenu),
            SUBMENU_HOVER_GRACE_MS,
        )
    };
    assert!(!close(0));
    assert!(!close(SUBMENU_HOVER_GRACE_MS));
    assert!(!close(SUBMENU_HOVER_GRACE_MS + 1));
}

#[test]
fn wm_close_ends_the_menu_session_instead_of_destroying_one_pane() {
    assert_eq!(menu_close_action(WM_CLOSE), MenuCloseAction::EndSession);
    assert_eq!(menu_close_action(WM_PAINT), MenuCloseAction::None);
    assert_eq!(menu_close_action(WM_KEYDOWN), MenuCloseAction::None);
}

#[test]
fn keyboard_navigation_skips_separators_and_wraps() {
    let entries = vec![
        MenuEntry::item(1, MenuIcon::Search, "a"),
        MenuEntry::Separator,
        MenuEntry::item(2, MenuIcon::Settings, "b"),
        MenuEntry::submenu(MenuIcon::Folder, "more", vec![]),
    ];
    assert_eq!(selectable_indices(&entries), vec![0, 2, 3]);
    assert_eq!(keyboard_step(&entries, None, 1), Some(0));
    assert_eq!(keyboard_step(&entries, Some(0), 1), Some(2));
    assert_eq!(keyboard_step(&entries, Some(3), 1), Some(0));
    assert_eq!(keyboard_step(&entries, Some(0), -1), Some(3));
    assert_eq!(keyboard_step(&entries, Some(2), -1), Some(0));
    // A stale cursor on a separator is normalised to the nearest row.
    assert_eq!(keyboard_step(&entries, Some(1), 1), Some(2));
    assert_eq!(keyboard_step(&[MenuEntry::Separator], None, 1), None);
}

#[test]
fn keyboard_action_accepts_arrows_enter_space_and_escape() {
    assert_eq!(
        menu_key_action(WM_KEYDOWN, VK_DOWN as usize),
        MenuKeyAction::Down
    );
    assert_eq!(
        menu_key_action(WM_KEYDOWN, VK_UP as usize),
        MenuKeyAction::Up
    );
    assert_eq!(
        menu_key_action(WM_KEYDOWN, VK_LEFT as usize),
        MenuKeyAction::Left
    );
    assert_eq!(
        menu_key_action(WM_KEYDOWN, VK_RIGHT as usize),
        MenuKeyAction::Right
    );
    assert_eq!(
        menu_key_action(WM_KEYDOWN, VK_RETURN as usize),
        MenuKeyAction::Confirm
    );
    assert_eq!(
        menu_key_action(WM_KEYDOWN, VK_SPACE as usize),
        MenuKeyAction::Confirm
    );
    assert_eq!(
        menu_key_action(WM_KEYDOWN, VK_ESCAPE as usize),
        MenuKeyAction::Escape
    );
    assert_eq!(
        menu_key_action(WM_KEYDOWN, VK_END as usize),
        MenuKeyAction::End
    );
    assert_eq!(
        menu_key_action(WM_KEYDOWN, VK_HOME as usize),
        MenuKeyAction::Home
    );
    assert_eq!(
        menu_key_action(WM_KEYDOWN, VK_PRIOR as usize),
        MenuKeyAction::PageUp
    );
    assert_eq!(
        menu_key_action(WM_KEYDOWN, VK_NEXT as usize),
        MenuKeyAction::PageDown
    );
    assert_eq!(
        menu_key_action(WM_PAINT, VK_DOWN as usize),
        MenuKeyAction::Other
    );
}

#[test]
fn screen_row_rect_translates_pane_local_rows() {
    let pane = RECT {
        left: -120,
        top: 40,
        right: 136,
        bottom: 340,
    };
    let row = RECT {
        left: 5,
        top: 32,
        right: 251,
        bottom: 64,
    };
    let screen = screen_row_rect(&pane, &row);
    assert_eq!(screen.left, -115);
    assert_eq!(screen.top, 72);
    assert_eq!(screen.right, 131);
    assert_eq!(screen.bottom, 104);
    assert!(pt_in_rect(&screen, -115, 72));
    assert!(!pt_in_rect(&screen, 131, 72));
}

#[test]
fn new_menu_icons_map_to_expected_app_icons() {
    assert_eq!(to_app_icon(MenuIcon::Bell), Some(AppIcon::Bell));
    assert_eq!(to_app_icon(MenuIcon::Focus), Some(AppIcon::Moon));
    // No-icon rows have no glyph to map.
    assert_eq!(to_app_icon(MenuIcon::None), None);
}

#[test]
fn dynamic_menu_width_expands_for_long_labels_and_shortcuts_without_exceeding_cap() {
    let short = vec![MenuEntry::item(1, MenuIcon::Settings, "Settings")];
    let short_w = compute_menu_width_dips_with(
        &short,
        MENU_W_DIPS,
        MENU_MAX_W_DIPS,
        |t| estimate_text_width_dips(t, 13.0),
        |t| estimate_text_width_dips(t, 11.0),
    );
    assert_eq!(short_w, MENU_W_DIPS);

    let long_tr = vec![
        MenuEntry::item(2, MenuIcon::Refresh, "Windows görev çubuğunu geri yükle"),
        MenuEntry::with_shortcut(3, MenuIcon::Activity, "Görev Yöneticisi", "Ctrl+Shift+Esc"),
    ];
    let long_w = compute_menu_width_dips_with(
        &long_tr,
        MENU_W_DIPS,
        MENU_MAX_W_DIPS,
        |t| estimate_text_width_dips(t, 13.0),
        |t| estimate_text_width_dips(t, 11.0),
    );
    assert!(
        long_w > MENU_W_DIPS && long_w <= MENU_MAX_W_DIPS,
        "expected dynamic width in ({MENU_W_DIPS}, {MENU_MAX_W_DIPS}], got {long_w}"
    );

    let huge = vec![MenuEntry::item(
        4,
        MenuIcon::Settings,
        "An extraordinarily long localized context menu item label that must cap cleanly",
    )];
    let huge_w = compute_menu_width_dips_with(
        &huge,
        MENU_W_DIPS,
        MENU_MAX_W_DIPS,
        |t| estimate_text_width_dips(t, 13.0),
        |t| estimate_text_width_dips(t, 11.0),
    );
    assert_eq!(huge_w, MENU_MAX_W_DIPS);
}

#[test]
fn popup_origin_anchors_above_bottom_dock_with_exact_8dip_gap() {
    let monitor = MonitorInfo {
        handle: 1,
        device_name: "DISPLAY1".to_owned(),
        stable_id: None,
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
        dpi_scale: 1.0,
        is_primary: true,
    };
    let dock_rect = WinRect {
        left: 400,
        top: 1004,
        right: 1520,
        bottom: 1072,
    };
    let menu_w = 280;
    let menu_h = 380;
    let (x, y) = compute_popup_origin(
        POINT { x: 960, y: 1038 },
        menu_w,
        menu_h,
        test_work_area(&monitor),
        1.0,
        Some(MenuAnchor {
            visible_rect: dock_rect,
            edge: Some(MenuEdge::Bottom),
        }),
    );
    assert_eq!(x, 960);
    assert_eq!(
        y + menu_h,
        dock_rect.top - 8,
        "menu bottom {} must sit exactly 8px above dock top {}",
        y + menu_h,
        dock_rect.top
    );

    // High-DPI monitor: gap scales cleanly with canonical DPI.
    let hidpi_monitor = MonitorInfo {
        dpi_scale: 1.5,
        ..monitor.clone()
    };
    let (_, hy) = compute_popup_origin(
        POINT { x: 960, y: 1038 },
        menu_w,
        menu_h,
        test_work_area(&hidpi_monitor),
        1.5,
        Some(MenuAnchor {
            visible_rect: dock_rect,
            edge: Some(MenuEdge::Bottom),
        }),
    );
    assert_eq!(
        hy + menu_h,
        dock_rect.top - 12,
        "HiDPI menu bottom {} must sit exactly 12px above dock top {}",
        hy + menu_h,
        dock_rect.top
    );

    // Top, left, and right edge docks anchor outside their respective edges.
    let top_dock = WinRect {
        left: 400,
        top: 8,
        right: 1520,
        bottom: 76,
    };
    let (_, top_y) = compute_popup_origin(
        POINT { x: 960, y: 40 },
        menu_w,
        menu_h,
        test_work_area(&monitor),
        1.0,
        Some(MenuAnchor {
            visible_rect: top_dock,
            edge: Some(MenuEdge::Top),
        }),
    );
    assert_eq!(top_y, top_dock.bottom + 8);

    let left_dock = WinRect {
        left: 8,
        top: 200,
        right: 76,
        bottom: 880,
    };
    let (left_x, _) = compute_popup_origin(
        POINT { x: 40, y: 540 },
        menu_w,
        menu_h,
        test_work_area(&monitor),
        1.0,
        Some(MenuAnchor {
            visible_rect: left_dock,
            edge: Some(MenuEdge::Left),
        }),
    );
    assert_eq!(left_x, left_dock.right + 8);

    let right_dock = WinRect {
        left: 1844,
        top: 200,
        right: 1912,
        bottom: 880,
    };
    let (right_x, _) = compute_popup_origin(
        POINT { x: 1878, y: 540 },
        menu_w,
        menu_h,
        test_work_area(&monitor),
        1.0,
        Some(MenuAnchor {
            visible_rect: right_dock,
            edge: Some(MenuEdge::Right),
        }),
    );
    assert_eq!(right_x + menu_w, right_dock.left - 8);
}

#[test]
fn popup_origin_compact_bottom_left_dock_across_dpis_never_jumps_right() {
    for dpi in [1.0_f32, 1.25, 1.5, 2.0] {
        let monitor = MonitorInfo {
            handle: 1,
            device_name: "DISPLAY1".to_owned(),
            stable_id: None,
            left: 0,
            top: 0,
            right: (1920.0 * dpi).round() as i32,
            bottom: (1080.0 * dpi).round() as i32,
            dpi_scale: dpi,
            is_primary: true,
        };
        let dock_w = (220.0 * dpi).round() as i32;
        let dock_h = (56.0 * dpi).round() as i32;
        let margin_edge = (8.0 * dpi).round() as i32;
        let visible_rect = WinRect {
            left: margin_edge,
            top: monitor.bottom - margin_edge - dock_h,
            right: margin_edge + dock_w,
            bottom: monitor.bottom - margin_edge,
        };
        let menu_w = (280.0 * dpi).round() as i32;
        let menu_h = (320.0 * dpi).round() as i32;
        let expected_gap = (8.0 * dpi).round() as i32;
        let anchor = Some(MenuAnchor {
            visible_rect,
            edge: Some(MenuEdge::Bottom),
        });

        // Cursor near the left end of the compact dock: x stays at cursor and never jumps
        // to `dock_rect.right + gap`.
        let cursor_left = POINT {
            x: margin_edge + (60.0 * dpi).round() as i32,
            y: visible_rect.top + dock_h / 2,
        };
        let (x, y) = compute_popup_origin(
            cursor_left,
            menu_w,
            menu_h,
            test_work_area(&monitor),
            dpi,
            anchor,
        );
        assert_eq!(x, cursor_left.x, "dpi={dpi}: x must stay at cursor");
        assert_ne!(
            x,
            visible_rect.right + expected_gap,
            "dpi={dpi}: bottom-left dock must never jump to dock_rect.right + gap"
        );
        assert_eq!(
            visible_rect.top - (y + menu_h),
            expected_gap,
            "dpi={dpi}: gap above visible_rect.top must equal 8 * dpi"
        );

        // Cursor near the right monitor edge: flips left to `cursor.x - menu_w`.
        let cursor_right = POINT {
            x: monitor.right - (40.0 * dpi).round() as i32,
            y: visible_rect.top + dock_h / 2,
        };
        let (rx, ry) = compute_popup_origin(
            cursor_right,
            menu_w,
            menu_h,
            test_work_area(&monitor),
            dpi,
            anchor,
        );
        assert_eq!(
            rx,
            cursor_right.x - menu_w,
            "dpi={dpi}: x must flip left when cursor + menu_w exceeds work_right - margin"
        );
        assert_eq!(
            visible_rect.top - (ry + menu_h),
            expected_gap,
            "dpi={dpi}: gap above visible_rect.top must equal 8 * dpi on right-edge flip"
        );
    }
}

#[test]
fn popup_origin_without_anchor_opens_at_cursor_and_flips_near_edges() {
    let monitor = MonitorInfo {
        handle: 1,
        device_name: "DISPLAY1".to_owned(),
        stable_id: None,
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
        dpi_scale: 1.0,
        is_primary: true,
    };
    let menu_w = 280;
    let menu_h = 340;

    let cursor = POINT { x: 520, y: 310 };
    assert_eq!(
        compute_popup_origin(cursor, menu_w, menu_h, test_work_area(&monitor), 1.0, None),
        (520, 310)
    );

    let no_edge_anchor = Some(MenuAnchor {
        visible_rect: WinRect {
            left: 0,
            top: 1000,
            right: 1920,
            bottom: 1080,
        },
        edge: None,
    });
    assert_eq!(
        compute_popup_origin(
            cursor,
            menu_w,
            menu_h,
            test_work_area(&monitor),
            1.0,
            no_edge_anchor,
        ),
        (520, 310)
    );

    let corner = POINT { x: 1850, y: 980 };
    assert_eq!(
        compute_popup_origin(corner, menu_w, menu_h, test_work_area(&monitor), 1.0, None),
        (1850 - menu_w, 980 - menu_h)
    );

    // Narrow/short monitor smaller than menu: clamps safely without panicking.
    let tiny = MonitorInfo {
        right: 200,
        bottom: 200,
        ..monitor
    };
    assert_eq!(
        compute_popup_origin(
            POINT { x: 150, y: 150 },
            menu_w,
            menu_h,
            test_work_area(&tiny),
            1.0,
            None,
        ),
        (8, 8)
    );
}

#[test]
fn explicit_menu_origin_uses_one_point_for_monitor_and_alignment() {
    let anchor = MenuAnchor {
        visible_rect: WinRect {
            left: -100,
            top: 1000,
            right: 400,
            bottom: 1060,
        },
        edge: Some(MenuEdge::Bottom),
    };
    // A pill on another monitor must not decide which work area we query:
    // the clicked point does.
    let point = POINT { x: 2500, y: 320 };
    let probed = menu_monitor_point(point, Some(anchor));
    assert_eq!((probed.x, probed.y), (point.x, point.y));
    assert_eq!(
        (
            menu_monitor_point(point, None).x,
            menu_monitor_point(point, None).y
        ),
        (point.x, point.y)
    );
}

#[test]
fn explicit_menu_origin_is_scoped_and_consumed_by_one_menu() {
    let point = POINT { x: 123, y: 456 };
    let anchor = MenuAnchor {
        visible_rect: WinRect {
            left: 100,
            top: 900,
            right: 360,
            bottom: 968,
        },
        edge: Some(MenuEdge::Bottom),
    };
    with_explicit_menu_origin(point, Some(anchor), || {
        let origin = take_explicit_menu_origin().expect("explicit origin");
        assert_eq!((origin.point.x, origin.point.y), (123, 456));
        assert_eq!(origin.anchor.map(|a| a.edge), Some(Some(MenuEdge::Bottom)));
        assert!(
            take_explicit_menu_origin().is_none(),
            "a menu consumes the pending origin exactly once"
        );
    });
    assert!(
        take_explicit_menu_origin().is_none(),
        "scoped override must not leak to later menus"
    );
}

#[test]
fn explicit_point_show_api_keeps_the_legacy_anchor_wrapper_signature() {
    type ShowAt =
        fn(usize, bool, &[MenuEntry], BorderStyle, Option<MenuAnchor>, POINT) -> Option<u32>;
    type ShowWithAnchor =
        fn(usize, bool, &[MenuEntry], BorderStyle, Option<MenuAnchor>) -> Option<u32>;
    let _show_at: ShowAt = show_popup_menu_at_point;
    let _show_with_anchor: ShowWithAnchor = super::show_popup_menu_with_anchor;
}

#[test]
fn blank_pane_is_rejected_without_a_renderer() {
    assert!(!has_renderer(false, false));
    assert!(has_renderer(true, false));
    assert!(has_renderer(false, true));
    assert!(has_renderer(true, true));

    let src = include_str!("input.rs");
    assert!(
        src.contains("monitor_work_area_at(monitor_point.x, monitor_point.y)"),
        "monitor selection must use the explicit menu point"
    );
    assert!(
        !src.contains("anchor.visible_rect.left + anchor.visible_rect.right"),
        "work area must no longer come from the pill anchor center"
    );
    assert!(
        src.contains("if !has_renderer(") && src.contains("DestroyWindow(hwnd)"),
        "a pane without D2D/DWrite must be destroyed instead of shown"
    );
}

#[test]
fn turkish_menu_strings_fit_with_zero_truncation() {
    let entries = vec![
        MenuEntry::item(1, MenuIcon::Refresh, "Windows görev çubuğunu geri yükle"),
        MenuEntry::with_shortcut(2, MenuIcon::Activity, "Görev Yöneticisi", "Ctrl+Shift+Esc"),
        MenuEntry::with_shortcut(3, MenuIcon::Monitor, "Masaüstünü göster", "Win+D"),
    ];
    let max_w = menu_max_width_dips();
    let width = compute_menu_width_dips(&entries, MENU_W_DIPS, max_w);
    assert!(
        width >= MENU_W_DIPS && width <= max_w,
        "width {width} out of [{MENU_W_DIPS}, {max_w}]"
    );

    if let Some(fmts) = create_menu_formats() {
        let content_w = width - PAD_X_DIPS * 2.0 - 36.0 - 10.0;
        for entry in &entries {
            if let MenuEntry::Item {
                label, shortcut, ..
            } = entry
            {
                let label_w = measure_text_width_dwrite(&fmts.dwrite, &fmts.text_fmt, label)
                    .expect("DirectWrite label measurement");
                let needed = match shortcut.as_deref() {
                    Some(sc) if !sc.is_empty() => {
                        let sc_w = measure_text_width_dwrite(&fmts.dwrite, &fmts.hint_fmt, sc)
                            .expect("DirectWrite shortcut measurement");
                        label_w + MENU_LABEL_SHORTCUT_GAP_DIPS + sc_w
                    }
                    _ => label_w,
                };
                assert!(
                    needed <= content_w,
                    "Turkish entry {label:?} ({shortcut:?}) needs {needed} DIPs > available {content_w} DIPs (menu width {width})"
                );
            }
        }
    }
}

#[test]
fn viewport_height_is_capped_by_dip_limit_and_monitor_work_area() {
    // Tall menu on a normal monitor: the DIP cap wins.
    assert_eq!(
        capped_viewport_height_px(1_200, 1_040, 8, 1.0),
        MENU_MAX_H_DIPS as i32
    );
    // Short menu: full content height is kept (no needless empty space).
    assert_eq!(capped_viewport_height_px(320, 1_040, 8, 1.0), 320);
    // Monitor shorter than the cap: the work area wins.
    assert_eq!(capped_viewport_height_px(1_200, 400, 8, 1.0), 384);
    // The cap scales with DPI so its on-screen size stays constant.
    assert_eq!(
        capped_viewport_height_px(2_000, 2_160, 16, 2.0),
        (MENU_MAX_H_DIPS * 2.0) as i32
    );
    // Degenerate geometry never yields a zero-height HWND.
    assert_eq!(capped_viewport_height_px(0, 0, 0, 1.0), 1);
}

#[test]
fn wheel_scroll_is_row_aligned_and_clamped_to_content() {
    assert_eq!(wheel_scroll_delta_px(120, 40), -40);
    assert_eq!(wheel_scroll_delta_px(-120, 40), 40);
    assert_eq!(wheel_scroll_delta_px(240, 40), -80);
    assert_eq!(wheel_scroll_delta_px(1, 40), 0);

    assert_eq!(clamp_scroll_y(-5, 1_000, 600), 0);
    assert_eq!(clamp_scroll_y(500, 1_000, 600), 400);
    assert_eq!(clamp_scroll_y(900, 1_000, 600), 400);
    assert_eq!(clamp_scroll_y(120, 300, 600), 0);
}

#[test]
fn scrolling_a_submenu_keeps_it_open_but_scrolling_its_root_closes_it() {
    assert!(submenu_should_close_on_scroll(false, true));
    assert!(!submenu_should_close_on_scroll(true, true));
    assert!(!submenu_should_close_on_scroll(false, false));
}

#[test]
fn wheel_input_targets_the_popup_under_the_pointer() {
    let root = RECT {
        left: 100,
        top: 100,
        right: 300,
        bottom: 400,
    };
    let submenu = RECT {
        left: 300,
        top: 120,
        right: 500,
        bottom: 320,
    };
    assert_eq!(
        menu_wheel_target((350, 200), root, Some(submenu)),
        Some(MenuWheelTarget::Submenu)
    );
    assert_eq!(
        menu_wheel_target((200, 200), root, Some(submenu)),
        Some(MenuWheelTarget::Root)
    );
    assert_eq!(menu_wheel_target((50, 50), root, Some(submenu)), None);
}

#[test]
fn scrolling_and_end_key_reach_the_last_row_of_a_tall_menu() {
    let entries: Vec<MenuEntry> = (0..24)
        .map(|i| MenuEntry::item(i, MenuIcon::None, format!("Item {i}")))
        .collect();
    let (w, content_h, rects) = measure_entries(&entries, 256.0, 1.0);
    assert_eq!(w, 256);
    let viewport_h = capped_viewport_height_px(content_h, 768, 8, 1.0);
    assert!(
        viewport_h < content_h,
        "the test menu must actually overflow"
    );
    let pad_y = 5;

    // End selects the last selectable row and scrolls it fully into view.
    let last = menu_keyboard_target(&entries, Some(0), MenuKeyAction::End, 8).expect("last row");
    assert_eq!(last, entries.len() - 1);
    let scroll_y = clamp_scroll_y(
        scroll_y_for_row(&rects[last].expect("last row rect"), 0, viewport_h, pad_y),
        content_h,
        viewport_h,
    );
    assert_eq!(scroll_y, content_h - viewport_h);
    let visible = rects[last]
        .and_then(|rc| {
            visible_row_bounds_dips(
                rc.top as f32,
                rc.bottom as f32,
                scroll_y as f32,
                viewport_h as f32,
            )
        })
        .expect("last row must be visible");
    assert!(visible.1 <= viewport_h as f32 && visible.0 >= 0.0);

    // A wheel notch moves one snapped row; repeated notches stop at the bottom.
    let row_h = 32;
    let mut scroll = 0;
    for _ in 0..100 {
        scroll = clamp_scroll_y(
            scroll + wheel_scroll_delta_px(-120, row_h),
            content_h,
            viewport_h,
        );
    }
    assert_eq!(scroll, content_h - viewport_h);
}

#[test]
fn hit_testing_and_painting_share_the_scroll_offset() {
    let entries: Vec<MenuEntry> = (0..20)
        .map(|i| MenuEntry::item(i, MenuIcon::None, format!("Item {i}")))
        .collect();
    let (_, content_h, rects) = measure_entries(&entries, 256.0, 1.0);
    let viewport_h = capped_viewport_height_px(content_h, 400, 8, 1.0);
    let scroll_y = clamp_scroll_y(320, content_h, viewport_h);
    assert_eq!(scroll_y, content_h - viewport_h);

    // The pointer is converted into content space before hit-testing.
    let expected = ((10 + scroll_y - 5) / 32) as usize;
    assert_eq!(
        hit_row_index(&rects, scroll_y, viewport_h, 20, 10),
        Some(expected)
    );
    assert_eq!(hit_row_index(&rects, scroll_y, viewport_h, 20, -1), None);
    assert_eq!(
        hit_row_index(&rects, scroll_y, viewport_h, 20, viewport_h),
        None
    );

    // A row above the viewport is not painted, a visible one is, and their
    // shifted bounds are identical to the hit-test coordinate space.
    assert_eq!(
        visible_row_bounds_dips(5.0, 37.0, 320.0, viewport_h as f32),
        None
    );
    let (top, bottom) = visible_row_bounds_dips(
        rects[10].unwrap().top as f32,
        rects[10].unwrap().bottom as f32,
        scroll_y as f32,
        viewport_h as f32,
    )
    .expect("row 10 is visible");
    assert_eq!(
        (top, bottom),
        (
            (rects[10].unwrap().top - scroll_y) as f32,
            (rects[10].unwrap().bottom - scroll_y) as f32
        )
    );
}

#[test]
fn keyboard_page_home_end_navigation_never_parks_on_a_separator() {
    let mut entries: Vec<MenuEntry> = Vec::new();
    for i in 0..12 {
        if i == 4 || i == 9 {
            entries.push(MenuEntry::Separator);
        }
        entries.push(MenuEntry::item(i, MenuIcon::None, format!("Item {i}")));
    }
    let selectable = selectable_indices(&entries);
    assert_eq!(selectable.first().copied(), Some(0));
    assert_eq!(selectable.last().copied(), Some(13));

    assert_eq!(
        menu_keyboard_target(&entries, None, MenuKeyAction::Home, 4),
        Some(0)
    );
    assert_eq!(
        menu_keyboard_target(&entries, None, MenuKeyAction::End, 4),
        Some(13)
    );
    assert_eq!(
        menu_keyboard_target(&entries, Some(0), MenuKeyAction::PageDown, 4),
        Some(5)
    );
    assert_eq!(
        menu_keyboard_target(&entries, Some(13), MenuKeyAction::PageUp, 4),
        Some(8)
    );
    // Page keys clamp at the ends instead of wrapping over to the other side.
    assert_eq!(
        menu_keyboard_target(&entries, Some(12), MenuKeyAction::PageDown, 4),
        Some(13)
    );
    assert_eq!(
        menu_keyboard_target(&entries, Some(1), MenuKeyAction::PageUp, 4),
        Some(0)
    );
    // Up/Down still wrap and still skip separators.
    assert_eq!(
        menu_keyboard_target(&entries, Some(0), MenuKeyAction::Up, 4),
        Some(13)
    );
    assert_eq!(
        menu_keyboard_target(&entries, Some(13), MenuKeyAction::Down, 4),
        Some(0)
    );
}

#[test]
fn tall_menus_cap_the_viewport_before_placement_and_handle_wheel() {
    let input = include_str!("input.rs");
    let menu = include_str!("../menu.rs");
    let layout = include_str!("layout.rs");
    let paint = include_str!("paint.rs");
    assert!(
        input.contains("compute_menu_layout(") && layout.contains("capped_viewport_height_px("),
        "root menus must cap their viewport before computing placement"
    );
    assert!(
        menu.contains("compute_menu_layout("),
        "submenus must apply the same centralized layout cap"
    );
    assert!(
        input.contains("WM_MOUSEWHEEL") && input.contains("wheel_scroll_delta_px"),
        "wheel scrolling must be handled on menu panes"
    );
    assert!(
        paint.contains("visible_row_bounds_dips") && paint.contains("PushAxisAlignedClip"),
        "painting must skip/clip rows outside the capped viewport"
    );
    assert!(
        menu.contains("const MENU_MAX_H_DIPS"),
        "a single cap constant must exist"
    );
}

#[test]
fn submenu_placement_aligns_with_scrolled_row_and_clamps_minimally() {
    use super::{compute_submenu_placement, visible_row_local_rect};
    use opentaskbar_core::placement::PopupSide;

    let work = ScreenRect {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1040,
    };
    let parent_rect = ScreenRect {
        left: 300,
        top: 200,
        right: 568,
        bottom: 600,
    };
    // Row in unscrolled content coordinates at y = 165..197, scrolled by 64 px
    // (reproducing the Steam "Recently Played" submenu ~60px offset bug).
    let content_row = RECT {
        left: 5,
        top: 165,
        right: 263,
        bottom: 197,
    };
    let scroll_y = 64;
    let visible_local =
        visible_row_local_rect(content_row, false, scroll_y, 400).expect("row is visible");
    assert_eq!(visible_local.top, 101);
    let anchor_screen = ScreenRect {
        left: parent_rect.left + visible_local.left,
        top: parent_rect.top + visible_local.top,
        right: parent_rect.left + visible_local.right,
        bottom: parent_rect.top + visible_local.bottom,
    };

    let placed = compute_submenu_placement(
        parent_rect,
        anchor_screen,
        232,
        180,
        work,
        1.0,
        PopupSide::Right,
    );
    assert_eq!(placed.side, PopupSide::Right);
    assert_eq!(placed.rect.left, parent_rect.right);
    // First row inside submenu (`top + pad_y`) aligns exactly with the visible parent row top.
    assert_eq!(placed.rect.top + 5, anchor_screen.top);

    // Near bottom edge: shift UP by only the exact overflow amount.
    let low_row = ScreenRect {
        left: parent_rect.left + 5,
        top: 960,
        right: parent_rect.right - 5,
        bottom: 992,
    };
    let clamped =
        compute_submenu_placement(parent_rect, low_row, 232, 180, work, 1.0, PopupSide::Right);
    assert_eq!(clamped.rect.bottom, work.bottom - 8);
    assert!(clamped.rect.top >= work.top + 8);
}

#[test]
fn submenu_placement_flips_left_near_right_edge_and_supports_negative_monitors_and_dpi() {
    use super::compute_submenu_placement;
    use opentaskbar_core::placement::PopupSide;

    // Secondary monitor to the left of primary (negative coordinates) at 150% DPI.
    let dpi = 1.5_f32;
    let margin = (8.0 * dpi).round() as i32;
    let pad_y = (5.0 * dpi).round() as i32;
    let work = ScreenRect {
        left: -2880,
        top: -1620,
        right: 0,
        bottom: 0,
    };
    // Parent menu near the right edge of the negative monitor (e.g. Right dock).
    let parent_rect = ScreenRect {
        left: -380,
        top: -900,
        right: -20,
        bottom: -400,
    };
    let anchor_row = ScreenRect {
        left: parent_rect.left + 8,
        top: -760,
        right: parent_rect.right - 8,
        bottom: -712,
    };
    let sub_w = 348;
    let sub_h = 260;

    let placed = compute_submenu_placement(
        parent_rect,
        anchor_row,
        sub_w,
        sub_h,
        work,
        dpi,
        PopupSide::Right,
    );
    assert_eq!(placed.side, PopupSide::Left);
    assert_eq!(placed.rect.right, parent_rect.left);
    assert_eq!(placed.rect.top, anchor_row.top - pad_y);
    assert!(placed.rect.left >= work.left + margin);
    assert!(placed.rect.right <= work.right - margin);

    // Nested submenu opened from a left-flipped submenu inherits Left preference.
    let nested_row = ScreenRect {
        left: placed.rect.left + 8,
        top: placed.rect.top + 48,
        right: placed.rect.right - 8,
        bottom: placed.rect.top + 96,
    };
    let nested =
        compute_submenu_placement(placed.rect, nested_row, sub_w, 200, work, dpi, placed.side);
    assert_eq!(nested.side, PopupSide::Left);
    assert_eq!(nested.rect.right, placed.rect.left);
    assert_eq!(nested.rect.top, nested_row.top - pad_y);
}

#[test]
fn visible_row_local_rect_detects_scrolled_out_rows_and_preserves_footer_rows() {
    use super::visible_row_local_rect;

    let row = RECT {
        left: 5,
        top: 69,
        right: 263,
        bottom: 101,
    };
    let rect_tuple = |r: Option<RECT>| r.map(|rc| (rc.left, rc.top, rc.right, rc.bottom));
    // Visible when scroll_y = 32 (shifted to 37..69 inside 0..200).
    assert_eq!(
        rect_tuple(visible_row_local_rect(row, false, 32, 200)),
        Some((5, 37, 263, 69))
    );
    // Scrolled completely above viewport when scroll_y = 101 (bottom == 0).
    assert_eq!(
        rect_tuple(visible_row_local_rect(row, false, 101, 200)),
        None
    );
    // Scrolled completely below viewport when top >= top_viewport_h.
    let low_row = RECT {
        left: 5,
        top: 250,
        right: 263,
        bottom: 282,
    };
    assert_eq!(
        rect_tuple(visible_row_local_rect(low_row, false, 0, 200)),
        None
    );
    // Footer row is never shifted by scroll_y and always stays visible.
    assert_eq!(
        rect_tuple(visible_row_local_rect(low_row, true, 500, 200)),
        Some((5, 250, 263, 282))
    );
}

#[test]
fn two_section_layout_pins_footer_below_divider_and_skips_empty_top() {
    use super::{compute_menu_layout, hit_row_index_with_sections};

    let top: Vec<MenuEntry> = (0..20)
        .map(|i| MenuEntry::item(100 + i, MenuIcon::None, format!("Task {i}")))
        .collect();
    let footer = vec![
        MenuEntry::item(1, MenuIcon::Plus, "New window"),
        MenuEntry::item(2, MenuIcon::Shield, "Run as admin"),
        MenuEntry::item(3, MenuIcon::Pin, "Pin"),
        MenuEntry::item(4, MenuIcon::Close, "Close"),
        MenuEntry::destructive(5, MenuIcon::Close, "Terminate"),
    ];

    let layout = compute_menu_layout(&top, &footer, 268.0, 500, 8, 1.0);
    assert_eq!(layout.top_count, top.len());
    assert!(layout.divider_y.is_some());
    assert!(layout.footer_h > 0);
    assert!(layout.viewport_h <= 500 - 16);
    assert!(
        layout.top_content_h > layout.top_viewport_h,
        "top section must scroll when overflowing"
    );

    // Footer rows never move regardless of scroll_y.
    let first_footer_rc = layout.row_rects[top.len()].expect("first footer rect");
    assert_eq!(
        hit_row_index_with_sections(
            &layout.row_rects,
            layout.top_count,
            0,
            layout.top_viewport_h,
            layout.viewport_h,
            20,
            first_footer_rc.top + 4,
        ),
        Some(top.len())
    );
    assert_eq!(
        hit_row_index_with_sections(
            &layout.row_rects,
            layout.top_count,
            200,
            layout.top_viewport_h,
            layout.viewport_h,
            20,
            first_footer_rc.top + 4,
        ),
        Some(top.len())
    );
    // Top section hit-testing reflects scroll_y without spilling into the footer.
    assert_eq!(
        hit_row_index_with_sections(
            &layout.row_rects,
            layout.top_count,
            64,
            layout.top_viewport_h,
            layout.viewport_h,
            20,
            10,
        ),
        Some(2)
    );

    // When top section is empty, no empty top region and no divider are created.
    let footer_only = compute_menu_layout(&[], &footer, 268.0, 500, 8, 1.0);
    assert_eq!(footer_only.divider_y, None);
    assert_eq!(footer_only.footer_h, 0);
    assert_eq!(footer_only.top_count, footer.len());
}

#[test]
fn filter_standard_system_commands_uses_command_ids_not_localized_labels() {
    use super::{filter_standard_system_commands, is_standard_window_syscommand};

    // Standard Win32 system commands in Turkish, English, Japanese, and with low-4-bit flags.
    let standard = vec![
        MenuEntry::item(
            encode_native_command(0xF120, true),
            MenuIcon::None,
            "Önceki boyut",
        ),
        MenuEntry::item(encode_native_command(0xF010, true), MenuIcon::None, "Taşı"),
        MenuEntry::item(
            encode_native_command(0xF000, true),
            MenuIcon::None,
            "Pencere büyüklüğünü ayarla",
        ),
        MenuEntry::item(
            encode_native_command(0xF020, true),
            MenuIcon::None,
            "Simge durumuna küçült",
        ),
        MenuEntry::item(
            encode_native_command(0xF032, true),
            MenuIcon::None,
            "最大化",
        ),
        MenuEntry::Separator,
        MenuEntry::item(encode_native_command(0xF060, true), MenuIcon::None, "Close"),
    ];
    assert!(
        filter_standard_system_commands(standard).is_empty(),
        "standard SC_* commands and their orphan separators must all be filtered out"
    );

    // Custom app-added system menu commands (< 0xF000) and app menu bar commands
    // (system == false, even if labeled 'Close') must be preserved.
    let mixed = vec![
        MenuEntry::item(
            encode_native_command(0xF120, true),
            MenuIcon::None,
            "Restore",
        ),
        MenuEntry::Separator,
        MenuEntry::item(
            encode_native_command(0x0100, true),
            MenuIcon::None,
            "Restart Session",
        ),
        MenuEntry::Separator,
        MenuEntry::Separator,
        MenuEntry::submenu(
            MenuIcon::None,
            "File",
            vec![
                MenuEntry::item(encode_native_command(101, false), MenuIcon::None, "New Tab"),
                MenuEntry::item(
                    encode_native_command(0xF060, false),
                    MenuIcon::None,
                    "Close",
                ),
            ],
        ),
        MenuEntry::submenu(
            MenuIcon::None,
            "EmptyAfterFilter",
            vec![MenuEntry::item(
                encode_native_command(0xF060, true),
                MenuIcon::None,
                "Close",
            )],
        ),
        MenuEntry::Separator,
        MenuEntry::item(encode_native_command(0xF060, true), MenuIcon::None, "Close"),
    ];
    assert!(!is_standard_window_syscommand(encode_native_command(
        0x0100, true
    )));
    assert!(!is_standard_window_syscommand(encode_native_command(
        0xF060, false
    )));
    assert!(is_standard_window_syscommand(encode_native_command(
        0xF060, true
    )));

    let kept = filter_standard_system_commands(mixed);
    assert_eq!(
        kept.len(),
        3,
        "expected custom sys cmd, single separator, and File submenu"
    );
    assert!(matches!(&kept[0], MenuEntry::Item { label, .. } if label == "Restart Session"));
    assert!(matches!(&kept[1], MenuEntry::Separator));
    let MenuEntry::Submenu { label, items, .. } = &kept[2] else {
        panic!("expected File submenu to be preserved");
    };
    assert_eq!(label, "File");
    assert_eq!(items.len(), 2);
}

mod native_command_probe {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
        HWND_MESSAGE, MSG, PostQuitMessage, RegisterClassExW, SC_CLOSE, WM_SYSCOMMAND, WM_USER,
        WNDCLASSEXW,
    };

    /// Longest the probe window blocks inside a command, like an app showing a modal dialog.
    pub(super) const BLOCK_LIMIT: Duration = Duration::from_secs(5);
    pub(super) const QUIT: u32 = WM_USER + 1;
    pub(super) static RELEASED: AtomicBool = AtomicBool::new(false);
    pub(super) static HANDLED: AtomicBool = AtomicBool::new(false);

    unsafe extern "system" fn probe_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if msg == WM_SYSCOMMAND && wparam == SC_CLOSE as usize {
            let started = Instant::now();
            while !RELEASED.load(Ordering::SeqCst) && started.elapsed() < BLOCK_LIMIT {
                std::thread::sleep(Duration::from_millis(5));
            }
            HANDLED.store(true, Ordering::SeqCst);
            return 0;
        }
        if msg == QUIT {
            // SAFETY: called on the window's own thread.
            unsafe {
                DestroyWindow(hwnd);
                PostQuitMessage(0);
            }
            return 0;
        }
        // SAFETY: default handling for the probe window.
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    /// Runs a message-only window on its own thread and reports its handle.
    pub(super) fn spawn(ready: std::sync::mpsc::Sender<usize>) -> std::thread::JoinHandle<()> {
        std::thread::spawn(move || {
            let class: Vec<u16> = "OpenTaskbarMenuCommandProbe\0".encode_utf16().collect();
            // SAFETY: plain class registration and window creation on this thread; the class
            // name buffer outlives both calls.
            let hwnd = unsafe {
                let wc = WNDCLASSEXW {
                    cbSize: size_of::<WNDCLASSEXW>() as u32,
                    lpfnWndProc: Some(probe_proc),
                    lpszClassName: class.as_ptr(),
                    ..std::mem::zeroed()
                };
                RegisterClassExW(&raw const wc);
                CreateWindowExW(
                    0,
                    class.as_ptr(),
                    std::ptr::null(),
                    0,
                    0,
                    0,
                    0,
                    0,
                    HWND_MESSAGE,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null(),
                )
            };
            let _ = ready.send(hwnd as usize);
            if hwnd.is_null() {
                return;
            }
            // SAFETY: standard message loop for this thread's window.
            unsafe {
                let mut msg: MSG = std::mem::zeroed();
                while GetMessageW(&raw mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                    DispatchMessageW(&raw const msg);
                }
            }
        })
    }
}

#[test]
fn native_app_commands_do_not_wait_for_the_app() {
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};

    let (ready, handle) = std::sync::mpsc::channel();
    let thread = native_command_probe::spawn(ready);
    let hwnd = handle
        .recv_timeout(Duration::from_secs(5))
        .expect("probe window thread starts");
    assert_ne!(hwnd, 0, "probe window was created");

    let started = Instant::now();
    let queued = super::invoke_native_app_command(
        hwnd,
        NATIVE_SYS_COMMAND_FLAG | windows_sys::Win32::UI::WindowsAndMessaging::SC_CLOSE,
    );
    let elapsed = started.elapsed();
    native_command_probe::RELEASED.store(true, Ordering::SeqCst);
    // SAFETY: posting to the probe window, which stays alive until it handles `QUIT`.
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
            hwnd as windows_sys::Win32::Foundation::HWND,
            native_command_probe::QUIT,
            0,
            0,
        );
    }
    thread.join().expect("probe window thread exits");

    assert!(queued, "the command is queued for the app");
    assert!(
        elapsed < native_command_probe::BLOCK_LIMIT / 5,
        "a busy app must not block the caller (took {elapsed:?})"
    );
    assert!(
        native_command_probe::HANDLED.load(Ordering::SeqCst),
        "the app still receives the command"
    );
}

#[test]
fn menu_entry_and_option_cow_sizes_stay_bounded() {
    use std::borrow::Cow;
    use std::mem::size_of;

    let cow = size_of::<Cow<'static, str>>();
    let opt_cow = size_of::<Option<Cow<'static, str>>>();
    let entry = size_of::<MenuEntry>();
    // String is 24 bytes on 64-bit targets; Option<Cow<'static, str>> can carry
    // an extra tag word if Cow's discriminant consumes the niche.
    assert!(
        cow <= size_of::<String>(),
        "Cow<'static, str> grew to {cow} bytes"
    );
    assert!(
        opt_cow <= cow + size_of::<usize>(),
        "Option<Cow<'static, str>> grew to {opt_cow} bytes (Cow={cow})"
    );
    assert!(
        entry <= 96,
        "MenuEntry grew to {entry} bytes (Option<Cow>={opt_cow})"
    );
}
