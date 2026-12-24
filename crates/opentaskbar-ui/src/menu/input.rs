#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
// Legacy paths assume invariants established by the caller; migration tracked separately.
#![allow(clippy::expect_used)]
#![allow(
    clippy::cast_lossless,
    clippy::semicolon_if_nothing_returned,
    clippy::single_match_else,
    clippy::verbose_bit_mask
)]
use crate::menu::*;

/// Pure `WM_KEYDOWN` classification (Enter **and** Space confirm, arrows navigate).
#[must_use]
pub fn menu_key_action(msg: u32, wparam: WPARAM) -> MenuKeyAction {
    if msg != WM_KEYDOWN {
        return MenuKeyAction::Other;
    }
    match wparam as u16 {
        VK_ESCAPE => MenuKeyAction::Escape,
        VK_UP => MenuKeyAction::Up,
        VK_DOWN => MenuKeyAction::Down,
        VK_PRIOR => MenuKeyAction::PageUp,
        VK_NEXT => MenuKeyAction::PageDown,
        VK_HOME => MenuKeyAction::Home,
        VK_END => MenuKeyAction::End,
        VK_LEFT => MenuKeyAction::Left,
        VK_RIGHT => MenuKeyAction::Right,
        VK_RETURN | VK_SPACE => MenuKeyAction::Confirm,
        _ => MenuKeyAction::Other,
    }
}

/// True when the window that just took focus is a screen-capture overlay, so
/// the open menu must stay visible and be part of the screenshot
/// (Win+Shift+S / Snipping Tool, ShareX, Lightshot, Greenshot, Flameshot,
/// Snipaste). A null/foreign window closes the menu as before.
#[must_use]
fn screen_capture_keeps_menu_open(hwnd: HWND) -> bool {
    if crate::launcher_compat::should_dismiss_popups_on_foreground(
        crate::launcher_compat::is_enabled(),
        crate::launcher_compat::is_launcher_hwnd(hwnd)
            || crate::launcher_compat::is_launcher_foreground(),
    ) {
        return false;
    }
    opentaskbar_platform::privacy_dots::is_screen_capture_window(hwnd)
        || crate::win32::is_screen_capture_overlay_active_foreground()
}

pub fn menu_row_emphasis(
    index: usize,
    pointer_hover: Option<usize>,
    keyboard_focus: Option<usize>,
) -> (bool, bool) {
    let keyboard = keyboard_focus == Some(index);
    (pointer_hover == Some(index) || keyboard, keyboard)
}

