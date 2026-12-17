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
    label: SharedString,
    on_toggle: DropdownSelectHandler,
    button: impl FnOnce() -> Button + 'static,
) -> crate::a11y::Labelled {
    use plainui::accessibility::{AccessibilityInfo, wrap_accessible_with_actions};
    use plainui::semantic_actions::{ActionError, SemanticAction};
    crate::a11y::focus_tracked(trigger_id.into(), move |scoped, focus, _, _| {
        let click = on_toggle.clone();
        let element = button()
            .accessibility(trigger_accessibility(open, is_action_menu).hidden(true))
            .focus_handle(focus.clone())
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                click(window, cx);
            })
            .into_any_element();
        let mut info = AccessibilityInfo::for_role(SemanticRole::Button);
        info.merge_config(&trigger_accessibility(open, is_action_menu));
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
            Some(focus),
            std::rc::Rc::new(move |action, _, window, cx| {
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
    _count: usize,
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
                .right(px(2.0))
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

    let row_content = div()
        .w_full()
        .flex()
        .items_center()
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
                .accessibility(
                    AccessibilityConfig::new()
                        .role(SemanticRole::ListItem)
                        .selected(Some(opt.selected)),
                )
                .accessible_label(opt.label.clone())
                .content(row_content)
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    cb(window, cx);
                    if let Some(close) = &close {
                        close(window, cx);
                    }
                }),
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
    let focus_border = trigger_focus_border_color(theme, open);
    let border_width = theme.border_width;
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
            .child(current_label.clone()),
    );

    let trigger_content = div()
        .min_w(px(trigger_content_min_width(border_width)))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .overflow_hidden()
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

    // Keep OpenTaskbar's ViewportPopover controller (titlebar clearance, 260 px menu
    // width for long translations, zero exit-animation repaint loop, and root
    // outside-click/Escape coordination) while backing the trigger with PlainUI Button.
    let trigger_id = SharedString::from(format!("dd-trig-{id}"));
    let button_id = trigger_id.clone();
    let button_label = current_label.clone();
    let style_override = trigger_style_override(theme, open);
    let trigger = accessible_trigger(
        trigger_id,
        open,
        is_action_menu,
        current_label,
        std::rc::Rc::new(on_toggle),
        move || {
            Button::with_id(button_id, button_label)
                .variant(PlainButtonVariant::Secondary)
                .size(PlainButtonSize::Md)
                .style_override(style_override)
                .style(
                    Style::new()
                        .min_w(CONTROL_RAIL_WIDTH)
                        .h(CONTROL_HEIGHT)
                        .px(TRIGGER_PADDING_X)
                        .rounded(CONTROL_RADIUS)
                        .border_width(border_width),
                )
                .focus(move |s| {
                    s.border_width(border_width)
                        .border_color(StyleColor::Custom(rgba_u32_to_hsla(focus_border)))
                })
                .active(|s| s.opacity(0.88))
                .on_mouse_down(|_, _, cx| cx.stop_propagation())
                .content(trigger_content)
        },
    );

    let mut wrap = div().relative().flex_shrink_0().child(trigger);

    if open {
        let handle = dropdown_scroll_handle(id.as_ref());
        let mut menu_list = div()
            .id(SharedString::from(format!("dd-menu-{id}")))
            .w(px(260.0))
            .max_h(px(POPOVER_MAX_H))
            .overflow_y_scroll()
            .track_scroll(&handle)
            .on_scroll(|_, _, cx| cx.refresh_windows())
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
