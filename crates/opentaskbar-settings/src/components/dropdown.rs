#![allow(clippy::unreadable_literal)]
use plainui::accessibility::{AccessibilityConfig, SemanticRole};
use plainui::components::{
    Button, ButtonSize as PlainButtonSize, ButtonStyleOverride, ButtonVariant as PlainButtonVariant,
};
use plainui::style::{Style, StyleColor};

use crate::components::*;
use crate::plainui_theme::rgba_u32_to_hsla;

const TRIGGER_PADDING_X: f32 = 11.0;

fn trigger_border_color(theme: &UiTheme, open: bool) -> u32 {
    if open {
        theme.line_strong
    } else {
        theme.border
    }
}

pub(super) fn trigger_style_override(theme: &UiTheme, open: bool) -> ButtonStyleOverride {
    let trigger_bg = if open {
        theme.surface_hover
    } else {
        theme.surface_muted
    };
    let trigger_border = trigger_border_color(theme, open);
    ButtonStyleOverride {
        background: Some(rgba_u32_to_hsla(trigger_bg)),
        foreground: Some(rgba_u32_to_hsla(theme.text_primary)),
        border_color: Some(rgba_u32_to_hsla(trigger_border)),
        hover_background: Some(rgba_u32_to_hsla(theme.surface_hover)),
        active_background: Some(rgba_u32_to_hsla(theme.surface_hover)),
    }
}

pub(super) fn trigger_focus_border_color(theme: &UiTheme, open: bool) -> u32 {
    if theme.focus_visible {
        theme.focus_indicator
    } else {
        trigger_border_color(theme, open)
    }
}

fn trigger_content_min_width(border_width: f32) -> f32 {
    (CONTROL_RAIL_WIDTH - TRIGGER_PADDING_X * 2.0 - border_width.max(0.0) * 2.0).max(0.0)
}

pub(super) fn trigger_content(
    theme: &UiTheme,
    open: bool,
    flag: Option<SharedString>,
    glyph: Option<&'static str>,
    label: impl IntoElement,
) -> Div {
    let rtl = opentaskbar_core::i18n::direction().is_rtl();
    let mut left = div()
        .flex()
        .flex_1()
        .items_center()
        .when(rtl, gpui::Styled::flex_row_reverse)
        .gap(px(8.0))
        .min_w_0()
        .overflow_hidden();
    if let Some(path) = flag {
        left = left.child(
            img(path)
                .w(px(18.0))
                .h(px(13.0))
                .rounded(px(2.5))
                .flex_shrink_0(),
        );
    } else if let Some(glyph) = glyph {
        left = left.child(icon_glyph(glyph, 12.0, theme.text_secondary));
    }
    div()
        .min_w(px(trigger_content_min_width(theme.border_width)))
        .flex()
        .items_center()
        .when(rtl, gpui::Styled::flex_row_reverse)
        .justify_between()
        .gap(px(10.0))
        .overflow_hidden()
        .child(left.child(label))
        .child(icon_glyph(
            if open { "\u{E70E}" } else { "\u{E70D}" },
            10.0,
            if open {
                theme.accent
            } else {
                theme.text_secondary
            },
        ))
}

/// Both picker types use the same trigger geometry and interaction styling.
pub(super) fn trigger_button(
    id: SharedString,
    label: SharedString,
    theme: &UiTheme,
    open: bool,
    content: impl IntoElement,
) -> Button {
    let focus_border = trigger_focus_border_color(theme, open);
    let border_width = theme.border_width;
    Button::with_id(id, label)
        .variant(PlainButtonVariant::Secondary)
        .size(PlainButtonSize::Md)
        .style_override(trigger_style_override(theme, open))
        .style(
            Style::new()
                .min_w(CONTROL_RAIL_WIDTH)
                .h(CONTROL_HEIGHT)
                .px(TRIGGER_PADDING_X)
                .rounded(CONTROL_RADIUS)
                .border_width(border_width),
        )
        .focus(move |style| {
            style
                .border_width(border_width)
                .border_color(StyleColor::Custom(rgba_u32_to_hsla(focus_border)))
        })
        .active(|style| style.opacity(0.88))
        .on_mouse_down(|_, _, cx| cx.stop_propagation())
        .content(content)
}

