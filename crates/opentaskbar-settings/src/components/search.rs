#![allow(clippy::assigning_clones, clippy::map_unwrap_or)]
use crate::components::*;
use plainui::components::Typography;
use plainui::semantic::SemanticColor;
use plainui::style::{Style, StyleOverflow};
use plainui::tokens::{TextSize, Weight};

/// Case- and accent-insensitive fold used by the searchable pickers.
///
/// The shared core implementation folds Turkish dotted/dotless `i` together, strips
/// combining marks and Latin/Greek diacritics. Only the comparison copy is folded; the
/// original catalogue labels are always displayed unchanged.
pub use opentaskbar_core::text::fold_search_text;

/// Indices of options matching every whitespace-separated query token.
pub fn filter_dropdown_options(options: &[DropdownOption], query: &str) -> Vec<usize> {
    let tokens: Vec<String> = fold_search_text(query.trim())
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    options
        .iter()
        .enumerate()
        .filter(|(_, option)| {
            let haystack = fold_search_text(&option.label);
            tokens.iter().all(|token| haystack.contains(token))
        })
        .map(|(index, _)| index)
        .collect()
}

/// Lightweight content signature: a same-length replacement list (locale
/// change, reloaded cities, changed selection) must invalidate the filter cache.
#[must_use]
pub fn options_fingerprint(options: &[DropdownOption]) -> u64 {
    use std::hash::{Hash, Hasher};

    let mut hash = std::collections::hash_map::DefaultHasher::new();
    for option in options {
        option.label.hash(&mut hash);
        option.flag_path.hash(&mut hash);
        option.glyph.hash(&mut hash);
        option.selected.hash(&mut hash);
    }
    hash.finish()
}

/// Single scroll bound for both the keyboard and wheel handlers.
#[must_use]
pub fn clamp_scroll_top(top: usize, len: usize, viewport: usize) -> usize {
    top.min(len.saturating_sub(viewport))
}

/// Maps one raw wheel delta (in pixels) to a new virtualized `scroll_top`.
///
/// Mirrors GPUI's `ScrollDelta::pixel_delta(px(SEARCH_ROW_H_PX))` followed by
/// the same row rounding and clamp used by the wheel event handler, but stays
/// free of window/app state so it can be unit tested exhaustively.
///
/// GPUI delivers negative `delta_px` when scrolling down (moving toward later
/// rows) and positive `delta_px` when scrolling up (moving toward row 0).
#[must_use]
pub fn scroll_top_from_wheel(
    scroll_top: usize,
    delta_px: f32,
    len: usize,
    viewport: usize,
) -> usize {
    if delta_px == 0.0 {
        return clamp_scroll_top(scroll_top, len, viewport);
    }
    let rows = (-delta_px / SEARCH_ROW_H_PX).round() as isize;
    clamp_scroll_top((scroll_top as isize + rows).max(0) as usize, len, viewport)
}

/// Half-open range of filtered rows that should be materialised by the
/// virtualized dropdown. Overscan is clamped at both ends so a short list never
/// produces indices outside `0..total`.
#[must_use]
pub fn visible_row_range(
    total: usize,
    scroll_top: usize,
    viewport: usize,
    overscan: usize,
) -> Range<usize> {
    if total == 0 || viewport == 0 {
        return 0..0;
    }
    let viewport = viewport.min(total);
    let start = scroll_top.min(total - viewport);
    let before = overscan.min(start);
    let after = overscan.min(total - start - viewport);
    (start - before)..(start + viewport + after)
}

/// Returns the scroll offset that keeps `active` inside the viewport, without
/// moving the window when the active row is already visible.
#[must_use]
pub fn scroll_top_for_active(active: usize, scroll_top: usize, viewport: usize) -> usize {
    if viewport == 0 {
        return 0;
    }
    if active < scroll_top {
        active
    } else if active >= scroll_top.saturating_add(viewport) {
        active + 1 - viewport
    } else {
        scroll_top
    }
}

/// Empty-state text comes from the shared `SearchNoResults` locale key (
/// ships all 14 translations). The legacy per-caller message is retained in the
/// signature for API compatibility but is deliberately not used.
pub fn no_results_message() -> SharedString {
    SharedString::from(loc::t("SearchNoResults"))
}

/// Single row builder, reused for every virtualized row (recycling): the element
/// tree only ever holds `viewport + 2 * overscan` instances of this shape.
pub fn searchable_row(
    id: &str,
    theme: &UiTheme,
    opt_index: usize,
    opt: &DropdownOption,
    is_active: bool,
    accent: u32,
    close: DropdownSelectHandler,
) -> AnyElement {
    dropdown_option_row(
        &format!("sdd-opt-{id}"),
        theme,
        opt_index,
        opt,
        is_active,
        accent,
        SEARCH_ROW_H_PX,
        10.0,
        plainui::accessibility::SemanticRole::ListItem,
        Some(close),
    )
}

