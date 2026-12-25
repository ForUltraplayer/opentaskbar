#![allow(clippy::ref_as_ptr)]
#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_untyped)]
use crate::flyout::*;
use windows_sys::Win32::UI::WindowsAndMessaging::PostQuitMessage;

#[allow(clippy::too_many_arguments)]
pub fn show_flyout_impl<'a>(
    tag: &str,
    owner_hwnd: usize,
    is_dark: bool,
    anchor_center_x_px: i32,
    anchor_bottom_y_px: i32,
    spec: FlyoutSpec,
    on_secondary: Option<&'a mut dyn FnMut(u32) -> bool>,
    on_live: Option<&'a mut dyn FnMut(LiveEvent) -> LiveOutcome>,
    border: BorderStyle,
    options: FlyoutOptions,
) -> Option<FlyoutAction> {
    let live_update = NEXT_LIVE_UPDATE_HANDLE.with(|slot| slot.borrow_mut().take());
    if should_suppress_reopen(tag) {
        if let Some(handle) = live_update {
            handle.detach();
        }
        return None;
    }

    // `DockFlyout` parity: remember the window that owned focus before the
    // popup took it, so closing the flyout hands focus back to the dock widget.
    let previous_foreground = unsafe { GetForegroundWindow() };

    // No `CS_DROPSHADOW`: that legacy class shadow is a rectangle, so it stuck
    // out as a square frame behind the 8 DIP rounded corners. `DWMWCP_ROUND`
    // (set below on every path) gives the native Win11 shadow that follows the
    // rounded outline, exactly like the dock context menu.
    let class_name = wide(FLYOUT_CLASS_NAME);
    let hinstance = unsafe { GetModuleHandleW(std::ptr::null()) };
    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        style: FLYOUT_CLASS_STYLE,
        lpfnWndProc: Some(flyout_wnd_proc),
        hInstance: hinstance,
        hCursor: unsafe { LoadCursorW(std::ptr::null_mut(), IDC_ARROW) },
        lpszClassName: class_name.as_ptr(),
        ..unsafe { std::mem::zeroed() }
    };
    unsafe {
        RegisterClassExW(&wc);
    }

    // Size and clamp against the anchor monitor's *work area* (never behind the
    // taskbar) at that monitor's DPI, so multi-monitor flyouts are not scaled for
    // the dock's display when they open on another one.
    let (screen, dpi) = monitor_work_area_and_dpi(anchor_center_x_px, anchor_bottom_y_px, || {
        win32::dpi_scale(owner_hwnd)
    });
    let s = |v: f32| (v * dpi).round() as i32;
    let margin = s(10.0);
    let work_w = (screen.right - screen.left - 2 * margin).max(1);
    let width_px = resolve_flyout_width_px(spec.width_dips, work_w, dpi);
    let pad = s(flyout_pad_dips(&spec));
    let (content_top_px, content_h_px, targets) = layout_flyout(&spec, width_px, dpi);
    let (strip_viewport, strip_content_w_px) =
        image_strip_bounds(&spec, width_px, dpi).map_or((None, 0), |(vp, w)| (Some(vp), w));
    let process_bounds = process_table_bounds(&spec, width_px, dpi);
    let available_h = flyout_available_height(
        options.edge,
        options.use_anchor_position,
        &screen,
        anchor_bottom_y_px,
        margin,
        s(160.0),
    );
    let height_px =
        panel_height_px(&spec, content_top_px + content_h_px + pad, dpi).min(available_h);
    // The viewport may be shorter than its content: the flyout then scrolls instead
    // of pushing the bottom controls off-screen.
    let viewport_h_px = (height_px - content_top_px - pad).max(1);

    let is_tray = tag == "tray";
    let (x, top_y) = flyout_origin(
        options.edge,
        &screen,
        anchor_center_x_px,
        anchor_bottom_y_px,
        width_px,
        height_px,
        margin,
    );
    // A journaled position wins over the computed placement, unless the caller passed
    // an explicit dock/island anchor (a stale saved spot must not move it away, and
    // anchored flyouts skip synchronous journal disk read/write entirely).
    let (x, top_y) = if options.use_anchor_position {
        (x, top_y)
    } else {
        let left = screen.left + margin;
        let top = screen.top + margin;
        let max_x = (screen.right - width_px - margin).max(left);
        let max_y = (screen.bottom - height_px - margin).max(top);
        let pos = opentaskbar_shell::flyout_journal::read_tag(tag)
            .map_or((x, top_y), |(sx, sy)| {
                (sx.clamp(left, max_x), sy.clamp(top, max_y))
            });
        opentaskbar_shell::flyout_journal::write_tag(tag, pos.0, pos.1);
        pos
    };

    let animate = FLYOUT_ANIMATIONS_ENABLED.load(Ordering::Relaxed);
    let accepts_file_drop = spec
        .blocks
        .iter()
        .any(|block| matches!(block, FlyoutBlock::DropZone { .. }));
    let slide_px = if animate { s(SLIDE_OFFSET_DIPS) } else { 0 };
    let (dx, dy) = slide_offset(options.edge, slide_px);
    let use_glass_backdrop = border.glass_config.enabled;
    let ex_style = WS_EX_TOOLWINDOW
        | WS_EX_TOPMOST
        | if use_glass_backdrop {
            WS_EX_NOREDIRECTIONBITMAP
        } else {
            WS_EX_LAYERED
        };
    let hwnd = unsafe {
        CreateWindowExW(
            ex_style,
            class_name.as_ptr(),
            wide(
                &if let Some(FlyoutBlock::ScreenTimePanel(panel)) = spec.blocks.first() {
                    std::borrow::Cow::Owned(format!(
                        "{} · {}",
                        panel.header_title, panel.today_total_text
                    ))
                } else if let Some(panel) = power_mode_panel(&spec) {
                    std::borrow::Cow::Owned(panel.title.clone())
                } else if let Some(FlyoutBlock::WirelessBatteryPanel(panel)) = spec.blocks.first() {
                    if panel.header_pill.is_empty() {
                        std::borrow::Cow::Owned(panel.header_title.clone())
                    } else {
                        std::borrow::Cow::Owned(format!(
                            "{} · {}",
                            panel.header_title, panel.header_pill
                        ))
                    }
                } else if !is_tray {
                    std::borrow::Cow::Borrowed("")
                } else if spec.title.is_empty() {
                    // The icon grid has no heading; the window keeps its name.
                    std::borrow::Cow::Borrowed(loc::t(loc::Key::TrayApps))
                } else {
                    std::borrow::Cow::Borrowed(spec.title.as_ref())
                },
            )
            .as_ptr(),
            WS_POPUP,
            x + dx,
            top_y + dy,
            width_px,
            height_px,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinstance,
            std::ptr::null(),
        )
    };
    if hwnd.is_null() {
        if let Some(handle) = live_update {
            handle.detach();
        }
        return None;
    }
    // Own touch input: WM_TOUCH replaces the OS touch->mouse emulation and
    // TWF_FINETOUCH enables multi-contact gestures. Failure is non-fatal: the
    // window keeps the OS emulation fallback.
    // SAFETY: hwnd belongs to this thread.
    unsafe {
        windows_sys::Win32::UI::Input::Touch::RegisterTouchWindow(
            hwnd,
            windows_sys::Win32::UI::Input::Touch::TWF_FINETOUCH,
        );
    }
    if accepts_file_drop {
        // SAFETY: `hwnd` is the live native flyout window created above.
        unsafe { DragAcceptFiles(hwnd, 1) };
    }

    let (spatial_glass, dcomp_fg) = if use_glass_backdrop {
        configure_host_backdrop_window(hwnd as usize, is_dark, true);
        // Apply Windows 11 native rounded corners (with DWM border disabled so only
        // SpatialGlassHost's crisp rim renders) to get clean OS drop shadow elevation
        // and match the 8 DIP glass capsule cleanly with zero exposed corner gap.
        set_dwm_u32(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND);
        set_dwm_u32(hwnd, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE);
        // Active theme packs tint the glass body and rim; stock themes stay neutral.
        let (tint, rim) =
            opentaskbar_design::theme::theme_surface_tint("MenuMaterial", "MenuStroke");
        let glass_config = border.glass_config.with_theme_tint(tint, rim);
        let mut host = SpatialGlassHost::attach(hwnd as usize, false, glass_config);
        if let Some(ref mut g) = host {
            g.sync_rect(
                0.0,
                0.0,
                width_px as f32,
                height_px as f32,
                (8.0 * dpi).round(),
                dpi,
                0.0,
                0.0,
            );
        }
        let fg = DCompForeground::new(hwnd as usize);
        if host.is_some() && fg.is_some() {
            (host, fg)
        } else {
            // Explicitly release any partial DComp/WinRT bindings before falling back
            // to the DWM-only presentation path.
            drop(fg);
            drop(host);
            set_dwm_u32(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND);
            set_dwm_u32(
                hwnd,
                DWMWA_SYSTEMBACKDROP_TYPE,
                opentaskbar_design::DWMSBT_TRANSIENTWINDOW,
            );
            (None, None)
        }
    } else {
        unsafe {
            let _ = SetLayeredWindowAttributes(hwnd, 0, if animate { 0 } else { 255 }, LWA_ALPHA);
        }
        set_dwm_u32(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, u32::from(is_dark));
        set_dwm_u32(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND);
        (None, None)
    };
    if dcomp_fg.is_none() {
        // Without the DComp glass host `paint` draws one crisp rounded border that
        // follows the `DWMWCP_ROUND` corners; suppress DWM's own frame so the
        // popup never shows a doubled outline.
        set_dwm_u32(hwnd, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE);
    }

    let hover_anchor = NEXT_HOVER_ANCHOR.with(|slot| slot.borrow_mut().take());
    let has_live_callback = on_live.is_some();
    let tick_enabled = has_live_callback && live_tick_tag(tag);
    let live_tick_ms = if tick_enabled {
        live_tick_ms_for_spec(&spec)
    } else {
        None
    };
    let screen_time_anim = spec.blocks.iter().find_map(|block| match block {
        FlyoutBlock::ScreenTimePanel(panel) => Some(Box::new(ScreenTimeMotion::open(
            panel,
            decorative_motion_enabled(),
        ))),
        _ => None,
    });
    let screen_time_active = screen_time_anim
        .as_ref()
        .is_some_and(|anim| anim.is_active());
    let pm_motion = animate && power_mode_motion_enabled();
    let power_mode_anim = power_mode_panel(&spec)
        .map(|panel| PowerModeAnimState::new(panel, pm_motion, Instant::now()));
    let wireless_battery_anim = spec.blocks.iter().find_map(|block| match block {
        FlyoutBlock::WirelessBatteryPanel(panel) => Some(Box::new(WirelessBatteryMotion::open(
            panel,
            decorative_motion_enabled(),
        ))),
        _ => None,
    });
    let wireless_battery_active = wireless_battery_anim
        .as_ref()
        .is_some_and(|anim| anim.is_active());
    let mut state = Box::new(FlyoutState {
        hwnd,
        tag: tag.to_owned(),
        dpi,
        is_dark,
        spec,
        anchor_x_px: anchor_center_x_px,
        anchor_y_px: anchor_bottom_y_px,
        edge: options.edge,
        use_anchor_position: options.use_anchor_position,
        screen,
        width_px,
        height_px,
        x_px: x,
        target_y_px: top_y,
        slide_px,
        anim_start: Instant::now(),
        opacity: if animate { 0.0 } else { 1.0 },
        close_from: 1.0,
        closing: false,
        animating: animate,
        height_anim: None,
        suppress_blur: false,
        stays_open: options.stays_open,
        base_stays_open: options.stays_open,
        hook: None,
        shadow_rings: options.shadow_rings.min(8),
        wheel_slider: options.wheel_slider,
        wheel_any_slider_step: options.wheel_any_slider_step,
        on_secondary,
        on_live,
        live_update,
        tick_enabled,
        live_tick_ms,
        last_battery_sample: Instant::now(),
        border,
        spatial_glass,
        dcomp_fg,
        buffer: None,
        icon_bitmaps: D2dIconBitmapCache::default(),
        accessible: accessible::AccessibleItems::default(),
        tray_ui: crate::flyout::model::TrayGridUi::default(),
        content_top_px,
        viewport_h_px,
        content_h_px,
        scroll_y: 0,
        strip_viewport,
        strip_content_w_px,
        strip_scroll_x: 0,
        process_bounds,
        process_scroll_y: 0,
        calendar_scroll: calendar::CalendarScroll::default(),
        scroll_target_y: 0.0,
        scroll_pos_y: 0.0,
        process_scroll_target_y: 0.0,
        process_scroll_pos_y: 0.0,
        strip_scroll_target_x: 0.0,
        strip_scroll_pos_x: 0.0,
        scroll_anim: false,
        scroll_frame: Instant::now(),
        targets,
        tray_click: TrayClickState::default(),
        hovered_id: None,
        pressed_id: None,
        hover_pt: None,
        hover_t: HashMap::new(),
        hover_anim: false,
        hover_frame: Instant::now(),
        screen_time_anim,
        screen_time_frame: Instant::now(),
        power_mode_anim,
        wireless_battery_anim,
        wireless_battery_frame: Instant::now(),
        row_drag: None,
        dragging_slider: None,
        last_slider_dispatch: None,
        editing: None,
        pending_surrogate: None,
        keyboard_index: None,
        keyboard_navigation: true,
        tracking: false,
        touch: crate::touch::TouchRecognizer::default(),
        hover_anchor,
        hover_left_since: None,
        prev_buttons_mask: mouse_buttons_mask(),
        selected: None,
        recorded_close: false,
        done: AtomicBool::new(false),
    });
    if animate {
        state.apply_alpha(0.0);
    }
    let ptr = (&mut *state) as *mut FlyoutState<'_> as isize;
    let previous_flyout = ACTIVE_FLYOUT_HWND.replace(hwnd);
    unsafe {
        set_window_long_ptr(hwnd, GWLP_USERDATA, ptr);
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            x + dx,
            top_y + dy,
            width_px,
            height_px,
            SWP_SHOWWINDOW,
        );
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        if (animate
            || screen_time_active
            || state.power_mode_anim_active()
            || wireless_battery_active)
            && SetTimer(hwnd, TIMER_ANIM, flyout_anim_interval_ms(), None) == 0
        {
            state.animating = false;
            if let Some(anim) = state.screen_time_anim.as_mut() {
                anim.snap_all();
            }
            if let (Some(panel), Some(anim)) = (
                power_mode_panel(&state.spec),
                state.power_mode_anim.as_mut(),
            ) {
                anim.sync_spec(panel, false, Instant::now());
            }
            if let Some(anim) = state.wireless_battery_anim.as_mut() {
                anim.snap_all();
            }
            state.apply_alpha(1.0);
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                x,
                top_y,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        state.sync_dismiss_timer();
        if has_background_tick() {
            SetTimer(hwnd, TIMER_BACKGROUND_TICK, BACKGROUND_TICK_MS, None);
        }
        if tick_enabled && let Some(interval) = state.live_tick_ms {
            SetTimer(hwnd, TIMER_LIVE, live_tick_delay_now(interval), None);
        }
    }
    if let Some(ref handle) = state.live_update {
        handle.attach(hwnd as usize);
        if is_tray {
            opentaskbar_platform::live_tray::subscribe_updates(hwnd as usize, WM_APP_LIVE_UPDATE);
            // Catch changes between the initial snapshot and registration.
            handle.notify();
        }
    }

    if options.retain_for_external_context_menu {
        HOOK_TARGET.store(hwnd as usize, Ordering::Release);
        let hook = unsafe {
            SetWindowsHookExW(
                WH_MOUSE_LL,
                Some(external_menu_hook),
                std::ptr::null_mut(),
                0,
            )
        };
        state.hook = if hook.is_null() { None } else { Some(hook) };
    }

    let mut quit_code = None;
    let mut msg: MSG = unsafe { std::mem::zeroed() };
    while ACTIVE_FLYOUT_HWND.get() == hwnd && !state.done.load(Ordering::Acquire) {
        let ret = unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) };
        if ret <= 0 {
            if ret == 0 {
                quit_code = Some(msg.wParam as i32);
            }
            break;
        }
        if msg.hwnd == hwnd && msg.message == WM_TIMER && msg.wParam == TIMER_BACKGROUND_TICK {
            match state.on_live.as_deref_mut() {
                Some(on_live) if options.background_tick == BackgroundTickRoute::LiveCallback => {
                    let _ = on_live(LiveEvent::Background);
                }
                _ => run_background_tick(),
            }
            continue;
        }
        if is_tray
            && msg.hwnd as usize == owner_hwnd
            && crate::host::tray_flyout_owner_message(msg.message, msg.wParam)
        {
            state.dispatch_live(LiveEvent::TrayOwnerMessage {
                message: msg.message,
                wparam: msg.wParam,
                lparam: msg.lParam,
            });
            if crate::host::tray_flyout_owner_activation_message(msg.message, msg.wParam) {
                state.restore_tray_layer(true);
            }
            continue;
        }
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    // A teardown that bypassed `begin_close` (owner destroyed the flyout) must
    // still let live handlers flush pending state before the callback is dropped.
    if !state.closing {
        state.dispatch_live(LiveEvent::Closing);
    }
    let selected = state.selected;
    if let Some(hook) = state.hook.take() {
        unsafe {
            UnhookWindowsHookEx(hook);
        }
    }
    // Only the session that armed the #32768 retention hook owns these globals.
    // A nested flyout (e.g. a hover-opened stack running inside this session's
    // modal loop) must not orphan an outer tray flyout's hook by zeroing
    // `HOOK_TARGET`, and must not drop its "native menu open" flag mid-session.
    if options.retain_for_external_context_menu {
        release_hook_target(&HOOK_TARGET, hwnd as usize);
        EXTERNAL_MENU_ACTIVE.store(false, Ordering::Release);
    }
    if let Some(ref handle) = state.live_update {
        if is_tray {
            opentaskbar_platform::live_tray::unsubscribe_updates(hwnd as usize);
        }
        handle.detach();
    }
    unsafe {
        KillTimer(hwnd, TIMER_ANIM);
        KillTimer(hwnd, TIMER_DISMISS);
        KillTimer(hwnd, TIMER_LIVE);
        KillTimer(hwnd, TIMER_BACKGROUND_TICK);
        set_window_long_ptr(hwnd, GWLP_USERDATA, 0);
    }
    // Release DComp/WinRT/D2D resources explicitly before the window teardown so
    // a closing flyout cannot retain popup handles or bitmaps (RAM leak).
    state.icon_bitmaps.clear();
    state.buffer = None;
    state.dcomp_fg = None;
    state.spatial_glass = None;
    if previous_flyout.is_null() {
        // Standalone callers may not have the dock's modal guard. Keep a
        // parent popup's cover textures warm until its own session ends.
        opentaskbar_design::d2d::release_transient_covers();
    }
    // Never steal focus from the window that caused the popup to dismiss
    // (including Windows screen capture). Only restore if we still own it.
    let owns_foreground = unsafe { GetForegroundWindow() } == hwnd;
    unsafe {
        DestroyWindow(hwnd);
    }
    // Focus return: best effort, only when the original window still exists.
    // Foreground-lock may refuse the request; leaving focus alone is still
    // preferable to stranding it on a destroyed popup HWND.
    if owns_foreground
        && !previous_foreground.is_null()
        && previous_foreground != hwnd
        && unsafe { IsWindow(previous_foreground) } != 0
    {
        unsafe {
            SetForegroundWindow(previous_foreground);
        }
    }
    if selected.is_none() && !state.recorded_close {
        record_closed(tag);
    }
    ACTIVE_FLYOUT_HWND.set(previous_flyout);
    if let Some(code) = quit_code {
        // A nested message loop must hand WM_QUIT back to its caller after cleanup.
        unsafe { PostQuitMessage(code) };
    }
    selected
}
