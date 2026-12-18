use crate::components::*;
use gpui::{Context, Window};
use plainui::components::{Alert, AlertVariant, Button, IconButton, Tooltip};
use plainui::style::{Style, StyleColor};

// IconButton sets its width from the size token after applying styles.
pub(crate) fn square_icon_button(
    id: impl Into<gpui::ElementId>,
    icon: impl IntoElement,
    size: f32,
) -> IconButton {
    let mut theme = plainui::theme::global_theme().unwrap_or_default();
    theme.tokens.control_md = size;
    IconButton::new(id, icon)
        .theme(theme)
        .style(Style::new().h(size).p(0.0))
}

pub(crate) fn control_paint(color: u32) -> StyleColor {
    StyleColor::Custom(crate::plainui_theme::rgba_u32_to_hsla(color))
}

pub(crate) fn setting_section(title: impl Into<SharedString>, rows: Vec<AnyElement>) -> AnyElement {
    use plainui::components::{SectionCard, SettingGroup};
    SettingGroup::new()
        .title(title.into())
        .section(
            rows.into_iter()
                .fold(SectionCard::new().dividers(true), SectionCard::child),
        )
        .into_any_element()
}

/// Where a setting row's control sits: beside the title ([`Inline`]) or in its own
/// full-width sub-row below it ([`Stack`], for wide action bars).
///
/// [`Inline`]: SettingRowLayout::Inline
/// [`Stack`]: SettingRowLayout::Stack
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SettingRowLayout {
    #[default]
    Inline,
    Stack,
}

/// Accent icon well at the left of a setting row header (`None` renders no slot at all).
fn setting_icon_slot(
    theme: &UiTheme,
    icon: Option<AnyElement>,
    tooltip: Option<(SharedString, String)>,
    shrink: bool,
) -> Option<AnyElement> {
    let content = icon?;
    let mut slot = div()
        .size(px(SETTING_ICON_SLOT))
        .rounded(px(CONTROL_RADIUS))
        .bg(rgba(theme.accent_soft));
    if shrink {
        slot = slot.flex_shrink_0();
    }
    let slot = slot.flex().items_center().justify_center().child(content);
    Some(if let Some((tooltip_id, label)) = tooltip {
        Tooltip::new(tooltip_id, label)
            .hover_delay(Duration::from_millis(400))
            .child(slot)
            .into_any_element()
    } else {
        slot.into_any_element()
    })
}

/// Title + optional subtitle block shared by both row layouts. The description stays inside
/// the same card cell so section hairline dividers never split a control from its explanation.
fn setting_row_labels(
    theme: &UiTheme,
    title: impl Into<SharedString>,
    description: Option<SharedString>,
) -> Div {
    let mut labels = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(spacing::XS))
        .overflow_hidden()
        .child(
            div()
                .w_full()
                .min_w_0()
                .text_size(px(fonts::scaled_role_size(
                    opentaskbar_design::tokens::TypeRole::RowTitle,
                )))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgba(theme.text_primary))
                .overflow_hidden()
                .child(title.into()),
        );
    if let Some(desc) = description {
        labels = labels.child(
            div()
                .w_full()
                .min_w_0()
                .max_w(px(SETTING_DESCRIPTION_MAX_WIDTH))
                .text_size(px(fonts::scaled_role_size(
                    opentaskbar_design::tokens::TypeRole::Metadata,
                )))
                .text_color(rgba(theme.text_secondary))
                .child(desc),
        );
    }
    labels
}

