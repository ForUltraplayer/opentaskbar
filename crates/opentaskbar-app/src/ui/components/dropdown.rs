#![allow(clippy::unreadable_literal)]
use crate::ui::components::*;

thread_local! {
    static DROPDOWN_SCROLL: RefCell<Option<(String, gpui::ScrollHandle)>> = const { RefCell::new(None) };
}

fn dropdown_scroll_handle(id: &str) -> gpui::ScrollHandle {
    DROPDOWN_SCROLL.with(|slot| {
        let mut slot = slot.borrow_mut();
        if let Some((key, handle)) = slot.as_ref()
            && key == id
        {
            return handle.clone();
        }
        let handle = gpui::ScrollHandle::new();
        *slot = Some((id.to_owned(), handle.clone()));
        handle
    })
}

fn dropdown_scroll_shell(
    id: &str,
    menu: gpui::Stateful<Div>,
    theme: &UiTheme,
    handle: &gpui::ScrollHandle,
    count: usize,
) -> gpui::Stateful<Div> {
    // Prefer the measured scroll extent once the menu has laid out: wrapped
    // two-line options make the single-line estimate too short, which drew an
    // oversized, mispositioned thumb. The estimate is only a first-frame
    // fallback before `max_offset` is populated.
    let estimate =
        count as f32 * (fonts::control_min_height(30.0, CONTROL_FONT_SIZE, 4.0) + 2.0) + 8.0;
    let viewport = POPOVER_MAX_H;
    let measured: f32 = handle.max_offset().height.into();
    let content = if measured > 0.0 {
        viewport + measured
    } else {
        estimate
    };
    let mut shell = div()
        .id(SharedString::from(format!("scroll-shell-{id}")))
        .relative()
        .child(menu);
    if content > viewport {
        let track = viewport - 12.0;
        let thumb = (track * viewport / content).max(16.0);
        let offset: f32 = (-handle.offset().y).into();
        let fraction = (offset / (content - viewport)).clamp(0.0, 1.0);
        shell = shell.child(
            div()
                .absolute()
                .right(px(3.0))
                .top(px(6.0 + fraction * (track - thumb)))
                .w(px(3.0))
                .h(px(thumb))
                .rounded(px(2.0))
                .bg(rgba(theme.scrollbar_thumb)),
        );
    }
    shell
}

/// One popover row shared by all three dropdown builders. `min_h`/`gap` are the
/// only visual differences between the standard, action-menu and searchable
/// variants; event plumbing (`stop_propagation`, select, optional close) is
/// identical and therefore lives here exactly once.
#[allow(clippy::too_many_arguments)]
pub fn dropdown_option_row(
    id: &str,
    theme: &UiTheme,
    opt_index: usize,
    opt: &DropdownOption,
    is_active: bool,
    accent: u32,
    min_h: f32,
    gap: f32,
    close: Option<DropdownSelectHandler>,
) -> gpui::Stateful<Div> {
    let opt_bg = if is_active {
        theme.accent_soft
    } else {
        0x00000000
    };
    let opt_fg = if is_active {
        theme.accent
    } else {
        theme.text_primary
    };
    let opt_hover = if is_active {
        theme.accent_soft
    } else {
        theme.surface_hover
    };
    let cb = opt.on_select.clone();
    let mut left = div()
        .flex()
        .flex_1()
        .items_center()
        .gap(px(8.0))
        .min_w_0()
        .overflow_hidden();
    if let Some(path) = &opt.flag_path {
        left = left.child(
            img(path.clone())
                .w(px(18.0))
                .h(px(13.0))
                .rounded(px(2.5))
                .flex_shrink_0(),
        );
    } else if let Some(glyph) = opt.glyph {
        left = left.child(icon_glyph(glyph, 12.0, opt_fg));
    }
    left = left.child(
        div()
            .text_size(px(fonts::scaled_size(CONTROL_FONT_SIZE)))
            .font_weight(if is_active {
                gpui::FontWeight::SEMIBOLD
            } else {
                gpui::FontWeight::MEDIUM
            })
            .text_color(rgba(opt_fg))
            .whitespace_nowrap()
            .text_ellipsis()
            .overflow_hidden()
            .child(opt.label.clone()),
    );

    apply_focus_ring(
        div()
            .id(SharedString::from(format!("{id}-{opt_index}")))
            .w_full()
            // Rows live in a height-capped flex column: without this a wrapped
            // two-line label would shrink the row to `min_h` and overlap its
            // neighbours instead of scrolling.
            .flex_shrink_0()
            .min_h(px(fonts::control_min_height(min_h, CONTROL_FONT_SIZE, 4.0)))
            .px(px(9.0))
            .py(px(5.0))
            .rounded(px(6.0))
            .border_1()
            .border_color(rgba(0))
            .bg(rgba(opt_bg))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(gap))
            .cursor_pointer()
            .tab_index(0),
        theme,
        FocusPolicy::FocusVisible,
    )
    .hover(move |s| s.bg(rgba(opt_hover)))
    .on_click(move |_, window, cx| {
        cx.stop_propagation();
        cb(window, cx);
        if let Some(close) = &close {
            close(window, cx);
        }
    })
    .child(left)
    .when(opt.selected, |row| {
        row.child(icon_glyph("\u{E73E}", 11.0, accent))
    })
}