pub fn submenu_should_close_on_scroll(is_submenu: bool, scroll_changed: bool) -> bool {
    !is_submenu && scroll_changed
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuWheelTarget {
    Root,
    Submenu,
}

pub fn menu_wheel_target(
    point: (i32, i32),
    root: RECT,
    submenu: Option<RECT>,
) -> Option<MenuWheelTarget> {
    let contains = |rect: RECT| {
        point.0 >= rect.left && point.0 < rect.right && point.1 >= rect.top && point.1 < rect.bottom
    };
    if submenu.is_some_and(contains) {
        Some(MenuWheelTarget::Submenu)
    } else if contains(root) {
        Some(MenuWheelTarget::Root)
    } else {
        None
    }
}

#[allow(clippy::too_many_arguments)]
pub fn create_pane_window(
    info: SessionInfo,
    entries: Vec<MenuEntry>,
    layout: MenuLayout,
    x: i32,
    y: i32,
    depth: usize,
    formats: Option<MenuTextFormats>,
) -> Option<Box<MenuPane>> {
    let SessionInfo {
        session,
        hinstance,
        class_name: class_ptr,
        dpi,
        is_dark,
        border,
    } = info;
    let is_submenu = depth > 0;
    let dpi = dpi.max(0.5);
    // DWrite is mandatory: without text formats every row would render blank.
    // Bail before creating any HWND (and before the modal loop) on failure.
    let formats = formats.or_else(create_menu_formats)?;
    let menu_w = layout.menu_w.max(1);
    let viewport_h = layout.viewport_h.max(1);
    let use_spatial_glass = border.glass_config.enabled;
    let base_ex_style =
        WS_EX_TOOLWINDOW | WS_EX_TOPMOST | if is_submenu { WS_EX_NOACTIVATE } else { 0 };
    let create_hwnd = |ex_style: u32| -> HWND {
        unsafe {
            CreateWindowExW(
                ex_style,
                class_ptr,
                wide("").as_ptr(),
                WS_POPUP,
                x,
                y,
                menu_w,
                viewport_h,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                hinstance,
                std::ptr::null(),
            )
        }
    };
    let mut hwnd = create_hwnd(
        base_ex_style
            | if use_spatial_glass {
                WS_EX_NOREDIRECTIONBITMAP
            } else {
                0
            },
    );
    if hwnd.is_null() {
        return None;
    }

    let (acrylic, d2d, spatial_glass, dcomp_fg, glass_formats) = if use_spatial_glass {
        configure_host_backdrop_window(hwnd as usize, is_dark, true);
        // Apply Windows 11 native rounded corners (with DWM border disabled so only
        // SpatialGlassHost's crisp rim or our rounded Direct2D hairline renders)
        // to get clean OS drop shadow elevation.
        set_dwm_u32(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND);
        set_dwm_u32(hwnd, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE);
        let mut host = SpatialGlassHost::attach(hwnd as usize, false, border.glass_config);
        if let Some(ref mut g) = host {
            g.set_opacity(
                border
                    .glass_config
                    .frosted_opacity(opentaskbar_platform::win32_helpers::is_remote_session()),
            );
            g.sync_rect(
                0.0,
                0.0,
                menu_w as f32,
                viewport_h as f32,
                (8.0 * dpi).round(),
                dpi,
                0.0,
                0.0,
            );
        }
        let fg = DCompForeground::new(hwnd as usize);
        let fmts = Some(formats);
        if host.is_some() && fg.is_some() {
            (true, None, host, fg, fmts)
        } else {
            // Release any partial DComp bindings and recreate the HWND without
            // WS_EX_NOREDIRECTIONBITMAP so ID2D1HwndRenderTarget can actually present.
            drop(fg);
            drop(host);
            unsafe {
                DestroyWindow(hwnd);
            }
            hwnd = create_hwnd(base_ex_style);
            if hwnd.is_null() {
                return None;
            }
            set_dwm_u32(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, u32::from(is_dark));
            set_dwm_u32(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND);
            set_dwm_u32(hwnd, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE);
            // A frosted menu without its glass host needs an opaque body when the
            // system draws no material behind it.
            let acrylic = (border.glass_config.frosted.is_none()
                || opentaskbar_design::windows_palette::live_backdrop_available())
                && set_dwm_u32(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_TRANSIENTWINDOW);
            (
                acrylic,
                create_menu_d2d(hwnd, menu_w as u32, viewport_h as u32, dpi, fmts),
                None,
                None,
                None,
            )
        }
    } else {
        set_dwm_u32(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, u32::from(is_dark));
        set_dwm_u32(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND);
        set_dwm_u32(hwnd, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE);
        (
            false,
            create_menu_d2d(hwnd, menu_w as u32, viewport_h as u32, dpi, Some(formats)),
            None,
            None,
            None,
        )
    };

    // Never show a menu HWND that cannot paint. `ShowWindow` below is the only
    // place this pane becomes visible, so destroying here leaves no blank,
    // focus-stealing window behind and lets the modal loop be skipped entirely.
    if !has_renderer(d2d.is_some(), glass_formats.is_some()) {
        unsafe {
            DestroyWindow(hwnd);
        }
        return None;
    }

    let mut pane = Box::new(MenuPane {
        hwnd,
        dpi,
        is_dark,
        acrylic,
        screen_rect: RECT {
            left: x,
            top: y,
            right: x + menu_w,
            bottom: y + viewport_h,
        },
        entries,
        top_count: layout.top_count,
        top_content_h: layout.top_content_h,
        top_viewport_h: layout.top_viewport_h,
        divider_y: layout.divider_y,
        footer_start: layout.footer_start,
        viewport_h,
        scroll_y: 0,
        row_rects: layout.row_rects,
        hovered: None,
        keyboard_index: None,
        open_submenu_idx: None,
        tracking: false,
        d2d,
        spatial_glass,
        dcomp_fg,
        glass_formats,
        depth,
        border,
        session,
        accessible: super::accessible::AccessibleRows::default(),
    });
    pane.paint_glass_surface();
    let ptr = (&mut *pane) as *mut MenuPane as isize;
    unsafe {
        set_window_long_ptr(hwnd, GWLP_USERDATA, ptr);
        let flags = SWP_SHOWWINDOW | if is_submenu { SWP_NOACTIVATE } else { 0 };
        SetWindowPos(hwnd, HWND_TOPMOST, x, y, menu_w, viewport_h, flags);
        if !is_submenu {
            ShowWindow(hwnd, SW_SHOW);
            SetForegroundWindow(hwnd);
            SetFocus(hwnd);
            if GetForegroundWindow() != hwnd {
                opentaskbar_core::log::warn(
                    "Context menu could not acquire foreground keyboard focus.",
                );
            }
        }
    }
    // Expose the rows before the first WM_PAINT so assistive technology can
    // query them as soon as the pane is visible.
    pane.sync_accessible();
    Some(pane)
}

pub fn destroy_pane(pane: &mut MenuPane) {
    // Clear the window user data first so any synchronous WM_* dispatched during
    // teardown cannot re-enter with a dangling `MenuPane` pointer.
    set_window_long_ptr(pane.hwnd, GWLP_USERDATA, 0);
    pane.accessible.clear(pane.hwnd);
    pane.dcomp_fg = None;
    pane.spatial_glass = None;
    pane.glass_formats = None;
    pane.d2d = None;
    unsafe {
        DestroyWindow(pane.hwnd);
    }
}

/// Displays a popup menu anchored to an explicit physical screen point, with an
/// optional scrollable top section (`top_entries`) and a fixed non-scrolling
/// bottom section (`footer_entries`) separated by a single divider when both
/// sections are non-empty.
pub fn show_popup_menu_at_point_with_sections(
    owner_hwnd: usize,
    is_dark: bool,
    top_entries: &[MenuEntry],
    footer_entries: &[MenuEntry],
    border: BorderStyle,
    anchor: Option<MenuAnchor>,
    point: POINT,
) -> Option<u32> {
    show_popup_menu_at_point_with_sections_and_icons(
        owner_hwnd,
        is_dark,
        top_entries,
        footer_entries,
        border,
        anchor,
        point,
        None,
    )
}

/// Like [`show_popup_menu_at_point_with_sections`], with an optional
/// asynchronous icon loader that resolves Jump List bitmaps on a worker thread
/// and posts [`WM_MENU_ICONS_READY`] without blocking the UI thread.
#[allow(clippy::too_many_arguments)]
pub fn show_popup_menu_at_point_with_sections_and_icons(
    owner_hwnd: usize,
    is_dark: bool,
    top_entries: &[MenuEntry],
    footer_entries: &[MenuEntry],
    border: BorderStyle,
    anchor: Option<MenuAnchor>,
    point: POINT,
    icon_loader: Option<MenuIconLoader>,
) -> Option<u32> {
    if top_entries.is_empty() && footer_entries.is_empty() {
        return None;
    }
    let class_name = wide("OpenTaskBarContextMenu");
    let hinstance = unsafe { GetModuleHandleW(std::ptr::null()) };
    register_popup_class("OpenTaskBarContextMenu", menu_wnd_proc, hinstance, 0);

    let monitor_point = menu_monitor_point(point, anchor);
    let (work_area, monitor_dpi) =
        crate::flyout::monitor_work_area_at(monitor_point.x, monitor_point.y);
    let dpi = monitor_dpi
        .filter(|scale| scale.is_finite() && *scale > 0.0)
        .unwrap_or_else(|| win32::dpi_scale(owner_hwnd))
        .max(0.5);

    // Without DWrite there is no text to render: refuse before any window is
    // created rather than showing a blank, modal popup.
    let formats = create_menu_formats()?;
    let mut combined = Vec::with_capacity(top_entries.len() + footer_entries.len());
    combined.extend_from_slice(top_entries);
    combined.extend_from_slice(footer_entries);

    let menu_width_dips = compute_menu_width_dips_with_formats(
        &combined,
        MENU_W_DIPS,
        menu_max_width_dips(),
        Some(&formats),
    );
    let work = ScreenRect {
        left: work_area.left,
        top: work_area.top,
        right: work_area.right,
        bottom: work_area.bottom,
    };
    let margin = (8.0 * dpi).round() as i32;
    let layout = compute_menu_layout(
        top_entries,
        footer_entries,
        menu_width_dips,
        work.bottom.saturating_sub(work.top),
        margin,
        dpi,
    );
    let (x, y) = compute_popup_origin(point, layout.menu_w, layout.viewport_h, work, dpi, anchor);

    let mut session = Box::new(MenuSession {
        hinstance,
        class_name,
        dpi,
        is_dark,
        border,
        root: std::ptr::null_mut(),
        submenus: Vec::new(),
        selected_id: None,
        done: AtomicBool::new(false),
        icon_rx: None,
    });
    let session_info = session.info();
    let mut root = create_pane_window(session_info, combined, layout, x, y, 0, Some(formats))?;
    session.root = (&mut *root) as *mut MenuPane;
    let previous_menu = ACTIVE_MENU_HWND.replace(root.hwnd);

    let icon_cancel = std::sync::Arc::new(AtomicBool::new(false));
    if let Some(loader) = icon_loader {
        let (tx, rx) = std::sync::mpsc::channel();
        session.icon_rx = Some(rx);
        loader(
            root.hwnd as usize,
            dpi,
            tx,
            std::sync::Arc::clone(&icon_cancel),
        );
    }

    modal_loop(
        || session.done.load(Ordering::Acquire),
        |_| ModalStep::Continue,
    );

    ACTIVE_MENU_HWND.set(previous_menu);
    icon_cancel.store(true, Ordering::Release);
    session.icon_rx = None;

    let selected = session.selected_id;
    while let Some(mut sub) = session.submenus.pop() {
        destroy_pane(&mut sub.pane);
    }
    destroy_pane(&mut root);
    selected
}

/// Displays a popup menu anchored to an explicit physical screen point. Unlike
/// [`show_popup_menu_with_anchor`], monitor selection, DPI, work area and popup
/// alignment all come from the same point — the icon that was actually clicked.
pub fn show_popup_menu_at_point(
    owner_hwnd: usize,
    is_dark: bool,
    entries: &[MenuEntry],
    border: BorderStyle,
    anchor: Option<MenuAnchor>,
    point: POINT,
) -> Option<u32> {
    show_popup_menu_at_point_with_sections(owner_hwnd, is_dark, entries, &[], border, anchor, point)
}

/// Displays a two-section popup menu (scrollable top section + fixed non-scrolling
/// bottom footer) using either the explicit origin or the live cursor position.
pub fn show_popup_menu_with_sections(
    owner_hwnd: usize,
    is_dark: bool,
    top_entries: &[MenuEntry],
    footer_entries: &[MenuEntry],
    border: BorderStyle,
    anchor: Option<MenuAnchor>,
) -> Option<u32> {
    show_popup_menu_with_sections_and_icons(
        owner_hwnd,
        is_dark,
        top_entries,
        footer_entries,
        border,
        anchor,
        None,
    )
}

/// Like [`show_popup_menu_with_sections`], with an optional asynchronous icon loader.
pub fn show_popup_menu_with_sections_and_icons(
    owner_hwnd: usize,
    is_dark: bool,
    top_entries: &[MenuEntry],
    footer_entries: &[MenuEntry],
    border: BorderStyle,
    anchor: Option<MenuAnchor>,
    icon_loader: Option<MenuIconLoader>,
) -> Option<u32> {
    let explicit = take_explicit_menu_origin();
    let (point, anchor) = match explicit {
        Some(origin) => (origin.point, origin.anchor.or(anchor)),
        None => {
            let mut pt = POINT { x: 0, y: 0 };
            unsafe {
                GetCursorPos(&mut pt);
            }
            (pt, anchor)
        }
    };
    show_popup_menu_at_point_with_sections_and_icons(
        owner_hwnd,
        is_dark,
        top_entries,
        footer_entries,
        border,
        anchor,
        point,
        icon_loader,
    )
}

/// Displays a popup menu with an explicit border style and optional dock/bar
/// anchor, at the live cursor position. Source-compatible wrapper: callers that
/// do not own the click path keep compiling; dock right-clicks set an explicit
/// origin via [`with_explicit_menu_origin`] instead.
pub fn show_popup_menu_with_anchor(
    owner_hwnd: usize,
    is_dark: bool,
    entries: &[MenuEntry],
    border: BorderStyle,
    anchor: Option<MenuAnchor>,
) -> Option<u32> {
    show_popup_menu_with_sections(owner_hwnd, is_dark, entries, &[], border, anchor)
}

unsafe extern "system" fn menu_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_ERASEBKGND {
        return 1;
    }
    let Some(_guard) = MenuWndProcGuard::try_enter(hwnd as usize) else {
        // Re-entrant call on this HWND: fall through to the default procedure.
        // No `&mut` to the pane or session is created here.
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    };
    let pane_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut MenuPane };
    if pane_ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    // `session.root` aliases the root `MenuPane`, so `&mut *pane_ptr` and
    // `&mut *session_ptr` must never be alive at the same time. Keep raw
    // pointers and create short-lived borrows only inside the match arms;
    // clone any pane data into owned locals before calling into the session
    // (those calls can synchronously re-enter this WndProc).
    let session_ptr = unsafe { (*pane_ptr).session };

    match msg {
        msg if menu_close_action(msg) == MenuCloseAction::EndSession => {
            // End the modal loop rather than default-processing WM_CLOSE (which
            // would destroy one HWND while the session still holds the others).
            if !session_ptr.is_null() {
                unsafe {
                    (*session_ptr).selected_id = None;
                    (*session_ptr).done.store(true, Ordering::Release);
                    KillTimer(hwnd, TIMER_CAPTURE_RECHECK);
                }
            }
            0
        }
        WM_PAINT => {
            unsafe {
                (&mut *pane_ptr).paint();
            }
            0
        }
        super::accessible::WM_APP_MENU_ACCESSIBLE_INVOKE => {
            super::accessible::invoke_row(pane_ptr, wparam);
            0
        }
        WM_MENU_ICONS_READY => {
            if !session_ptr.is_null() {
                let mut updates = Vec::new();
                // SAFETY: `session_ptr` is live while the modal loop runs, and
                // we do not hold any borrow of `pane_ptr` in this arm.
                unsafe {
                    if let Some(ref rx) = (*session_ptr).icon_rx {
                        while let Ok(update) = rx.try_recv() {
                            updates.push(update);
                        }
                    }
                    if !updates.is_empty() {
                        let root_ptr = (*session_ptr).root;
                        if !root_ptr.is_null()
                            && apply_menu_icon_updates(&mut (*root_ptr).entries, &updates)
                        {
                            InvalidateRect((*root_ptr).hwnd, std::ptr::null(), 0);
                        }
                        // Apply to every open submenu level, not only the
                        // deepest one, so a late result still reaches a parent
                        // or child pane that is on screen.
                        for sub in &mut (*session_ptr).submenus {
                            if apply_menu_icon_updates(&mut sub.pane.entries, &updates) {
                                InvalidateRect(sub.pane.hwnd, std::ptr::null(), 0);
                            }
                        }
                    }
                }
            }
            0
        }
        WM_SETCURSOR => {
            let cur = if unsafe { (*pane_ptr).hovered.is_some() } {
                IDC_HAND
            } else {
                IDC_ARROW
            };
            unsafe {
                SetCursor(LoadCursorW(std::ptr::null_mut(), cur));
            }
            1
        }
        WM_MOUSEMOVE => {
            if !unsafe { (*pane_ptr).tracking } {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                unsafe {
                    TrackMouseEvent(&mut tme);
                    (*pane_ptr).tracking = true;
                }
            }
            let x = (lparam as u32 & 0xffff) as i16 as i32;
            let y = ((lparam as u32 >> 16) & 0xffff) as i16 as i32;
            unsafe {
                if let Some(ref mut glass) = (*pane_ptr).spatial_glass {
                    glass.set_pointer(x as f32, y as f32);
                }
            }
            let next = unsafe {
                let pane = &*pane_ptr;
                hit_row_index_with_sections(
                    &pane.row_rects,
                    pane.top_count,
                    pane.scroll_y,
                    pane.top_viewport_h,
                    pane.viewport_h,
                    x,
                    y,
                )
            };
            if next != unsafe { (*pane_ptr).hovered } {
                unsafe {
                    (*pane_ptr).hovered = next;
                }
                if let Some(idx) = next {
                    unsafe {
                        (&*pane_ptr).announce_row_selection(idx);
                    }
                }
                if !session_ptr.is_null() {
                    // Snapshot pane data before touching the session: `open_submenu_from` /
                    // `close_submenus_from` borrow panes via `session`.
                    let Some(pane) = (unsafe { pane_ptr.as_ref() }) else {
                        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
                    };
                    let pane_depth = pane.depth;
                    let sub_items: Option<Vec<MenuEntry>> = match next {
                        Some(idx) => match pane.entries.get(idx) {
                            Some(MenuEntry::Submenu { items, .. }) => Some(items.clone()),
                            _ => None,
                        },
                        None => None,
                    };
                    unsafe {
                        let session = &mut *session_ptr;
                        match (next, sub_items) {
                            (Some(idx), Some(items)) => {
                                session.open_submenu_from(pane_depth, idx, items, false)
                            }
                            // Moved to a different row: explicit intent change, close any
                            // child submenus anchored to this pane.
                            (Some(_), None) => session.close_submenus_from(pane_depth),
                            // No hovered row: padding strip between the parent row and
                            // submenu edge; the hover grace policy below decides.
                            (None, _) => {}
                        }
                    }
                }
                unsafe {
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
            }
            // `hovered` stays `None` while the pointer crosses the padding strip
            // on its way to a child submenu, so re-evaluate on every move.
            if !session_ptr.is_null() {
                let origin = unsafe { ((*pane_ptr).screen_rect.left, (*pane_ptr).screen_rect.top) };
                unsafe {
                    (*session_ptr).refresh_submenu_hover(Some((x + origin.0, y + origin.1)));
                }
            }
            0
        }
        WM_MOUSELEAVE => {
            unsafe {
                (*pane_ptr).tracking = false;
                if let Some(ref mut glass) = (*pane_ptr).spatial_glass {
                    glass.clear_pointer();
                }
                if (*pane_ptr).hovered.take().is_some() {
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
            }
            if !session_ptr.is_null() {
                let mut pt = POINT { x: 0, y: 0 };
                let pointer = unsafe { GetCursorPos(&mut pt) != 0 }.then_some((pt.x, pt.y));
                // Leaving a parent pane is normal when the pointer enters its
                // submenu; the pure policy keeps it alive if the pointer is on
                // the submenu, bridge, or parent row during the grace window.
                unsafe {
                    (*session_ptr).refresh_submenu_hover(pointer);
                }
            }
            0
        }
        WM_LBUTTONUP => {
            let x = (lparam as u32 & 0xffff) as i16 as i32;
            let y = ((lparam as u32 >> 16) & 0xffff) as i16 as i32;
            let idx = unsafe {
                let pane = &*pane_ptr;
                hit_row_index_with_sections(
                    &pane.row_rects,
                    pane.top_count,
                    pane.scroll_y,
                    pane.top_viewport_h,
                    pane.viewport_h,
                    x,
                    y,
                )
            };
            if let Some(idx) = idx {
                enum ClickAction {
                    Select(u32),
                    Submenu(usize, Vec<MenuEntry>),
                }
                let action = unsafe {
                    let depth = (*pane_ptr).depth;
                    match &(&(*pane_ptr).entries)[idx] {
                        MenuEntry::Item { id, .. } => Some(ClickAction::Select(*id)),
                        MenuEntry::Submenu { items, .. } => {
                            Some(ClickAction::Submenu(depth, items.clone()))
                        }
                        MenuEntry::Separator => None,
                    }
                };
                if !session_ptr.is_null() {
                    unsafe {
                        let session = &mut *session_ptr;
                        match action {
                            Some(ClickAction::Select(id)) => {
                                session.selected_id = Some(id);
                                session.done.store(true, Ordering::Release);
                            }
                            Some(ClickAction::Submenu(depth, items)) => {
                                session.open_submenu_from(depth, idx, items, false);
                            }
                            None => {}
                        }
                    }
                }
            } else if !session_ptr.is_null() {
                unsafe {
                    (*session_ptr).done.store(true, Ordering::Release);
                }
            }
            0
        }
        WM_MOUSEWHEEL => {
            // Wheel scrolling over a capped pane scrolls only its top section
            // (never a fixed bottom footer) and keeps any open child submenu
            // aligned with its anchored row, closing it if scrolled out of view.
            let mut cursor = POINT { x: 0, y: 0 };
            if unsafe { GetCursorPos(&mut cursor) } == 0 || session_ptr.is_null() {
                return 0;
            }
            let Some((target_ptr, target_depth)) =
                (unsafe { (*session_ptr).wheel_target_pane((cursor.x, cursor.y)) })
            else {
                return 0;
            };
            if target_ptr.is_null() {
                return 0;
            }
            let (_, _, row_h_px, _) = snapped_metrics_px(unsafe { (*target_ptr).dpi });
            let max_scroll =
                unsafe { (*target_ptr).top_content_h - (*target_ptr).top_viewport_h }.max(0);
            if max_scroll > 0 {
                let delta = ((wparam >> 16) & 0xffff) as i16;
                let step = wheel_scroll_delta_px(delta, row_h_px);
                let next = unsafe {
                    clamp_scroll_y(
                        (*target_ptr).scroll_y.saturating_add(step),
                        (*target_ptr).top_content_h,
                        (*target_ptr).top_viewport_h,
                    )
                };
                if next != unsafe { (*target_ptr).scroll_y } {
                    unsafe {
                        (*target_ptr).scroll_y = next;
                        (*target_ptr).hovered = None;
                        (*session_ptr).sync_submenus_after_scroll(target_depth);
                        InvalidateRect((*target_ptr).hwnd, std::ptr::null(), 0);
                    }
                }
            }
            0
        }
        WM_KEYDOWN => {
            let action = menu_key_action(msg, wparam);
            if action == MenuKeyAction::Other {
                return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
            }
            if session_ptr.is_null() {
                return 0;
            }
            // Keyboard input always lands on the focused root HWND, but acts on
            // the deepest open submenu when one is open.
            let Some((active_ptr, active_depth)) =
                (unsafe { (*session_ptr).active_keyboard_pane() })
            else {
                return 0;
            };
            let active_hwnd = unsafe { (*active_ptr).hwnd };
            let entries = unsafe { (&*active_ptr).entries.clone() };
            let cursor = unsafe { (*active_ptr).keyboard_index.or((*active_ptr).hovered) };
            let mut invalidate_active = false;

            match action {
                MenuKeyAction::Escape => unsafe {
                    let session = &mut *session_ptr;
                    if let Some(last_level) = session.submenus.len().checked_sub(1) {
                        // Close deepest submenu one level at a time.
                        let parent_idx = session.submenus[last_level].parent_idx;
                        session.close_submenus_from(last_level);
                        if let Some(parent) = session.pane_ptr_at_depth(last_level).as_ref() {
                            parent.announce_row_focus(parent_idx);
                        }
                    } else {
                        session.selected_id = None;
                        session.done.store(true, Ordering::Release);
                    }
                },
                MenuKeyAction::Up
                | MenuKeyAction::Down
                | MenuKeyAction::PageUp
                | MenuKeyAction::PageDown
                | MenuKeyAction::Home
                | MenuKeyAction::End => {
                    let dpi = unsafe { (*active_ptr).dpi };
                    let (_, _, row_h_px, _) = snapped_metrics_px(dpi);
                    let page_rows =
                        ((unsafe { (*active_ptr).viewport_h }).max(1) / row_h_px.max(1)).max(1);
                    let next = menu_keyboard_target(&entries, cursor, action, page_rows as usize);
                    let pad_y = (PAD_Y_DIPS * dpi.max(0.5)).round() as i32;
                    let mut scrolled_changed = false;
                    if let Some(next) = next
                        && next < unsafe { (*active_ptr).top_count }
                        && let Some(rc) =
                            unsafe { (&*active_ptr).row_rects.get(next).copied().flatten() }
                    {
                        let scrolled = scroll_y_for_row(
                            &rc,
                            unsafe { (*active_ptr).scroll_y },
                            unsafe { (*active_ptr).top_viewport_h },
                            pad_y,
                        );
                        let scrolled = clamp_scroll_y(
                            scrolled,
                            unsafe { (*active_ptr).top_content_h },
                            unsafe { (*active_ptr).top_viewport_h },
                        );
                        if scrolled != unsafe { (*active_ptr).scroll_y } {
                            unsafe {
                                (*active_ptr).scroll_y = scrolled;
                            }
                            scrolled_changed = true;
                        }
                    }
                    unsafe {
                        (*active_ptr).keyboard_index = next;
                        if scrolled_changed {
                            (*session_ptr).sync_submenus_after_scroll(active_depth);
                        }
                        // Sync before announcing so a row that just scrolled into
                        // view already has its element.
                        (*active_ptr).sync_accessible();
                        if let Some(next) = next {
                            (*active_ptr).announce_row_focus(next);
                        }
                    }
                    invalidate_active = true;
                }
                MenuKeyAction::Left | MenuKeyAction::Right => {
                    let rtl = crate::direction::direction().is_rtl();
                    let close_submenu = (action == MenuKeyAction::Left) != rtl;
                    if close_submenu {
                        unsafe {
                            let session = &mut *session_ptr;
                            if let Some(last_level) = session.submenus.len().checked_sub(1) {
                                let parent_idx = session.submenus[last_level].parent_idx;
                                session.close_submenus_from(last_level);
                                if let Some(parent) = session.pane_ptr_at_depth(last_level).as_ref()
                                {
                                    parent.announce_row_focus(parent_idx);
                                }
                            }
                        }
                    } else if let Some(idx) = cursor
                        && let Some(MenuEntry::Submenu { items, .. }) = entries.get(idx)
                    {
                        let items = items.clone();
                        unsafe {
                            (*session_ptr).open_submenu_from(active_depth, idx, items, true);
                        }
                        invalidate_active = true;
                    }
                }
                MenuKeyAction::Confirm => {
                    if let Some(idx) = cursor {
                        match entries.get(idx) {
                            Some(MenuEntry::Item { id, .. }) => unsafe {
                                (*session_ptr).selected_id = Some(*id);
                                (*session_ptr).done.store(true, Ordering::Release);
                                (*active_ptr).announce_row_focus(idx);
                            },
                            Some(MenuEntry::Submenu { items, .. }) => {
                                let items = items.clone();
                                unsafe {
                                    (*session_ptr).open_submenu_from(
                                        active_depth,
                                        idx,
                                        items,
                                        true,
                                    );
                                }
                                invalidate_active = true;
                            }
                            _ => {}
                        }
                    }
                }
                MenuKeyAction::Other => unreachable!("classified as Other above"),
            }
            if invalidate_active {
                unsafe {
                    InvalidateRect(active_hwnd, std::ptr::null(), 0);
                }
            }
            0
        }
        WM_TIMER if wparam == TIMER_CAPTURE_RECHECK => {
            if !session_ptr.is_null()
                && !screen_capture_keeps_menu_open(unsafe { GetForegroundWindow() })
            {
                // SAFETY: the session outlives this window procedure while the
                // modal loop runs; ending it destroys the timer with the pane.
                unsafe {
                    (*session_ptr).done.store(true, Ordering::Release);
                }
            }
            0
        }
        WM_ACTIVATE if (wparam & 0xffff) == 0 && unsafe { !(*pane_ptr).is_submenu() } => {
            let other = lparam as HWND;
            if !session_ptr.is_null() {
                let is_own = unsafe { (*session_ptr).is_own_pane(other) };
                if !is_own {
                    if screen_capture_keeps_menu_open(other) {
                        // The overlay owns the foreground only for the duration
                        // of the capture; poll until it releases so the menu can
                        // close even though it receives no second focus message.
                        unsafe {
                            SetTimer(hwnd, TIMER_CAPTURE_RECHECK, CAPTURE_RECHECK_MS, None);
                        }
                    } else {
                        unsafe {
                            (*session_ptr).done.store(true, Ordering::Release);
                        }
                    }
                }
            }
            0
        }
        WM_KILLFOCUS if unsafe { !(*pane_ptr).is_submenu() } => {
            let other = wparam as HWND;
            if !session_ptr.is_null() {
                let is_own = unsafe { (*session_ptr).is_own_pane(other) };
                if !is_own {
                    if screen_capture_keeps_menu_open(other) {
                        unsafe {
                            SetTimer(hwnd, TIMER_CAPTURE_RECHECK, CAPTURE_RECHECK_MS, None);
                        }
                    } else {
                        unsafe {
                            (*session_ptr).done.store(true, Ordering::Release);
                        }
                    }
                }
            }
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