pub(super) const fn trigger_accessibility(open: bool, is_action_menu: bool) -> AccessibilityConfig {
    let role = if is_action_menu {
        SemanticRole::Button
    } else {
        SemanticRole::ComboBox
    };
    AccessibilityConfig::new().role(role).expanded(Some(open))
}

/// Dropdown trigger with UI Automation semantics. The PlainUI button keeps its
/// pointer and keyboard behaviour; its own node is hidden and replaced by one
/// that names the trigger after its setting row (falling back to the visible
/// label), reports the selection as the value, tracks keyboard focus and opens
/// or closes the menu for Invoke, Expand and Collapse.
pub(super) fn accessible_trigger(
    trigger_id: SharedString,
    open: bool,
    is_action_menu: bool,
    enabled: bool,
    label: SharedString,
    on_toggle: DropdownSelectHandler,
    button: impl FnOnce() -> Button + 'static,
) -> crate::a11y::Labelled {
    use plainui::accessibility::{AccessibilityInfo, wrap_accessible_with_actions};
    use plainui::semantic_actions::{ActionError, SemanticAction};
    let trigger_key = trigger_id.to_string();
    crate::a11y::focus_tracked(trigger_id.into(), move |scoped, focus, _, _| {
        if enabled && open {
            remember_trigger_focus(&trigger_key, &focus);
        }
        let click = on_toggle.clone();
        let mut element = button()
            .disabled(!enabled)
            .accessibility(trigger_accessibility(open, is_action_menu).hidden(true));
        if enabled {
            element = element
                .focus_handle(focus.clone())
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    click(window, cx);
                });
        }
        let element = element.into_any_element();
        let mut info = AccessibilityInfo::for_role(SemanticRole::Button);
        info.merge_config(&trigger_accessibility(open, is_action_menu));
        info.disabled = !enabled;
        if is_action_menu {
            info.name = Some(label);
        } else {
            info.name = Some(scoped.unwrap_or_else(|| label.clone()));
            info.value_text = Some(label);
            info.read_only = true;
        }
        wrap_accessible_with_actions(
            element,
            info,
            enabled.then_some(focus),
            std::rc::Rc::new(move |action, _, window, cx| {
                if !enabled {
                    return Err(ActionError::Disabled);
                }
                let toggle = match action {
                    SemanticAction::Invoke => true,
                    SemanticAction::Expand => !open,
                    SemanticAction::Collapse => open,
                    _ => return Err(ActionError::Unsupported),
                };
                if toggle {
                    on_toggle(window, cx);
                }
                Ok(())
            }),
        )
    })
}

/// Width of every dropdown popover. One value keeps the standard, action-menu
/// and searchable variants aligned.
pub(super) const MENU_WIDTH: f32 = 260.0;

/// One open dropdown menu: its highlighted row and scroll position. Only one
/// dropdown is open at a time (`SettingsView::open_dropdown` is a single slot),
/// so a single entry covers every menu on the page.
struct OpenMenu {
    id: String,
    active: usize,
    scroll: gpui::ScrollHandle,
}

thread_local! {
    static OPEN_MENU: RefCell<Option<OpenMenu>> = const { RefCell::new(None) };
}

/// Returns the highlighted row and scroll handle of the open `id` menu,
/// starting a fresh one (highlight on the selected option) when it just opened.
fn open_menu(id: &str, selected: usize) -> (usize, gpui::ScrollHandle, bool) {
    OPEN_MENU.with(|slot| {
        let mut slot = slot.borrow_mut();
        let just_opened = !matches!(slot.as_ref(), Some(menu) if menu.id == id);
        if just_opened {
            *slot = Some(OpenMenu {
                id: id.to_owned(),
                active: selected,
                scroll: gpui::ScrollHandle::new(),
            });
        }
        let Some(menu) = slot.as_ref() else {
            return (selected, gpui::ScrollHandle::new(), just_opened);
        };
        (menu.active, menu.scroll.clone(), just_opened)
    })
}