/// Caret built at layout time: the render pass has no `Window`, so the blink
/// state can only be resolved from the live focus when the element is laid out.
struct FocusCaret {
    id: SharedString,
    focus: FocusHandle,
    color: u32,
}

impl gpui::Element for FocusCaret {
    type RequestLayoutState = AnyElement;
    type PrepaintState = ();

    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut gpui::Window,
        cx: &mut gpui::App,
    ) -> (gpui::LayoutId, AnyElement) {
        let mut caret = opentaskbar_ui::text_input::blinking_caret(
            self.id.clone(),
            self.color,
            self.focus.is_focused(window),
        );
        let layout = caret.request_layout(window, cx);
        (layout, caret)
    }

    fn prepaint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: gpui::Bounds<gpui::Pixels>,
        child: &mut AnyElement,
        window: &mut gpui::Window,
        cx: &mut gpui::App,
    ) {
        child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: gpui::Bounds<gpui::Pixels>,
        child: &mut AnyElement,
        _prepaint: &mut (),
        window: &mut gpui::Window,
        cx: &mut gpui::App,
    ) {
        child.paint(window, cx);
    }
}

/// Dropdown with a text field pinned above the option list. Filtering is pure
/// ([`filter_dropdown_options`]); keyboard navigation, Enter and Escape are handled here while
/// text edits are delegated to `handlers.on_key_down`. The plain [`dropdown`] is untouched.
#[allow(clippy::too_many_arguments)]
pub fn searchable_dropdown(
    id: impl Into<SharedString>,
    theme: &UiTheme,
    open: bool,
    state: &SearchableDropdownState,
    focus: &FocusHandle,
    options: &[DropdownOption],
    placeholder: impl Into<SharedString>,
    empty_message: impl Into<SharedString>,
    handlers: SearchableDropdownHandlers,
) -> Div {
    searchable_dropdown_with_state(
        id,
        theme,
        open,
        true,
        state,
        focus,
        options,
        placeholder,
        empty_message,
        handlers,
    )
}