/// Shared deferred popover shell for all three dropdown builders: viewport-aware placement
/// (flips above the trigger near the window bottom) and an occluding menu so clicks inside
/// it never reach the owner card.
pub fn dropdown_popover(menu: gpui::Stateful<Div>, trigger_h: f32) -> AnyElement {
    deferred(ViewportPopover::new(
        menu.occlude().into_any_element(),
        trigger_h,
    ))
    .with_priority(1)
    .into_any_element()
}

/// Custom desktop dropdown replacing `segmented_track` with optional country flag images
/// and a deferred floating popover menu that never clips inside cards or scroll views.
pub fn dropdown(
    id: impl Into<SharedString>,
    theme: &UiTheme,
    open: bool,
    options: Vec<DropdownOption>,
    on_toggle: impl Fn(&mut gpui::Window, &mut gpui::App) + 'static,
) -> Div {
    dropdown_labeled(id, theme, open, None, options, on_toggle)
}

/// Same dropdown, but with an explicit trigger label (used by compact `...` action menus
/// where the trigger must not show the name of the first action).
pub fn dropdown_labeled(
    id: impl Into<SharedString>,
    theme: &UiTheme,
    open: bool,
    trigger_label: Option<SharedString>,
    options: Vec<DropdownOption>,
    on_toggle: impl Fn(&mut gpui::Window, &mut gpui::App) + 'static,
) -> Div {
    let id: SharedString = id.into();
    let current_label = trigger_label.unwrap_or_else(|| {
        options
            .iter()
            .find(|o| o.selected)
            .or_else(|| options.first())
            .map(|o| o.label.clone())
            .unwrap_or_default()
    });
    let current_flag = options
        .iter()
        .find(|o| o.selected)
        .or_else(|| options.first())
        .and_then(|o| o.flag_path.clone());
    let current_glyph = options
        .iter()
        .find(|o| o.selected)
        .or_else(|| options.first())
        .and_then(|o| o.glyph);

    let trigger_bg = if open {
        theme.surface_hover
    } else {
        theme.surface_muted
    };
    let trigger_border = if open {
        theme.line_strong
    } else {
        theme.border
    };
    let hover_bg = theme.surface_hover;

    let ring = theme.focus_indicator;
    let mut trigger_left = div()
        .flex()
        .flex_1()
        .items_center()
        .gap(px(8.0))
        .min_w_0()
        .overflow_hidden();
    if let Some(path) = current_flag {
        trigger_left = trigger_left.child(
            img(path)
                .w(px(18.0))
                .h(px(13.0))
                .rounded(px(2.5))
                .flex_shrink_0(),
        );
    } else if let Some(g) = current_glyph {
        trigger_left = trigger_left.child(icon_glyph(g, 12.0, theme.text_secondary));
    }
    trigger_left = trigger_left.child(
        div()
            .text_size(px(fonts::scaled_size(CONTROL_FONT_SIZE)))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(rgba(theme.text_primary))
            .whitespace_nowrap()
            .text_ellipsis()
            .overflow_hidden()
            .child(current_label),
    );

    let trigger = apply_focus_ring(
        div()
            .id(SharedString::from(format!("dd-trig-{id}")))
            .min_w(px(CONTROL_RAIL_WIDTH))
            .h(px(CONTROL_HEIGHT))
            .px(px(11.0))
            .rounded(px(CONTROL_RADIUS))
            .bg(rgba(trigger_bg))
            .border_1()
            .border_color(rgba(trigger_border))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .cursor_pointer()
            .tab_index(0),
        theme,
        FocusPolicy::FocusVisible,
    )
    .hover(move |s| s.bg(rgba(hover_bg)))
    .active(|s| s.opacity(0.88))
    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
    .on_click(move |_, window, cx| {
        cx.stop_propagation();
        on_toggle(window, cx);
    })
    .child(trigger_left)
    .child(icon_glyph(
        if open { "\u{E70E}" } else { "\u{E70D}" },
        10.0,
        if open {
            theme.accent
        } else {
            theme.text_secondary
        },
    ));

    let mut wrap = div().relative().flex_shrink_0().child(trigger);

    if open {
        let handle = dropdown_scroll_handle(id.as_ref());
        let mut menu_list = div()
            .id(SharedString::from(format!("dd-menu-{id}")))
            .w(px(260.0))
            .max_h(px(POPOVER_MAX_H))
            .overflow_y_scroll()
            .track_scroll(&handle)
            .on_scroll_wheel(|_, _, cx| cx.refresh_windows())
            .p(px(4.0))
            .rounded(px(POPOVER_RADIUS))
            .bg(rgba(theme.popover_bg))
            .border_1()
            .border_color(rgba(theme.border))
            .flex()
            .flex_col()
            .gap(px(2.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            });

        for (idx, opt) in options.iter().enumerate() {
            menu_list = menu_list.child(dropdown_option_row(
                &format!("dd-opt-{id}"),
                theme,
                idx,
                opt,
                opt.selected,
                ring,
                30.0,
                10.0,
                None,
            ));
        }

        wrap = wrap.child(dropdown_popover(
            dropdown_scroll_shell(id.as_ref(), menu_list, theme, &handle, options.len()),
            CONTROL_HEIGHT,
        ));
    }

    wrap
}