/// Builds the one setting row used by every Settings page (see
/// `SettingsView::setting_row`, the page-facing entry point; this builder stays internal
/// to the components layer).
///
/// `id` is the stable id shared with the Settings search catalog: with `Some(id)` the row
/// carries the element id plus the scroll `anchor`, and when `highlighted` is true the
/// inline layout gets a tinted background plus a left accent bar. The stacked layout
/// historically has no highlight treatment and keeps its exact previous visuals.
#[allow(clippy::too_many_arguments)]
pub fn build_setting_row(
    theme: &UiTheme,
    id: Option<SharedString>,
    anchor: Option<ScrollAnchor>,
    highlighted: bool,
    icon: Option<&'static str>,
    title: impl Into<SharedString>,
    description: Option<SharedString>,
    control: impl IntoElement,
    layout: SettingRowLayout,
) -> AnyElement {
    let icon_el =
        icon.map(|glyph| icon_glyph(glyph, SETTING_ICON_GLYPH, theme.accent).into_any_element());
    build_setting_row_with_icon(
        theme,
        id,
        anchor,
        highlighted,
        icon_el,
        None,
        title,
        description,
        control,
        layout,
    )
}

/// Same as [`build_setting_row`], accepting a custom vector/element icon inside the
/// accent slot plus an optional hover tooltip `(element_id, label)` for that slot.
#[allow(clippy::too_many_arguments)]
pub fn build_setting_row_with_icon(
    theme: &UiTheme,
    id: Option<SharedString>,
    anchor: Option<ScrollAnchor>,
    highlighted: bool,
    icon: Option<AnyElement>,
    icon_tooltip: Option<(SharedString, String)>,
    title: impl Into<SharedString>,
    description: Option<SharedString>,
    control: impl IntoElement,
    layout: SettingRowLayout,
) -> AnyElement {
    let title: SharedString = title.into();
    let control = crate::a11y::name_scope(title.clone(), control);
    let row: Div = match layout {
        SettingRowLayout::Inline => {
            let mut left = div()
                .flex_1()
                .min_w(px(150.0))
                .flex()
                .items_center()
                .gap(px(10.0))
                .overflow_hidden();
            if let Some(slot) = setting_icon_slot(theme, icon, icon_tooltip, false) {
                left = left.child(slot);
            }
            left = left.child(setting_row_labels(theme, title, description));

            let mut row = div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(spacing::XL))
                .px(px(ROW_INSET))
                .py(px(13.0));

            if highlighted {
                row = row.bg(rgba(theme.accent_soft)).child(
                    div()
                        .w(px(3.0))
                        .h(px(18.0))
                        .rounded(px(2.0))
                        .bg(rgba(theme.accent))
                        .flex_shrink_0(),
                );
            }

            row.child(left).child(
                div()
                    .flex_shrink_0()
                    .min_w_0()
                    .max_w_full()
                    .flex()
                    .items_center()
                    .justify_end()
                    .child(control),
            )
        }
        SettingRowLayout::Stack => {
            // Wide action bars (two or more buttons, a masked secret field plus
            // Save/Clear) exceed the inline second column; stacking gives the control
            // the whole card width so wrapping breaks inside it instead of spilling
            // over the row title and onto the next row.
            let mut header = div().w_full().min_w_0().flex().items_center().gap(px(10.0));
            if let Some(slot) = setting_icon_slot(theme, icon, icon_tooltip, true) {
                header = header.child(slot);
            }
            header = header.child(setting_row_labels(theme, title, description));

            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(spacing::LG))
                .px(px(ROW_INSET))
                .py(px(13.0))
                .child(header)
                .child(div().w_full().min_w_0().child(control))
        }
    };

    match id {
        // `anchor_scroll` lives on `StatefulInteractiveElement`, so the element id comes first.
        Some(id) => row.id(id).anchor_scroll(anchor).into_any_element(),
        None => row.into_any_element(),
    }
}

