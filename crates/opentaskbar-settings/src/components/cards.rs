use crate::components::*;
use gpui::{Context, Render, Window};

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

/// iOS grouped inset section header + rounded container card with hairline dividers.
pub fn section_card(theme: &UiTheme, title: impl Into<SharedString>, rows: Vec<AnyElement>) -> Div {
    let mut card = div()
        .w_full()
        .flex()
        .flex_col()
        .rounded(px(PANEL_RADIUS))
        .bg(rgba(theme.surface))
        .border(px(theme.border_width))
        .border_color(rgba(theme.border));

    let count = rows.len();
    for (idx, row) in rows.into_iter().enumerate() {
        card = card.child(row);
        if idx + 1 < count {
            card = card.child(div().h(px(1.0)).mx(px(ROW_INSET)).bg(rgba(theme.separator)));
        }
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(spacing::LG))
        .child(
            div()
                .px(px(spacing::SM))
                .text_size(px(fonts::scaled_role_size(
                    opentaskbar_design::tokens::TypeRole::SectionHeader,
                )))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgba(theme.text_secondary))
                .child(title.into()),
        )
        .child(card)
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
fn setting_icon_slot(theme: &UiTheme, icon: Option<&'static str>, shrink: bool) -> Option<Div> {
    let glyph = icon?;
    let mut slot = div()
        .size(px(SETTING_ICON_SLOT))
        .rounded(px(CONTROL_RADIUS))
        .bg(rgba(theme.accent_soft));
    if shrink {
        slot = slot.flex_shrink_0();
    }
    Some(
        slot.flex()
            .items_center()
            .justify_center()
            .child(icon_glyph(glyph, SETTING_ICON_GLYPH, theme.accent)),
    )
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
    let row: Div = match layout {
        SettingRowLayout::Inline => {
            let mut left = div()
                .flex_1()
                .min_w(px(150.0))
                .flex()
                .items_center()
                .gap(px(10.0))
                .overflow_hidden();
            if let Some(slot) = setting_icon_slot(theme, icon, false) {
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
            if let Some(slot) = setting_icon_slot(theme, icon, true) {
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

/// Makes a disabled control inert: capture-phase handlers swallow mouse and
/// keyboard events before they reach the control, so dimming alone never
/// leaves dropdowns, inputs, toggles or sliders actionable.
fn inert(element: impl IntoElement) -> Div {
    div()
        .w_full()
        .capture_any_mouse_down(|_, _, cx| cx.stop_propagation())
        .capture_any_mouse_up(|_, _, cx| cx.stop_propagation())
        .capture_key_down(|_, _, cx| cx.stop_propagation())
        .capture_key_up(|_, _, cx| cx.stop_propagation())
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
/// Dynamic Island above to change this"), never from a guessed cause. The native
/// tooltip shows on hover; keyboard focus renders the reasons inline, and Escape
/// returns focus to the settings view.
pub fn disabled_hint(
    id: SharedString,
    theme: &UiTheme,
    disabled: bool,
    reasons: impl Into<DisabledReasons>,
    element: impl IntoElement,
    hint_state: crate::DisabledHintState<'_>,
    cx: &mut Context<crate::SettingsView>,
) -> Div {
    if !disabled {
        return div().w_full().child(element);
    }
    let reasons = reasons.into();
    let dimmed = div()
        .flex_1()
        .min_w_0()
        .opacity(DISABLED_OPACITY)
        .child(inert(element));
    if reasons.0.is_empty() {
        return div().w_full().min_w_0().child(dimmed);
    }
    let Some(focus) = hint_state.focus_handles.get(id.as_ref()) else {
        return div().w_full().min_w_0().child(dimmed);
    };
    let badge_id = id.clone();
    let tooltip_reasons = reasons.clone();
    let tooltip_theme = *theme;
    let toggle_id = id.clone();
    let badge_element = apply_focus_ring(
        div()
            .id(id.clone())
            .track_focus(focus)
            .tab_index(0)
            .size(px(18.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(9.0))
            .border_1()
            .border_color(rgba(theme.border))
            .bg(rgba(theme.surface_muted))
            .text_size(px(fonts::scaled_role_size(
                opentaskbar_design::tokens::TypeRole::Metadata,
            )))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(rgba(theme.text_secondary))
            .cursor_pointer()
            .hover(move |style| style.bg(rgba(theme.surface_hover)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    if this.active_disabled_hint.as_deref() == Some(toggle_id.as_ref()) {
                        this.active_disabled_hint = None;
                        this.focus.focus(window, cx);
                    } else {
                        this.active_disabled_hint = Some(toggle_id.to_string());
                    }
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .when(hint_state.active_hint != Some(id.as_ref()), |badge| {
                badge.tooltip(move |_, cx| {
                    cx.new(|_| DisabledHintTooltip {
                        reasons: tooltip_reasons.clone(),
                        theme: tooltip_theme,
                    })
                    .into()
                })
            })
            .on_key_down(
                cx.listener(move |this, event: &gpui::KeyDownEvent, window, cx| {
                    if event.keystroke.key.eq_ignore_ascii_case("escape") {
                        this.active_disabled_hint = None;
                        this.focus.focus(window, cx);
                        cx.notify();
                        cx.stop_propagation();
                    }
                }),
            )
            .child("?"),
        theme,
        FocusPolicy::Always,
    );
    let mut badge = div().relative().flex_shrink_0().child(badge_element);
    if hint_state.active_hint == Some(id.as_ref()) {
        badge = badge.child(dropdown_popover(
            div()
                .id(SharedString::from(format!("{badge_id}-tooltip")))
                .flex()
                .flex_col()
                .gap(px(4.0))
                .w(px(260.0))
                .max_w(px(280.0))
                .p(px(10.0))
                .rounded(px(8.0))
                .bg(rgba(theme.popover_bg))
                .border_1()
                .border_color(rgba(theme.border))
                .shadow_lg()
                .text_size(px(fonts::scaled_size(11.5)))
                .text_color(rgba(theme.text_primary))
                .children(reasons.0.into_iter().map(|reason| div().child(reason))),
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

struct DisabledHintTooltip {
    reasons: DisabledReasons,
    theme: UiTheme,
}

impl Render for DisabledHintTooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .max_w(px(280.0))
            .p(px(8.0))
            .rounded(px(6.0))
            .border_1()
            .border_color(rgba(self.theme.border))
            .bg(rgba(self.theme.popover_bg))
            .shadow_lg()
            .text_size(px(fonts::scaled_size(11.5)))
            .text_color(rgba(self.theme.text_primary))
            .children(
                self.reasons
                    .0
                    .iter()
                    .cloned()
                    .map(|reason| div().child(reason)),
            )
    }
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
    let mut banner = div()
        .w_full()
        .px(px(10.0))
        .py(px(6.0))
        .rounded(px(7.0))
        .bg(rgba(bg))
        .text_size(px(fonts::scaled_role_size(
            opentaskbar_design::tokens::TypeRole::StatusText,
        )))
        .text_color(rgba(fg))
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(spacing::LG))
        .child(message.into());
    if let Some(action) = action {
        banner = banner.child(action);
    }
    banner
}

/// The one colour-picker trigger across Settings rows: a swatch chip showing the
/// current colour (or the border colour when unset), its label, an optional
/// right-aligned value, and — for custom colours — the same `×` clear button
/// everywhere. `fill` stretches the trigger to its container (grid cells).
#[allow(clippy::too_many_arguments)]
pub fn color_field<F, G>(
    id: impl Into<SharedString>,
    theme: &UiTheme,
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
    let hover = theme.surface_hover;
    let mut trigger = div()
        .id(id.clone())
        .h(px(30.0))
        .px(px(9.0))
        .rounded(px(spacing::LG))
        .bg(rgba(theme.surface_muted))
        .border_1()
        .border_color(rgba(theme.border))
        .flex()
        .items_center()
        .gap(px(7.0))
        .cursor_pointer()
        .hover(move |s| s.bg(rgba(hover)))
        .active(|s| s.opacity(0.86))
        .on_click(on_open)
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
                .text_size(px(fonts::scaled_size(11.5)))
                .text_color(rgba(theme.text_primary))
                .child(label.into()),
        );
    if fill {
        trigger = trigger.w_full();
    }
    if let Some(value) = value {
        trigger = trigger.child(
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
    field = field.child(trigger);
    if let (Some(_), Some(on_clear)) = (current, on_clear) {
        field = field.child(compact_card_button(
            SharedString::from(format!("{id}-clear")),
            theme,
            "\u{00D7}",
            ButtonVariant::DangerSubtle,
            on_clear,
        ));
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