fn close_menu(id: &str) {
    OPEN_MENU.with(|slot| {
        if slot.borrow().as_ref().is_some_and(|menu| menu.id == id) {
            *slot.borrow_mut() = None;
        }
    });
}

/// Moves the highlighted row of the open `id` menu for a navigation key and
/// returns the new row.
fn move_active(id: &str, len: usize, key: &str) -> usize {
    OPEN_MENU.with(|slot| {
        let mut slot = slot.borrow_mut();
        let Some(menu) = slot.as_mut().filter(|menu| menu.id == id) else {
            return 0;
        };
        menu.active = match key {
            "home" => 0,
            "end" => len.saturating_sub(1),
            "up" => step_index(menu.active, len, -1, StepMode::Clamp),
            _ => step_index(menu.active, len, 1, StepMode::Clamp),
        };
        menu.active
    })
}

fn active_scroll_handle(id: &str) -> Option<gpui::ScrollHandle> {
    OPEN_MENU.with(|slot| {
        slot.borrow()
            .as_ref()
            .filter(|menu| menu.id == id)
            .map(|menu| menu.scroll.clone())
    })
}

/// Highlighted row of the open menu, read live so key handlers never act on a
/// value captured at render time.
fn active_index() -> usize {
    OPEN_MENU.with(|slot| slot.borrow().as_ref().map_or(0, |menu| menu.active))
}

thread_local! {
    /// Focus handle of the trigger whose menu is open, so closing the menu can
    /// hand keyboard focus back to it. Only one dropdown is open at a time.
    static OPEN_TRIGGER_FOCUS: RefCell<Option<(String, gpui::FocusHandle)>> =
        const { RefCell::new(None) };
}

fn remember_trigger_focus(trigger_id: &str, focus: &gpui::FocusHandle) {
    OPEN_TRIGGER_FOCUS.with(|slot| {
        *slot.borrow_mut() = Some((trigger_id.to_owned(), focus.clone()));
    });
}

fn restore_trigger_focus(trigger_id: &str, window: &mut gpui::Window, cx: &mut gpui::App) {
    OPEN_TRIGGER_FOCUS.with(|slot| {
        if let Some((id, focus)) = slot.borrow().as_ref()
            && id == trigger_id
        {
            focus.focus(window, cx);
        }
    });
}