/// Pointer/activation containment for a control that was already built before
/// its row's disabled state was known (legacy callers that cannot rebuild the
/// control in a disabled state).
///
/// Tab, Shift-Tab and Escape always pass through: a disabled row must never trap
/// keyboard focus or block dismissing the enclosing overlay. New call sites use
/// [`disabled_hint_with_state`] instead, which rebuilds the control as a real
/// disabled control and needs no shield at all.
fn contained(element: impl IntoElement) -> Div {
    let navigation_key = |key: &str| matches!(key, "tab" | "escape");
    div()
        .w_full()
        .capture_any_mouse_down(|_, _, cx| cx.stop_propagation())
        .capture_any_mouse_up(|_, _, cx| cx.stop_propagation())
        .capture_key_down(move |event, _, cx| {
            if !navigation_key(event.keystroke.key.as_str()) {
                cx.stop_propagation();
            }
        })
        .capture_key_up(move |event, _, cx| {
            if !navigation_key(event.keystroke.key.as_str()) {
                cx.stop_propagation();
            }
        })
        .child(element)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DisabledReasons(Vec<SharedString>);

impl DisabledReasons {
    pub fn from_reasons<R>(reasons: impl IntoIterator<Item = R>) -> Self
    where
        R: Into<SharedString>,
    {
        let mut unique = Vec::new();
        for reason in reasons.into_iter().map(Into::into) {
            if !reason.is_empty() && !unique.contains(&reason) {
                unique.push(reason);
            }
        }
        Self(unique)
    }
}

impl From<SharedString> for DisabledReasons {
    fn from(reason: SharedString) -> Self {
        Self::from_reasons([reason])
    }
}

impl From<String> for DisabledReasons {
    fn from(reason: String) -> Self {
        Self::from(SharedString::from(reason))
    }
}

/// Dimmed dependent setting with a focusable `?` affordance to its right.
///
/// `reason` must come from the actual controlling state (for example "Turn on
/// Dynamic Island above to change this"), never from a guessed cause. The tooltip
/// shows on hover; keyboard focus renders the reasons inline, and Escape
/// returns focus to the settings view.
///
/// This legacy entry point receives an already-built control, so it cannot
/// rebuild it as a real disabled control: while the row is disabled it keeps
/// pointer/activation containment. Prefer [`disabled_hint_with_state`], which
/// builds the control with the row's enabled flag.
pub fn disabled_hint(
    id: SharedString,
    theme: &UiTheme,
    disabled: bool,
    reasons: impl Into<DisabledReasons>,
    element: impl IntoElement,
    hint_state: crate::DisabledHintState<'_>,
    cx: &mut Context<crate::SettingsView>,
) -> Div {
    let element = element.into_any_element();
    let control = if disabled {
        contained(element).into_any_element()
    } else {
        element
    };
    disabled_hint_shell(
        id,
        theme,
        disabled,
        reasons.into(),
        control,
        true,
        hint_state,
        cx,
    )
}

/// [`disabled_hint`] whose control is rebuilt from the row's enabled flag.
///
/// `build` runs once, with `enabled == !disabled`, and must construct every
/// interactive child in the matching state (PlainUI `.disabled(!enabled)` and no
/// focus handle/tab stop while disabled). Real disabled controls already carry
/// their own pointer, keyboard and UI Automation gating, so no event shield is
/// placed around the row and Tab, Shift-Tab and Escape stay with the window.
/// The control's disabled palette is the only dim layer: the row adds no
/// second opacity on top of it.
pub fn disabled_hint_with_state(
    id: SharedString,
    theme: &UiTheme,
    disabled: bool,
    reasons: impl Into<DisabledReasons>,
    build: impl FnOnce(bool, &mut Context<crate::SettingsView>) -> AnyElement,
    hint_state: crate::DisabledHintState<'_>,
    cx: &mut Context<crate::SettingsView>,
) -> Div {
    let control = build(!disabled, cx);
    disabled_hint_shell(
        id,
        theme,
        disabled,
        reasons.into(),
        control,
        false,
        hint_state,
        cx,
    )
}

#[allow(clippy::too_many_arguments)]
fn disabled_hint_shell(
    id: SharedString,
    theme: &UiTheme,
    disabled: bool,
    reasons: DisabledReasons,
    element: AnyElement,
    dim_control: bool,
    hint_state: crate::DisabledHintState<'_>,
    cx: &mut Context<crate::SettingsView>,
) -> Div {
    if !disabled {
        return div().w_full().child(element);
    }
    let mut dimmed = div().flex_1().min_w_0();
    if dim_control {
        dimmed = dimmed.opacity(DISABLED_OPACITY);
    }
    let dimmed = dimmed.child(element);
    if reasons.0.is_empty() {
        return div().w_full().min_w_0().child(dimmed);
    }
    let Some(focus) = hint_state.focus_handles.get(id.as_ref()) else {
        return div().w_full().min_w_0().child(dimmed);
    };
    let badge_id = id.clone();
    let description = reasons
        .0
        .iter()
        .map(SharedString::as_ref)
        .collect::<Vec<&str>>()
        .join("\n");
    let toggle_id = id.clone();
    let mut badge_element = square_icon_button(
        id.clone(),
        div()
            .text_size(px(fonts::scaled_role_size(
                opentaskbar_design::tokens::TypeRole::Metadata,
            )))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(rgba(theme.text_secondary))
            .child("?"),
        18.0,
    )
    .label(description.clone())
    .focus_handle(focus.clone())
    .style(
        Style::new()
            .rounded(9.0)
            .border_width(1.0)
            .border_color(control_paint(theme.border))
            .bg(control_paint(theme.surface_muted)),
    )
    .hover_style(Style::new().bg(control_paint(theme.surface_hover)))
    .active_style(Style::new().bg(control_paint(theme.surface_hover)))
    .focus_style(
        Style::new()
            .border_width(1.0)
            .border_color(control_paint(theme.focus_indicator)),
    )
    .on_mouse_down(cx.listener(move |this, _, window, cx| {
        if this.active_disabled_hint.as_deref() == Some(toggle_id.as_ref()) {
            this.active_disabled_hint = None;
            this.focus.focus(window, cx);
        } else {
            this.active_disabled_hint = Some(toggle_id.to_string());
        }
        cx.stop_propagation();
        cx.notify();
    }))
    .on_key_down(
        cx.listener(move |this, event: &gpui::KeyDownEvent, window, cx| {
            if event.keystroke.key.eq_ignore_ascii_case("escape") {
                this.active_disabled_hint = None;
                this.focus.focus(window, cx);
                cx.notify();
                cx.stop_propagation();
            }
        }),
    );
    let reason_list = div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .max_w(px(280.0))
        .text_size(px(fonts::scaled_size(11.5)))
        .text_color(rgba(theme.text_primary))
        .children(reasons.0.into_iter().map(|reason| div().child(reason)));
    let mut badge = div().relative().flex_shrink_0();
    if hint_state.active_hint != Some(id.as_ref()) {
        // PlainUI uses the foreground token for the tooltip background.
        let mut bubble = plainui::theme::global_theme().unwrap_or_default();
        bubble.colors.foreground = crate::plainui_theme::rgba_u32_to_hsla(theme.popover_bg);
        badge_element = badge_element.tooltip(
            Tooltip::text(description)
                .theme(bubble)
                .hover_delay(Duration::from_millis(500))
                .content(reason_list),
        );
        badge = badge.child(badge_element);
    } else {
        badge = badge.child(badge_element).child(dropdown_popover(
            reason_list
                .id(SharedString::from(format!("{badge_id}-tooltip")))
                .w(px(260.0))
                .p(px(10.0))
                .rounded(px(8.0))
                .bg(rgba(theme.popover_bg))
                .border_1()
                .border_color(rgba(theme.border))
                .shadow_lg(),
            18.0,
        ));
    }
    div()
        .w_full()
        .min_w_0()
        .flex()
        .items_center()
        .child(dimmed)
        .child(div().flex_shrink_0().pr(px(ROW_INSET)).child(badge))
}

/// Compact badge pill. Accent badges keep the theme's `accent_soft` fill (not the
/// component's fixed soft alpha); neutral badges keep `surface_muted` /
/// `text_secondary`.
pub fn badge(theme: &UiTheme, text: impl Into<SharedString>, accent: bool) -> AnyElement {
    let (variant, bg, fg) = if accent {
        (
            plainui::components::BadgeVariant::Soft,
            theme.accent_soft,
            theme.accent,
        )
    } else {
        (
            plainui::components::BadgeVariant::Secondary,
            theme.surface_muted,
            theme.text_secondary,
        )
    };
    plain_badge(
        text,
        variant,
        bg,
        plainui::style::StyleColor::Custom(crate::plainui_theme::rgba_u32_to_hsla(fg)),
    )
}

/// Accent-tinted badge whose text uses the primary foreground instead of the
/// accent colour itself. For text that must stay readable in every theme:
/// the accent can be a pale/grey Windows accent, which made the About
/// version badge render grey-on-grey (issue #416).
pub fn badge_primary(theme: &UiTheme, text: impl Into<SharedString>) -> AnyElement {
    plain_badge(
        text,
        plainui::components::BadgeVariant::Soft,
        theme.accent_soft,
        plainui::style::StyleColor::Semantic(plainui::semantic::SemanticColor::Foreground),
    )
}

fn plain_badge(
    text: impl Into<SharedString>,
    variant: plainui::components::BadgeVariant,
    bg: u32,
    fg: plainui::style::StyleColor,
) -> AnyElement {
    plainui::components::Badge::new(text)
        .variant(variant)
        .size(plainui::components::BadgeSize::Sm)
        .style(
            plainui::style::Style::new()
                .bg(plainui::style::StyleColor::Custom(
                    crate::plainui_theme::rgba_u32_to_hsla(bg),
                ))
                .text_color(fg),
        )
        .into_any_element()
}

/// Semantic kind of a [`status_banner`]; the colours come from the theme tokens,
/// never from the caller, so every status surface reads the same way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusBannerKind {
    Error,
    Warn,
    Info,
    Success,
}