/// Compact square vertical three-dots (`⋮`) action menu button with no extra prefix/chevron
/// glyphs on the trigger, opening a right-aligned popover with per-option Fluent icons.
pub fn icon_action_menu(
    id: impl Into<SharedString>,
    theme: &UiTheme,
    open: bool,
    options: Vec<DropdownOption>,
    on_toggle: impl Fn(&mut gpui::Window, &mut gpui::App) + 'static,
) -> Div {
    let id: SharedString = id.into();
    let trigger_bg = if open {
        theme.surface_hover
    } else {
        theme.surface_muted
    };
    let trigger_border = if open {
        theme.line_strong
    } else {
        theme.border
    };
    let hover_bg = theme.surface_hover;
    let ring = theme.focus_indicator;
    let dot_color = if open {
        theme.accent
    } else {
        theme.text_secondary
    };

    let dot = move || {
        div()
            .w(px(3.0))
            .h(px(3.0))
            .rounded(px(999.0))
            .bg(rgba(dot_color))
    };

    let toggle_mouse = std::rc::Rc::new(on_toggle);
    let toggle_key = toggle_mouse.clone();
    let trigger = apply_focus_ring(
        div()
            .id(SharedString::from(format!("icon-act-trig-{id}")))
            .w(px(30.0))
            .h(px(30.0))
            .rounded(px(CONTROL_RADIUS))
            .bg(rgba(trigger_bg))
            .border_1()
            .border_color(rgba(trigger_border))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(2.5))
            .cursor_pointer()
            .tab_index(0),
        theme,
        FocusPolicy::FocusVisible,
    )
    .hover(move |s| s.bg(rgba(hover_bg)))
    .active(|s| s.opacity(0.86))
    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
        cx.stop_propagation();
        toggle_mouse(window, cx);
    })
    .on_click(move |event, window, cx| {
        if event.is_keyboard() {
            cx.stop_propagation();
            toggle_key(window, cx);
        }
    })
    .child(dot())
    .child(dot())
    .child(dot());

    let mut wrap = div().relative().flex_shrink_0().child(trigger);

    if open {
        let handle = dropdown_scroll_handle(id.as_ref());
        let mut menu_list = div()
            .id(SharedString::from(format!("icon-act-menu-{id}")))
            .w(px(196.0))
            .max_h(px(POPOVER_MAX_H))
            .overflow_y_scroll()
            .track_scroll(&handle)
            .on_scroll_wheel(|_, _, cx| cx.refresh_windows())
            .p(px(4.0))
            .rounded(px(POPOVER_RADIUS))
            .bg(rgba(theme.popover_bg))
            .border_1()
            .border_color(rgba(theme.border))
            .flex()
            .flex_col()
            .gap(px(2.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            });

        for (idx, opt) in options.iter().enumerate() {
            menu_list = menu_list.child(dropdown_option_row(
                &format!("icon-act-opt-{id}"),
                theme,
                idx,
                opt,
                opt.selected,
                ring,
                30.0,
                8.0,
                None,
            ));
        }

        wrap = wrap.child(dropdown_popover(
            dropdown_scroll_shell(id.as_ref(), menu_list, theme, &handle, options.len()),
            30.0,
        ));
    }

    wrap
}