/// [`searchable_dropdown`] with an explicit enabled state for dependent rows.
#[allow(clippy::too_many_arguments)]
pub fn searchable_dropdown_with_state(
    id: impl Into<SharedString>,
    theme: &UiTheme,
    open: bool,
    enabled: bool,
    state: &SearchableDropdownState,
    focus: &FocusHandle,
    options: &[DropdownOption],
    placeholder: impl Into<SharedString>,
    _empty_message: impl Into<SharedString>,
    handlers: SearchableDropdownHandlers,
) -> Div {
    let id: SharedString = id.into();
    let open = open && enabled;
    let placeholder: SharedString = placeholder.into();
    let SearchableDropdownHandlers {
        on_toggle,
        on_key_down,
        on_close,
        active: read_active,
    } = handlers;

    let current = options
        .iter()
        .find(|option| option.selected)
        .or_else(|| options.first());
    let current_label = current
        .map(|option| option.label.clone())
        .unwrap_or_else(|| placeholder.clone());
    let current_flag = current.and_then(|option| option.flag_path.clone());
    let current_glyph = current.and_then(|option| option.glyph);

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
    } else if let Some(glyph) = current_glyph {
        trigger_left = trigger_left.child(icon_glyph(glyph, 12.0, theme.text_secondary));
    }
    trigger_left = trigger_left.child(
        Typography::new(current_label.clone())
            .size(TextSize::Base)
            .weight(Weight::Medium)
            .color(SemanticColor::Foreground)
            .style(Style::new().overflow(StyleOverflow::Hidden)),
    );

    let trigger_content = div()
        .min_w(px((CONTROL_RAIL_WIDTH - 24.0).max(0.0)))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(10.0))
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

    let trigger_id = SharedString::from(format!("sdd-trig-{id}"));
    let button_id = trigger_id.clone();
    let style_override = super::dropdown::trigger_style_override(theme, open);
    let focus_border = super::dropdown::trigger_focus_border_color(theme, open);
    let trigger = super::dropdown::accessible_trigger(
        trigger_id,
        open,
        false,
        enabled,
        current_label,
        on_toggle,
        move || {
            plainui::components::Button::with_id(button_id, "")
                .variant(plainui::components::ButtonVariant::Secondary)
                .size(plainui::components::ButtonSize::Sm)
                .style_override(style_override)
                .style(
                    Style::new()
                        .min_w(CONTROL_RAIL_WIDTH)
                        .h(CONTROL_HEIGHT)
                        .px(11.0)
                        .py(0.0)
                        .rounded(CONTROL_RADIUS)
                        .border_width(1.0),
                )
                .focus_style(
                    Style::new()
                        .border_width(1.0)
                        .border_color(crate::plainui_theme::rgba_u32_to_hsla(focus_border).into()),
                )
                .content(trigger_content)
        },
    );

    let mut wrap = div().relative().flex_shrink_0().child(trigger);

    if open {
        // Virtualized filter + debounce: recompute on every query change, then
        // reuse the cached index list once the query settles. Only the visible
        // slice below is ever turned into GPUI elements.
        let now = Instant::now();
        let scroll_id = id.clone();
        let fingerprint = options_fingerprint(options);
        let (filtered, range, scroll_top) = SEARCH_LISTS.with(|lists| {
            let mut lists = lists.borrow_mut();
            let slot = lists.entry(scroll_id.clone()).or_default();
            let changed = slot.debounce.observe(&state.query, now);
            if changed {
                slot.scroll_top = 0;
                slot.user_scrolled = false;
            }
            let settled = !changed && slot.debounce.settled(now);
            if !settled
                || slot.cached_query != state.query
                || slot.cached_fingerprint != fingerprint
            {
                slot.cached = state.filtered_indices(options);
                slot.cached_query = state.query.clone();
                slot.cached_fingerprint = fingerprint;
            }
            // Only the keyboard handler drags the viewport to the active row.
            // A wheel-driven offset must survive the next repaint, otherwise the
            // scroll would snap straight back to row zero.
            if !slot.user_scrolled {
                slot.scroll_top =
                    scroll_top_for_active(state.active, slot.scroll_top, SEARCH_VIEWPORT_ROWS);
            }
            slot.scroll_top =
                clamp_scroll_top(slot.scroll_top, slot.cached.len(), SEARCH_VIEWPORT_ROWS);
            (
                slot.cached.clone(),
                visible_row_range(
                    slot.cached.len(),
                    slot.scroll_top,
                    SEARCH_VIEWPORT_ROWS,
                    SEARCH_OVERSCAN_ROWS,
                ),
                slot.scroll_top,
            )
        });
        let active_option_index = filtered.get(state.active).copied();
        let active_handler = active_option_index
            .and_then(|index| options.get(index))
            .map(|option| option.on_select.clone());

        let input_close = on_close.clone();
        let wheel_id = id.clone();
        let key_scroll_id = id.clone();
        let key_handler =
            move |event: &KeyDownEvent, window: &mut gpui::Window, cx: &mut gpui::App| {
                match event.keystroke.key.as_str() {
                    "escape" => {
                        input_close(window, cx);
                        cx.stop_propagation();
                    }
                    "enter" => {
                        if let Some(handler) = &active_handler {
                            handler(window, cx);
                        }
                        input_close(window, cx);
                        cx.stop_propagation();
                    }
                    "up" | "down" => {
                        // The owning entity moves `active`; here we only keep the
                        // virtual window paged so the new active row stays visible.
                        on_key_down(event, window, cx);
                        let len = SEARCH_LISTS.with(|lists| {
                            lists
                                .borrow()
                                .get(&key_scroll_id)
                                .map_or(0, |slot| slot.cached.len())
                        });
                        let next_active = read_active(cx).min(len.saturating_sub(1));
                        SEARCH_LISTS.with(|lists| {
                            if let Some(slot) = lists.borrow_mut().get_mut(&key_scroll_id) {
                                // Keyboard navigation resumes following the active
                                // row after a wheel-driven offset.
                                slot.user_scrolled = false;
                                slot.scroll_top = clamp_scroll_top(
                                    scroll_top_for_active(
                                        next_active,
                                        slot.scroll_top,
                                        SEARCH_VIEWPORT_ROWS,
                                    ),
                                    slot.cached.len(),
                                    SEARCH_VIEWPORT_ROWS,
                                );
                            }
                        });
                    }
                    _ => on_key_down(event, window, cx),
                }
            };

        let caret = FocusCaret {
            id: SharedString::from(format!("sdd-caret-{id}")),
            focus: focus.clone(),
            color: theme.text_primary,
        };
        let mut input_info = plainui::accessibility::AccessibilityInfo::for_role(
            plainui::accessibility::SemanticRole::TextInput,
        );
        input_info.name = Some(placeholder.clone());
        input_info.value_text = Some(state.query.clone().into());
        input_info.text_value = input_info.value_text.clone();
        let input_value = if state.query.is_empty() {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .overflow_hidden()
                .child(caret)
                .child(
                    Typography::new(placeholder)
                        .size(TextSize::Base)
                        .color(SemanticColor::MutedForeground),
                )
        } else {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .overflow_hidden()
                .child(
                    Typography::new(state.query.clone())
                        .size(TextSize::Base)
                        .color(SemanticColor::Foreground)
                        .style(Style::new().overflow(StyleOverflow::Hidden)),
                )
                .child(caret)
        };

        let menu_base = div()
            .relative()
            .w(px(super::dropdown::MENU_WIDTH))
            // Fixed viewport: only the virtualized slice exists in the tree.
            .h(px(SEARCH_MENU_H))
            .overflow_hidden()
            .p(px(4.0))
            .rounded(px(POPOVER_RADIUS))
            .bg(rgba(theme.popover_bg))
            .border_1()
            .border_color(rgba(theme.border))
            .flex()
            .flex_col()
            .gap(px(2.0));

        let mut menu_list = menu_base
            .id(SharedString::from(format!("sdd-menu-{id}")))
            // Wheel paging updates the virtual scroll offset instead of relying on
            // a native scroll container that would need every row to exist. The
            // listener lives on the same element as the stable `id()` so GPUI can
            // dispatch wheel events to the popover even though its body is drawn
            // deferred with a prepaint-only offset.
            .on_scroll(move |event, _window, cx| {
                let delta_px: f32 = event.delta.pixel_delta(px(SEARCH_ROW_H_PX)).y.into();
                if delta_px == 0.0 {
                    return;
                }
                SEARCH_LISTS.with(|lists| {
                    if let Some(slot) = lists.borrow_mut().get_mut(&wheel_id) {
                        slot.scroll_top = scroll_top_from_wheel(
                            slot.scroll_top,
                            delta_px,
                            slot.cached.len(),
                            SEARCH_VIEWPORT_ROWS,
                        );
                        // Keep the new offset across the repaint triggered below.
                        slot.user_scrolled = true;
                    }
                });
                // The wheel belongs to the dropdown, not to the enclosing
                // `settings-scroll`; stop the bubble before it scrolls the page.
                cx.stop_propagation();
                cx.refresh_windows();
            })
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(plainui::accessibility::wrap_accessible(
                apply_focus_ring(
                    div()
                        .id(SharedString::from(format!("sdd-input-{id}")))
                        .track_focus(focus)
                        .tab_index(0)
                        .h(px(28.0))
                        .mb(px(4.0))
                        .px(px(8.0))
                        .rounded(px(6.0))
                        .bg(rgba(theme.surface_muted))
                        .border_1()
                        .border_color(rgba(theme.border))
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .cursor_text(),
                    theme,
                    FocusPolicy::Always,
                )
                .on_key_down(key_handler)
                .child(icon_glyph("\u{E721}", 11.0, theme.text_secondary))
                .child(input_value)
                .into_any_element(),
                input_info,
                Some(focus.clone()),
            ));

        if filtered.is_empty() {
            menu_list = menu_list.child(
                Typography::new(no_results_message())
                    .size(TextSize::Sm)
                    .color(SemanticColor::MutedForeground)
                    .style(Style::new().w_percent(1.0).px(9.0).py(8.0)),
            );
        }

        // Recycle one row builder across the visible slice only. With thousands
        // of cities a keystroke now creates ~12 rows instead of thousands.
        for &opt_index in &filtered[range] {
            let Some(opt) = options.get(opt_index) else {
                continue;
            };
            let is_active = active_option_index == Some(opt_index);
            menu_list = menu_list.child(searchable_row(
                &id,
                theme,
                opt_index,
                opt,
                is_active,
                ring,
                on_close.clone(),
            ));
        }

        if filtered.len() > SEARCH_VIEWPORT_ROWS {
            let track = SEARCH_MENU_H - 46.0;
            let thumb = (track * SEARCH_VIEWPORT_ROWS as f32 / filtered.len() as f32).max(16.0);
            let fraction = scroll_top as f32 / (filtered.len() - SEARCH_VIEWPORT_ROWS) as f32;
            menu_list = menu_list.child(
                div()
                    .absolute()
                    .right(px(3.0))
                    .top(px(39.0 + fraction * (track - thumb)))
                    .w(px(3.0))
                    .h(px(thumb))
                    .rounded(px(2.0))
                    .bg(rgba(theme.scrollbar_thumb)),
            );
        }
        wrap = wrap.child(dropdown_popover(menu_list, CONTROL_HEIGHT));
    }

    wrap
}