impl StatusBannerKind {
    fn colors(self, theme: &UiTheme) -> (u32, u32) {
        match self {
            Self::Error => (theme.destructive_soft, theme.destructive),
            Self::Warn => (theme.warning_soft, theme.warning_fg),
            Self::Info => (theme.surface_muted, theme.text_secondary),
            Self::Success => (theme.accent_soft, theme.accent),
        }
    }
}

/// The one status surface for Settings: save errors, unreadable-file notices,
/// card-local test results and plain status lines all render through here.
/// `action` is an optional trailing control (for example "Start clean").
pub fn status_banner(
    theme: &UiTheme,
    kind: StatusBannerKind,
    message: impl Into<SharedString>,
    action: Option<AnyElement>,
) -> Div {
    let (bg, fg) = kind.colors(theme);
    let variant = match kind {
        StatusBannerKind::Error => AlertVariant::Destructive,
        StatusBannerKind::Warn => AlertVariant::Warning,
        StatusBannerKind::Info => AlertVariant::Info,
        StatusBannerKind::Success => AlertVariant::Success,
    };
    let message = message.into();
    // Alert's built-in action row always stacks below the title. Keep both
    // in its content slot so the action wraps only when space runs out.
    let row = div()
        .w_full()
        .text_size(px(fonts::scaled_role_size(
            opentaskbar_design::tokens::TypeRole::StatusText,
        )))
        .text_color(rgba(fg))
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(spacing::LG))
        .child(message.clone())
        .children(action);
    div().w_full().child(
        Alert::new(variant)
            .hide_icon(true)
            .accessible_label(message)
            .style(
                Style::new()
                    .px(10.0)
                    .py(6.0)
                    .rounded(7.0)
                    .border_width(0.0)
                    .bg(control_paint(bg)),
            )
            .child(row),
    )
}