fn dropdown_scroll_shell(
    id: &str,
    menu: gpui::Stateful<Div>,
    theme: &UiTheme,
    handle: &gpui::ScrollHandle,
) -> gpui::Stateful<Div> {
    div()
        .id(SharedString::from(format!("scroll-shell-{id}")))
        .relative()
        .child(menu)
        .child(
            div()
                .absolute()
                .top(px(4.0))
                .bottom(px(4.0))
                .when(!opentaskbar_ui::direction::direction().is_rtl(), |d| {
                    d.right(px(2.0))
                })
                .when(opentaskbar_ui::direction::direction().is_rtl(), |d| {
                    d.left(px(2.0))
                })
                .child(
                    plainui::components::Scrollbar::vertical(
                        SharedString::from(format!("scroll-bar-{id}")),
                        handle.clone(),
                    )
                    .visibility(plainui::components::ScrollbarVisibility::Auto)
                    .thickness(px(6.0))
                    .thumb_color(rgba_u32_to_hsla(theme.scrollbar_thumb)),
                ),
        )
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
    role: SemanticRole,
    close: Option<DropdownSelectHandler>,
) -> AnyElement {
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
    let rtl = opentaskbar_core::i18n::direction().is_rtl();
    let mut left = div()
        .flex()
        .flex_1()
        .items_center()
        .when(rtl, gpui::Styled::flex_row_reverse)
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

    let row_content = div()
        .w_full()
        .flex()
        .items_center()
        .when(rtl, gpui::Styled::flex_row_reverse)
        .justify_between()
        .gap(px(gap))
        .child(left)
        .when(opt.selected, |row| {
            row.child(icon_glyph("\u{E73E}", 11.0, accent))
        });

    let focus_border = if theme.focus_visible {
        theme.focus_indicator
    } else {
        0x00000000
    };
    let mut row_config = AccessibilityConfig::new().role(role);
    match role {
        SemanticRole::ListItem | SemanticRole::Option | SemanticRole::MenuItem => {
            row_config = row_config.selected(Some(opt.selected));
        }
        // Checkable menu rows carry their state as a toggle, not a selection.
        SemanticRole::MenuItemCheckbox => {
            row_config = row_config.checked(Some(opt.selected));
        }
        _ => {}
    }

    div()
        .w_full()
        .flex_shrink_0()
        .child(
            Button::with_id(SharedString::from(format!("{id}-{opt_index}")), "")
                .variant(PlainButtonVariant::Ghost)
                .size(PlainButtonSize::Sm)
                .full_width(true)
                .style_override(ButtonStyleOverride {
                    background: Some(rgba_u32_to_hsla(opt_bg)),
                    foreground: Some(rgba_u32_to_hsla(opt_fg)),
                    border_color: Some(rgba_u32_to_hsla(0x00000000)),
                    hover_background: Some(rgba_u32_to_hsla(opt_hover)),
                    active_background: Some(rgba_u32_to_hsla(opt_hover)),
                })
                .style(
                    Style::new()
                        .min_h(fonts::control_min_height(min_h, CONTROL_FONT_SIZE, 4.0))
                        .px(9.0)
                        .py(5.0)
                        .rounded(6.0)
                        .border_width(1.0),
                )
                .focus_style(
                    Style::new()
                        .border_width(1.0)
                        .border_color(rgba_u32_to_hsla(focus_border).into()),
                )
                .accessibility(row_config)
                .accessible_label(opt.label.clone())
                .content(row_content)
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    cb(window, cx);
                    if let Some(close) = &close {
                        close(window, cx);
                    }
                })
                // The menu container is the single tab stop; arrows move the
                // highlight, so rows must not each join the Tab order.
                .customize(|element| element.tab_stop(false)),
        )
        .into_any_element()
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