/// The one colour-picker trigger across Settings rows: a swatch chip showing the
/// current colour (or the border colour when unset), its label, an optional
/// right-aligned value, and — for custom colours — the same `×` clear button
/// everywhere. `fill` stretches the trigger to its container (grid cells).
#[allow(clippy::too_many_arguments)]
pub fn color_field<F, G>(
    id: impl Into<SharedString>,
    theme: &UiTheme,
    enabled: bool,
    current: Option<u32>,
    label: impl Into<SharedString>,
    value: Option<SharedString>,
    fill: bool,
    on_open: F,
    on_clear: Option<G>,
) -> Div
where
    F: Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    G: Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
{
    let id: SharedString = id.into();
    let swatch_rgba = current.unwrap_or(theme.border);
    let label = label.into();
    let mut content = div()
        .flex()
        .items_center()
        .gap(px(7.0))
        .child(
            div()
                .w(px(16.0))
                .h(px(16.0))
                .rounded(px(spacing::SM))
                .border_1()
                .border_color(rgba(theme.border))
                .bg(rgba(swatch_rgba)),
        )
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .text_size(px(fonts::scaled_size(11.5)))
                .text_color(rgba(theme.text_primary))
                .child(label.clone()),
        );
    if fill {
        content = content.w_full();
    }
    if let Some(value) = value {
        content = content.child(
            div()
                .flex_1()
                .flex()
                .justify_end()
                .text_size(px(fonts::scaled_role_size(
                    opentaskbar_design::tokens::TypeRole::Caption,
                )))
                .text_color(rgba(theme.text_secondary))
                .child(value),
        );
    }
    let mut field = div().flex().items_center().gap(px(6.0));
    if fill {
        field = field.w_full();
    }
    let trigger = Button::with_id(id.clone(), label.clone())
        .variant(plainui::components::ButtonVariant::Secondary)
        .full_width(fill)
        .disabled(!enabled)
        .customize(|el| el.flex_col().items_stretch().min_w_0())
        .style(
            Style::new()
                .h(30.0)
                .px(9.0)
                .py(0.0)
                .rounded(spacing::LG)
                .bg(control_paint(theme.surface_muted))
                .border_width(1.0)
                .border_color(control_paint(theme.border)),
        )
        .hover_style(Style::new().bg(control_paint(theme.surface_hover)))
        .active_style(
            Style::new()
                .bg(control_paint(theme.surface_muted))
                .opacity(0.86),
        )
        .focus_style(Style::new().border_width(1.0).border_color(control_paint(
            if theme.focus_visible {
                theme.focus_indicator
            } else {
                theme.border
            },
        )))
        .content(content)
        .on_click(on_open);
    field = field.child(trigger);
    if let (Some(_), Some(on_clear)) = (current, on_clear) {
        let metrics = ButtonSize::Compact.metrics();
        let size = metrics.min_height().unwrap_or(24.0);
        field = field.child(
            square_icon_button(
                SharedString::from(format!("{id}-clear")),
                div()
                    .text_size(px(fonts::scaled_size(metrics.font_size)))
                    .text_color(rgba(theme.destructive))
                    .child("\u{00D7}"),
                size,
            )
            .label(format!("{}: {label}", loc::t("ColorRemove")))
            .disabled(!enabled)
            .style(
                Style::new()
                    .rounded(metrics.radius)
                    .bg(control_paint(theme.destructive_soft))
                    .border_width(1.0)
                    .border_color(control_paint(theme.destructive)),
            )
            .hover_style(Style::new().bg(control_paint(theme.destructive_hover)))
            .active_style(
                Style::new()
                    .bg(control_paint(theme.destructive_soft))
                    .opacity(BUTTON_ACTIVE_OPACITY),
            )
            .focus_style(Style::new().border_width(1.0).border_color(control_paint(
                if theme.focus_visible {
                    theme.focus_indicator
                } else {
                    theme.destructive
                },
            )))
            .on_click(on_clear),
        );
    }
    field
}

#[cfg(test)]
mod disabled_hint_tests {
    use super::*;

    #[test]
    fn disabled_reasons_drop_empty_and_duplicate_entries() {
        let reasons = DisabledReasons::from_reasons([
            SharedString::from("first"),
            SharedString::from(""),
            SharedString::from("first"),
            SharedString::from("second"),
        ]);

        assert_eq!(reasons.0, ["first", "second"]);
    }
}