/// Popover shell whose UI Automation node wraps the painted menu, so the
/// reported bounds follow the viewport-flipped placement instead of the
/// deferred layout slot.
fn accessible_popover(
    menu: gpui::Stateful<Div>,
    info: plainui::accessibility::AccessibilityInfo,
    focus: gpui::FocusHandle,
    trigger_h: f32,
) -> AnyElement {
    deferred(ViewportPopover::new(
        plainui::accessibility::wrap_accessible(
            menu.occlude().into_any_element(),
            info,
            Some(focus),
        ),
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
    dropdown_with_state(id, theme, open, true, options, on_toggle)
}

/// [`dropdown`] with an explicit enabled state: a disabled trigger is a real
/// disabled control and its menu is never rendered.
pub fn dropdown_with_state(
    id: impl Into<SharedString>,
    theme: &UiTheme,
    open: bool,
    enabled: bool,
    options: Vec<DropdownOption>,
    on_toggle: impl Fn(&mut gpui::Window, &mut gpui::App) + 'static,
) -> Div {
    dropdown_labeled_with_state(id, theme, open, enabled, None, options, on_toggle)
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
    dropdown_labeled_with_state(id, theme, open, true, trigger_label, options, on_toggle)
}

/// [`dropdown_labeled`] with an explicit enabled state.
#[allow(clippy::too_many_arguments)]
pub fn dropdown_labeled_with_state(
    id: impl Into<SharedString>,
    theme: &UiTheme,
    open: bool,
    enabled: bool,
    trigger_label: Option<SharedString>,
    options: Vec<DropdownOption>,
    on_toggle: impl Fn(&mut gpui::Window, &mut gpui::App) + 'static,
) -> Div {
    let id: SharedString = id.into();
    let open = open && enabled;
    let is_action_menu = trigger_label.is_some();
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

    let ring = theme.focus_indicator;
    let trigger_content = trigger_content(
        theme,
        open,
        current_flag,
        current_glyph,
        div()
            .text_size(px(fonts::scaled_size(CONTROL_FONT_SIZE)))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(rgba(theme.text_primary))
            .whitespace_nowrap()
            .text_ellipsis()
            .overflow_hidden()
            .child(current_label.clone()),
    );

    // Keep OpenTaskbar's ViewportPopover controller (titlebar clearance, shared menu
    // width for long translations, zero exit-animation repaint loop, and root
    // outside-click/Escape coordination) while backing the trigger with PlainUI Button.
    let trigger_id = SharedString::from(format!("dd-trig-{id}"));
    let button_id = trigger_id.clone();
    let button_label = current_label.clone();
    let trigger_theme = *theme;
    let menu_name = current_label.clone();
    let inner_toggle: DropdownSelectHandler = std::rc::Rc::new(on_toggle);
    let toggle_id = id.clone();
    // Every toggle ends the current menu session: opening starts a fresh
    // highlight/scroll state on the next render, closing leaves none behind
    // even when the dropdown is never rendered closed (page switch).
    let on_toggle: DropdownSelectHandler = std::rc::Rc::new(move |window, cx| {
        close_menu(&toggle_id);
        inner_toggle(window, cx);
    });
    let trigger = accessible_trigger(
        trigger_id,
        open,
        is_action_menu,
        enabled,
        current_label,
        on_toggle.clone(),
        move || {
            trigger_button(
                button_id,
                button_label,
                &trigger_theme,
                open,
                trigger_content,
            )
        },
    );

    let mut wrap = div().relative().flex_shrink_0().child(trigger);

    if open {
        let selected = options.iter().position(|opt| opt.selected).unwrap_or(0);
        let (active, handle, just_opened) = open_menu(id.as_ref(), selected);
        let active = active.min(options.len().saturating_sub(1));
        let checkable = is_action_menu && options.iter().any(|opt| opt.selected);
        let row_role = if !is_action_menu {
            SemanticRole::ListItem
        } else if checkable {
            // Labeled dropdowns (watchlists) toggle several options; each row
            // must expose its checked state, not just look like a command.
            SemanticRole::MenuItemCheckbox
        } else {
            SemanticRole::MenuItem
        };
        let mut menu_list = div()
            .id(SharedString::from(format!("dd-menu-{id}")))
            .w(px(MENU_WIDTH))
            .max_h(px(POPOVER_MAX_H))
            .overflow_y_scroll()
            .track_scroll(&handle)
            .on_scroll(|_, _, cx| {
                // The wheel belongs to the menu; without this the settings page
                // scrolls underneath it at the same time.
                cx.stop_propagation();
                cx.refresh_windows();
            })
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
            let select = opt.on_select.clone();
            let row_menu_id = id.clone();
            let on_select: DropdownSelectHandler =
                std::rc::Rc::new(move |window: &mut gpui::Window, cx: &mut gpui::App| {
                    // Activating a row ends the menu session even when its handler
                    // clears `open_dropdown` without going through the toggle.
                    close_menu(&row_menu_id);
                    select(window, cx);
                });
            let opt = DropdownOption {
                on_select,
                ..opt.clone()
            };
            menu_list = menu_list.child(dropdown_option_row(
                &format!("dd-opt-{id}"),
                theme,
                idx,
                &opt,
                idx == active,
                ring,
                30.0,
                10.0,
                row_role,
                None,
            ));
        }

        // One handler per row: Enter reads the live highlight instead of the
        // handler captured when this frame rendered.
        let handlers: Vec<DropdownSelectHandler> =
            options.iter().map(|opt| opt.on_select.clone()).collect();
        let labels: Vec<SharedString> = options.iter().map(|opt| opt.label.clone()).collect();
        let menu_id = id.clone();
        let menu_theme = *theme;
        let menu_len = options.len();
        let menu_scroll = handle.clone();
        let menu = crate::a11y::focus_tracked(
            gpui::ElementId::Name(SharedString::from(format!("dd-menu-focus-{id}"))),
            move |_, focus, window, cx| {
                if just_opened {
                    menu_scroll.scroll_to_item(active);
                    focus.focus(window, cx);
                }
                let key_id = menu_id.clone();
                let key_toggle = on_toggle.clone();
                let key_handler = move |event: &gpui::KeyDownEvent,
                                        window: &mut gpui::Window,
                                        cx: &mut gpui::App| {
                    match event.keystroke.key.as_str() {
                        "up" | "down" | "home" | "end" => {
                            let active =
                                move_active(&key_id, menu_len, event.keystroke.key.as_str());
                            if let Some(scroll) = active_scroll_handle(&key_id) {
                                scroll.scroll_to_item(active);
                            }
                            cx.stop_propagation();
                            cx.refresh_windows();
                        }
                        "enter" => {
                            let active = active_index();
                            // Close first: the option handler may also close
                            // the dropdown, and toggling afterwards would
                            // reopen it.
                            key_toggle(window, cx);
                            restore_trigger_focus(&format!("dd-trig-{key_id}"), window, cx);
                            if let Some(handler) = handlers.get(active) {
                                handler(window, cx);
                            }
                            cx.stop_propagation();
                        }
                        _ => {}
                    }
                };
                // Tab and Escape are keymap actions dispatched before
                // `on_key_down` listeners, so the focused menu handles them as
                // actions (leaf-first). Tab closes the menu and leaves the
                // action to the root handler so navigation continues; Escape
                // restores the trigger and consumes the action.
                let tab_toggle = on_toggle.clone();
                let on_tab_next =
                    move |_: &crate::TabNext, window: &mut gpui::Window, cx: &mut gpui::App| {
                        tab_toggle(window, cx);
                        // Action handlers consume by default; let the root
                        // TabNext handler continue navigation from here.
                        cx.propagate();
                    };
                let prev_toggle = on_toggle.clone();
                let on_tab_prev =
                    move |_: &crate::TabPrevious, window: &mut gpui::Window, cx: &mut gpui::App| {
                        prev_toggle(window, cx);
                        cx.propagate();
                    };
                let escape_id = menu_id.clone();
                let escape_toggle = on_toggle.clone();
                let on_escape = move |_: &crate::CloseWidgetPanel,
                                      window: &mut gpui::Window,
                                      cx: &mut gpui::App| {
                    escape_toggle(window, cx);
                    restore_trigger_focus(&format!("dd-trig-{escape_id}"), window, cx);
                    cx.stop_propagation();
                };
                let mut info =
                    plainui::accessibility::AccessibilityInfo::for_role(if is_action_menu {
                        plainui::accessibility::SemanticRole::Menu
                    } else {
                        plainui::accessibility::SemanticRole::ListBox
                    });
                // The row-scoped setting name names the menu; the current
                // value is only a fallback outside a setting row.
                info.name = Some(crate::a11y::scoped_name().unwrap_or_else(|| menu_name.clone()));
                // The highlighted row is the menu's value, so assistive
                // technology follows arrow-key movement.
                info.value_text = labels.get(active_index()).cloned();
                let menu_element = apply_focus_ring(
                    menu_list
                        .track_focus(&focus)
                        .tab_index(0)
                        .on_key_down(key_handler)
                        .on_action(on_tab_next)
                        .on_action(on_tab_prev)
                        .on_action(on_escape),
                    &menu_theme,
                    FocusPolicy::FocusVisible,
                );
                accessible_popover(
                    dropdown_scroll_shell(
                        menu_id.as_ref(),
                        menu_element,
                        &menu_theme,
                        &menu_scroll,
                    ),
                    info,
                    focus,
                    CONTROL_HEIGHT,
                )
            },
        );

        wrap = wrap.child(menu);
    } else {
        close_menu(id.as_ref());
    }

    wrap
}

#[cfg(test)]
mod tests {
    use opentaskbar_core::settings::SurfaceBackground;

    use super::*;

    #[test]
    fn trigger_style_override_reflects_open_closed_and_theme_surfaces() {
        for (is_dark, background, opacity) in [
            (false, SurfaceBackground::Solid, 1.0),
            (true, SurfaceBackground::Solid, 1.0),
            (true, SurfaceBackground::TrueBlack, 1.0),
            (true, SurfaceBackground::Glass, 0.65),
            (false, SurfaceBackground::Glass, 0.65),
        ] {
            let theme = UiTheme::for_settings_background(is_dark, background, opacity);

            let closed = trigger_style_override(&theme, false);
            assert_eq!(
                closed.background,
                Some(rgba_u32_to_hsla(theme.surface_muted))
            );
            assert_eq!(
                closed.foreground,
                Some(rgba_u32_to_hsla(theme.text_primary))
            );
            assert_eq!(closed.border_color, Some(rgba_u32_to_hsla(theme.border)));
            assert_eq!(
                closed.hover_background,
                Some(rgba_u32_to_hsla(theme.surface_hover))
            );
            assert_eq!(
                closed.active_background,
                Some(rgba_u32_to_hsla(theme.surface_hover))
            );

            let open = trigger_style_override(&theme, true);
            assert_eq!(open.background, Some(rgba_u32_to_hsla(theme.surface_hover)));
            assert_eq!(open.foreground, Some(rgba_u32_to_hsla(theme.text_primary)));
            assert_eq!(open.border_color, Some(rgba_u32_to_hsla(theme.line_strong)));
        }
    }

    #[test]
    fn trigger_focus_border_respects_focus_visible_modality() {
        let keyboard = UiTheme::for_settings_background(true, SurfaceBackground::Solid, 1.0)
            .with_focus_visible(true);
        assert_eq!(
            trigger_focus_border_color(&keyboard, false),
            keyboard.focus_indicator
        );
        assert_eq!(
            trigger_focus_border_color(&keyboard, true),
            keyboard.focus_indicator
        );

        let pointer = keyboard.with_focus_visible(false);
        assert_eq!(trigger_focus_border_color(&pointer, false), pointer.border);
        assert_eq!(
            trigger_focus_border_color(&pointer, true),
            pointer.line_strong
        );
    }

    #[test]
    fn trigger_content_min_width_accounts_for_padding_and_border_width() {
        assert_eq!(trigger_content_min_width(1.0), CONTROL_RAIL_WIDTH - 24.0);
        assert_eq!(trigger_content_min_width(2.0), CONTROL_RAIL_WIDTH - 26.0);
        assert_eq!(trigger_content_min_width(-1.0), CONTROL_RAIL_WIDTH - 22.0);
        assert_eq!(trigger_content_min_width(200.0), 0.0);
    }

    #[test]
    fn trigger_accessibility_sets_role_and_expanded_state() {
        let closed_select = trigger_accessibility(false, false);
        assert_eq!(closed_select.role, Some(SemanticRole::ComboBox));
        assert_eq!(closed_select.expanded, Some(false));

        let open_select = trigger_accessibility(true, false);
        assert_eq!(open_select.role, Some(SemanticRole::ComboBox));
        assert_eq!(open_select.expanded, Some(true));

        let closed_menu = trigger_accessibility(false, true);
        assert_eq!(closed_menu.role, Some(SemanticRole::Button));
        assert_eq!(closed_menu.expanded, Some(false));

        let open_menu = trigger_accessibility(true, true);
        assert_eq!(open_menu.role, Some(SemanticRole::Button));
        assert_eq!(open_menu.expanded, Some(true));
    }
}
