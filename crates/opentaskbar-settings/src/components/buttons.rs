#![allow(clippy::unreadable_literal)]
use gpui::CursorStyle;
use opentaskbar_design::tokens::TypeRole;
use plainui::components::{
    Button, ButtonStyleOverride, ButtonVariant as PlainButtonVariant, SegmentedControl, Tooltip,
};
use plainui::style::{Style, StyleColor};

use crate::components::*;

struct ButtonConfig {
    variant: ButtonVariant,
    enabled: bool,
    size: ButtonSize,
    focus_handle: Option<gpui::FocusHandle>,
    focused: bool,
}

#[derive(Clone, Debug)]
pub struct SidebarNavState {
    pub count_badge: Option<String>,
    pub active: bool,
    pub icon_only: bool,
}

/// ON switches keep a crisp opaque thumb; OFF switches mute it (78% alpha) so the
/// unchecked state reads as resting instead of competing with checked toggles.
pub fn switch_thumb_color(theme: &UiTheme, checked: bool) -> u32 {
    if checked {
        theme.switch_thumb
    } else {
        (theme.switch_thumb & 0xffff_ff00) | 0xc8
    }
}

pub fn button(
    id: impl Into<gpui::ElementId>,
    theme: &UiTheme,
    label: impl Into<SharedString>,
    variant: ButtonVariant,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    button_with_state(id, theme, label, variant, true, on_click)
}

/// Same as [`button`], but `enabled == false` renders a dimmed, non-interactive button
/// (no pointer cursor, hover, keyboard focus or click handler).
pub fn button_with_state(
    id: impl Into<gpui::ElementId>,
    theme: &UiTheme,
    label: impl Into<SharedString>,
    variant: ButtonVariant,
    enabled: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    button_with_metrics(
        id,
        theme,
        label,
        ButtonConfig {
            variant,
            enabled,
            size: ButtonSize::Default,
            focus_handle: None,
            focused: false,
        },
        on_click,
    )
}

/// Standard-size button that tracks an external focus handle for dialogs.
pub fn button_with_focus(
    id: impl Into<gpui::ElementId>,
    theme: &UiTheme,
    label: impl Into<SharedString>,
    variant: ButtonVariant,
    enabled: bool,
    focus_handle: gpui::FocusHandle,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    button_with_metrics(
        id,
        theme,
        label,
        ButtonConfig {
            variant,
            enabled,
            size: ButtonSize::Default,
            focus_handle: Some(focus_handle),
            focused: false,
        },
        on_click,
    )
}

/// Full-width dialog button whose focus ring follows the owning dialog's keyboard focus.
pub fn dialog_button(
    id: impl Into<gpui::ElementId>,
    theme: &UiTheme,
    label: impl Into<SharedString>,
    variant: ButtonVariant,
    focus_handle: gpui::FocusHandle,
    focused: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    button_with_metrics(
        id,
        theme,
        label,
        ButtonConfig {
            variant,
            enabled: true,
            size: ButtonSize::Dialog,
            focus_handle: Some(focus_handle),
            focused,
        },
        on_click,
    )
}

fn button_paint(hex: u32) -> StyleColor {
    crate::plainui_theme::rgba_u32_to_hsla(hex).into()
}

fn plain_button_variant(variant: ButtonVariant) -> PlainButtonVariant {
    match variant {
        ButtonVariant::Primary => PlainButtonVariant::Solid,
        ButtonVariant::Danger => PlainButtonVariant::Destructive,
        ButtonVariant::Secondary | ButtonVariant::DangerSubtle | ButtonVariant::Warning => {
            PlainButtonVariant::Secondary
        }
    }
}

fn button_with_metrics(
    id: impl Into<gpui::ElementId>,
    theme: &UiTheme,
    label: impl Into<SharedString>,
    config: ButtonConfig,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let ButtonConfig {
        variant,
        enabled,
        size,
        focus_handle,
        focused,
    } = config;
    let metrics = size.metrics();
    let colors = button_colors(theme, variant);
    let label = label.into();
    let dialog = size == ButtonSize::Dialog;
    let dialog_ring = dialog && focused;
    let border = if dialog_ring {
        theme.focus_indicator
    } else {
        colors.border
    };
    let border_width = if dialog_ring { 2.0 } else { 1.0 };
    // PlainUI always paints a 2px focus border. Restore the existing ring:
    // dialogs follow the caller's focus flag; other buttons recolor one pixel
    // only while keyboard focus is visible.
    let focus_border = if dialog {
        if focused {
            theme.focus_indicator
        } else {
            colors.border
        }
    } else if enabled && theme.focus_visible {
        theme.focus_indicator
    } else {
        colors.border
    };
    let focus_width = if dialog && focused { 2.0 } else { 1.0 };
    let min_h = metrics.min_height().unwrap_or(CONTROL_HEIGHT);
    let suppress_tab = !enabled && focus_handle.is_some();
    let id: gpui::ElementId = id.into();
    // Enabled buttons without a caller handle get one kept by a lazy wrapper,
    // identical to the internal tab stop, so their node reports keyboard focus.
    let track_focus = enabled && focus_handle.is_none();
    let wrapper_id = id.clone();
    let mut button = Button::with_id(id, label.clone())
        .variant(plain_button_variant(variant))
        .disabled(!enabled)
        .full_width(dialog)
        .style_override(ButtonStyleOverride {
            background: Some(crate::plainui_theme::rgba_u32_to_hsla(colors.bg)),
            foreground: Some(crate::plainui_theme::rgba_u32_to_hsla(colors.fg)),
            border_color: Some(crate::plainui_theme::rgba_u32_to_hsla(border)),
            hover_background: None,
            active_background: None,
        })
        .style(
            Style::new()
                .h_auto()
                .min_h(min_h)
                .px(metrics.px)
                .py(metrics.py)
                .rounded(metrics.radius)
                .border_width(border_width),
        )
        .content(
            div()
                .text_size(px(fonts::scaled_size(metrics.font_size)))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(rgba(colors.fg))
                .child(label),
        )
        .hover_style(Style::new().bg(button_paint(colors.hover_bg)))
        .focus_style(
            Style::new()
                .border_width(focus_width)
                .border_color(button_paint(focus_border)),
        )
        .active_style(if variant == ButtonVariant::Primary {
            Style::new().bg(button_paint(colors.pressed_bg))
        } else {
            Style::new()
                .bg(button_paint(colors.bg))
                .opacity(BUTTON_ACTIVE_OPACITY)
        })
        .on_click(on_click);
    if let Some(handle) = focus_handle {
        button = button.focus_handle(handle);
    }
    if !enabled {
        button = button
            .disabled_style(|style| style.opacity(DISABLED_OPACITY).cursor(CursorStyle::Arrow));
    }
    let button = button.customize(move |element| {
        let element = element.flex_shrink_0();
        if suppress_tab {
            element.tab_stop(false)
        } else {
            element
        }
    });
    if !track_focus {
        return button.into_any_element();
    }
    crate::a11y::focus_tracked(wrapper_id, move |_, focus, _, _| {
        button.focus_handle(focus).into_any_element()
    })
    .into_any_element()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ButtonColors {
    pub bg: u32,
    pub hover_bg: u32,
    pub pressed_bg: u32,
    pub fg: u32,
    pub border: u32,
}

/// One colour contract for every standard button variant. Kept pure so contrast and
/// variant distinctness can be asserted without rendering a GPUI element.
pub(crate) fn button_colors(theme: &UiTheme, variant: ButtonVariant) -> ButtonColors {
    match variant {
        ButtonVariant::Primary => ButtonColors {
            bg: theme.accent,
            hover_bg: theme.accent_hover,
            pressed_bg: theme.accent_pressed,
            fg: theme.accent_fg,
            border: theme.accent,
        },
        ButtonVariant::Secondary => ButtonColors {
            bg: theme.surface_muted,
            hover_bg: theme.surface_hover,
            pressed_bg: theme.surface_hover,
            fg: theme.text_primary,
            border: theme.border,
        },
        ButtonVariant::Danger => ButtonColors {
            bg: theme.destructive,
            hover_bg: theme.destructive_hover_solid,
            pressed_bg: theme.destructive_hover_solid,
            fg: theme.destructive_fg,
            border: theme.destructive,
        },
        ButtonVariant::DangerSubtle => ButtonColors {
            bg: theme.destructive_soft,
            hover_bg: theme.destructive_hover,
            pressed_bg: theme.destructive_hover,
            fg: theme.destructive,
            border: theme.destructive,
        },
        ButtonVariant::Warning => ButtonColors {
            bg: theme.warning_soft,
            hover_bg: theme.warning_hover,
            pressed_bg: theme.warning_hover,
            fg: theme.warning_fg,
            border: theme.warning,
        },
    }
}

pub(crate) fn action_button(
    id: impl Into<gpui::ElementId>,
    label: SharedString,
    theme: &UiTheme,
    bg: u32,
    hover: u32,
    fg: u32,
    border: u32,
) -> Button {
    let ring = if theme.focus_visible {
        theme.focus_indicator
    } else {
        border
    };
    Button::with_id(id, label)
        .variant(PlainButtonVariant::Secondary)
        .style_override(ButtonStyleOverride {
            background: Some(crate::plainui_theme::rgba_u32_to_hsla(bg)),
            foreground: Some(crate::plainui_theme::rgba_u32_to_hsla(fg)),
            border_color: Some(crate::plainui_theme::rgba_u32_to_hsla(border)),
            hover_background: None,
            active_background: None,
        })
        .hover_style(Style::new().bg(button_paint(hover)))
        .active_style(
            Style::new()
                .bg(button_paint(hover))
                .opacity(BUTTON_ACTIVE_OPACITY),
        )
        .focus_style(
            Style::new()
                .border_width(1.0)
                .border_color(button_paint(ring)),
        )
}

fn card_action(
    id: SharedString,
    theme: &UiTheme,
    label: SharedString,
    glyph: Option<&'static str>,
    size: ButtonSize,
    variant: ButtonVariant,
) -> Button {
    let metrics = size.metrics();
    let mut colors = button_colors(theme, variant);
    match variant {
        ButtonVariant::Primary => {
            colors.bg = theme.accent_soft;
            colors.hover_bg = theme.accent_soft;
            colors.fg = theme.accent;
            if size == ButtonSize::Card {
                colors.border = theme.line_strong;
            }
        }
        ButtonVariant::Secondary => colors.fg = theme.text_secondary,
        _ => {}
    }
    let content = div()
        .flex()
        .items_center()
        .gap(px(5.0))
        .when_some(glyph, |row, g| {
            row.child(icon_glyph(g, metrics.font_size, colors.fg))
        })
        .child(
            div()
                .when(size == ButtonSize::Card, |text| {
                    text.whitespace_nowrap()
                        .font_weight(gpui::FontWeight::MEDIUM)
                })
                .text_size(px(fonts::scaled_size(metrics.font_size)))
                .text_color(rgba(colors.fg))
                .child(label.clone()),
        );
    action_button(
        id,
        label,
        theme,
        colors.bg,
        colors.hover_bg,
        colors.fg,
        colors.border,
    )
    .variant(plain_button_variant(variant))
    .style(
        Style::new()
            .h_auto()
            .min_h(metrics.min_height().unwrap_or_default().max(26.0))
            .px(metrics.px)
            .py(metrics.py)
            .rounded(metrics.radius)
            .border_width(1.0),
    )
    .content(content)
}

/// Settings widget-card pill: glyph + label with the card click suppressed.
pub fn card_button(
    id: impl Into<SharedString>,
    theme: &UiTheme,
    glyph: Option<&'static str>,
    label: impl Into<SharedString>,
    selected: bool,
    on_press: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> Button {
    let variant = if selected {
        ButtonVariant::Primary
    } else {
        ButtonVariant::Secondary
    };
    card_action(
        id.into(),
        theme,
        label.into(),
        glyph,
        ButtonSize::Card,
        variant,
    )
    .on_click(on_press)
}

/// Text-only compact card action (Approve / Folder / Edit / Remove / Clear).
///
/// Uses the same semantic variants as [`button`] but a smaller tier, so destructive
/// card actions can no longer be confused with neutral ones.
pub fn compact_card_button(
    id: impl Into<SharedString>,
    theme: &UiTheme,
    label: impl Into<SharedString>,
    variant: ButtonVariant,
    on_press: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> Button {
    card_action(
        id.into(),
        theme,
        label.into(),
        None,
        ButtonSize::Compact,
        variant,
    )
    .on_click(on_press)
}

/// Icon segments need custom children, which SegmentedControl does not accept.
pub fn segmented_track(theme: &UiTheme, items: Vec<AnyElement>) -> Div {
    let mut track = div()
        .flex()
        .items_center()
        .gap(px(2.0))
        .p(px(2.5))
        .rounded(px(CONTROL_RADIUS))
        .bg(rgba(theme.surface_muted))
        .border_1()
        .border_color(rgba(theme.border))
        .flex_shrink_0();
    for item in items {
        track = track.child(item);
    }
    track
}

/// Text choices share one tab stop and a controlled selection.
pub fn segmented_item(
    theme: &UiTheme,
    is_dark: bool,
    label: impl Into<SharedString>,
    focus: gpui::FocusHandle,
    selected: usize,
    options: impl IntoIterator<Item = (impl Into<gpui::ElementId>, impl Into<SharedString>)>,
    on_change: impl Fn(usize, &mut gpui::Window, &mut gpui::App) + 'static,
) -> SegmentedControl {
    let mut palette = crate::plainui_theme::from_ui_theme(theme, is_dark);
    palette.tokens.spacing_unit = 3.0;
    palette.tokens.radius_sm = CONTROL_INNER_RADIUS;
    let ring = if theme.focus_visible {
        theme.focus_indicator
    } else {
        theme.border
    };
    options
        .into_iter()
        .fold(SegmentedControl::new(selected), |control, (id, text)| {
            control.option(id, text)
        })
        .theme(palette)
        .typeahead(false)
        .accessible_label(label)
        .focus_handle(focus)
        .style(Style::new().border_color(button_paint(theme.border)))
        .focus_style(
            Style::new()
                .border_width(1.0)
                .border_color(button_paint(ring)),
        )
        .on_change(on_change)
}

pub type StepHandler = dyn Fn(&StepKind, &mut gpui::Window, &mut gpui::App);
pub type StepReleaseHandler = dyn Fn(&mut gpui::Window, &mut gpui::App);

/// Step size requested by the keyboard modifiers held when a stepper button is pressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepKind {
    /// Shift asks for a finer adjustment (`base / 10`, at least 1).
    Fine,
    /// No modifier.
    Normal,
    /// Ctrl asks for a coarser adjustment (`base * 10`).
    Coarse,
}

impl StepKind {
    #[must_use]
    pub fn from_modifiers(shift: bool, control: bool) -> Self {
        if control {
            Self::Coarse
        } else if shift {
            Self::Fine
        } else {
            Self::Normal
        }
    }
}

/// Maps the stepper's base increment through the current Shift/Ctrl modifier state.
#[must_use]
pub fn step_amount(base: i32, kind: StepKind) -> i32 {
    let base = base.max(1);
    match kind {
        StepKind::Fine => (base / 10).max(1),
        StepKind::Normal => base,
        StepKind::Coarse => base.saturating_mul(10),
    }
}

/// Delay before the first repeat, then the interval for successive repeats.
/// The interval shortens steeply so a long hold accelerates without busy-looping.
#[must_use]
pub fn repeat_delay(tick: usize) -> std::time::Duration {
    const INITIAL_MS: u64 = 350;
    const INTERVALS: [u64; 5] = [110, 75, 50, 35, 25];
    if tick == 0 {
        std::time::Duration::from_millis(INITIAL_MS)
    } else {
        std::time::Duration::from_millis(INTERVALS[(tick - 1).min(INTERVALS.len() - 1)])
    }
}

fn stepper_shell_content(
    theme: &UiTheme,
    value: impl IntoElement,
    minus: impl IntoElement,
    plus: impl IntoElement,
) -> Div {
    div()
        .min_w(px(CONTROL_RAIL_WIDTH))
        .h(px(CONTROL_HEIGHT))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(4.0))
        .p(px(2.0))
        .rounded(px(CONTROL_RADIUS))
        .bg(rgba(theme.surface_muted))
        .border_1()
        .border_color(rgba(theme.border))
        .flex_shrink_0()
        .child(minus)
        .child(
            div()
                .flex_1()
                .min_w(px(STEPPER_READOUT_MIN_W))
                .flex()
                .items_center()
                .justify_center()
                .whitespace_nowrap()
                .text_size(px(fonts::scaled_role_size(TypeRole::ControlNumeric)))
                .font_weight(fonts::gpui_role_weight(TypeRole::ControlNumeric))
                .font_features(fonts::gpui_role_features(TypeRole::ControlNumeric))
                .text_color(rgba(theme.text_primary))
                .child(value),
        )
        .child(plus)
}

/// Stepper whose +/- buttons apply one step on press and then repeat with acceleration
/// while the mouse button stays down. Shift/Ctrl select the fine/coarse increment and
/// `on_release` is called on mouse up, mouse out and window focus loss so the owner can
/// stop its repeat task and persist one debounced save.
///
/// With `enabled == false` both buttons render in the real disabled state: no focus
/// handle or tab stop, no pointer/key handlers and a disabled UI Automation node.
#[allow(clippy::too_many_arguments)]
pub fn hold_stepper(
    id_minus: impl Into<gpui::ElementId>,
    id_plus: impl Into<gpui::ElementId>,
    theme: &UiTheme,
    enabled: bool,
    value_text: impl IntoElement,
    on_minus: impl Fn(&StepKind, &mut gpui::Window, &mut gpui::App) + 'static,
    on_plus: impl Fn(&StepKind, &mut gpui::Window, &mut gpui::App) + 'static,
    on_release: impl Fn(&mut gpui::Window, &mut gpui::App) + 'static,
) -> Div {
    let on_minus: std::rc::Rc<StepHandler> = std::rc::Rc::new(on_minus);
    let on_plus: std::rc::Rc<StepHandler> = std::rc::Rc::new(on_plus);
    let on_release: std::rc::Rc<StepReleaseHandler> = std::rc::Rc::new(on_release);
    stepper_shell_content(
        theme,
        value_text,
        hold_stepper_button(
            id_minus.into(),
            theme,
            enabled,
            "-",
            loc::t(loc::Key::StepperDecrease).into(),
            {
                let step = on_minus.clone();
                move |kind, window, app| step(kind, window, app)
            },
            on_release.clone(),
        ),
        hold_stepper_button(
            id_plus.into(),
            theme,
            enabled,
            "+",
            loc::t(loc::Key::StepperIncrease).into(),
            move |kind, window, app| on_plus(kind, window, app),
            on_release,
        ),
    )
}

/// One -/+ stepper button: a tab stop exposed as a named button whose Invoke
/// applies one normal step, exactly like a Space/Enter press and release.
#[allow(clippy::too_many_arguments)]
fn hold_stepper_button(
    id: gpui::ElementId,
    theme: &UiTheme,
    enabled: bool,
    label: &'static str,
    name: SharedString,
    on_step: impl Fn(&StepKind, &mut gpui::Window, &mut gpui::App) + 'static,
    on_release: std::rc::Rc<StepReleaseHandler>,
) -> crate::a11y::Labelled {
    use plainui::accessibility::{AccessibilityInfo, SemanticRole, wrap_accessible_with_actions};
    use plainui::semantic_actions::{ActionError, SemanticAction};
    let theme = *theme;
    crate::a11y::focus_tracked(id.clone(), move |_, focus, _, _| {
        let theme = &theme;
        let hover = theme.surface_hover;
        let step = std::rc::Rc::new(on_step);
        let step_mouse = step.clone();
        let step_keys = step.clone();
        let release_mouse = on_release.clone();
        let release_out = on_release.clone();
        let release_keys = on_release.clone();
        let mut element = div()
            .id(id)
            .w(px(STEPPER_BUTTON_W))
            .h(px(26.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(CONTROL_INNER_RADIUS))
            .border_1()
            .border_color(rgba(0))
            .text_size(px(fonts::scaled_role_size(TypeRole::Control)))
            .text_color(rgba(theme.text_primary))
            .child(label);
        if enabled {
            element = apply_focus_ring(
                element.track_focus(&focus).tab_index(0),
                theme,
                FocusPolicy::FocusVisible,
            )
            .cursor_pointer()
            .hover(move |s| s.bg(rgba(hover)))
            .active(|s| s.opacity(0.82))
            .on_mouse_down(
                gpui::MouseButton::Left,
                move |event: &gpui::MouseDownEvent, window, app| {
                    let kind =
                        StepKind::from_modifiers(event.modifiers.shift, event.modifiers.control);
                    step_mouse(&kind, window, app);
                },
            )
            .on_mouse_up(
                gpui::MouseButton::Left,
                move |_: &gpui::MouseUpEvent, window, app| release_mouse(window, app),
            )
            .on_mouse_up_out(
                gpui::MouseButton::Left,
                move |_: &gpui::MouseUpEvent, window, app| release_out(window, app),
            )
            .on_key_down(move |event: &gpui::KeyDownEvent, window, app| {
                if matches!(event.keystroke.key.as_str(), "space" | "enter") {
                    step_keys(&StepKind::Normal, window, app);
                }
            })
            .on_key_up(move |event: &gpui::KeyUpEvent, window, app| {
                if matches!(event.keystroke.key.as_str(), "space" | "enter") {
                    release_keys(window, app);
                }
            });
        } else {
            element = element.opacity(DISABLED_OPACITY);
        }
        let mut info = AccessibilityInfo::for_role(SemanticRole::Button);
        info.name = Some(name);
        info.disabled = !enabled;
        wrap_accessible_with_actions(
            element.into_any_element(),
            info,
            enabled.then_some(focus),
            std::rc::Rc::new(move |action, _, window, app| {
                if !enabled {
                    return Err(ActionError::Disabled);
                }
                if action != SemanticAction::Invoke {
                    return Err(ActionError::Unsupported);
                }
                step(&StepKind::Normal, window, app);
                on_release(window, app);
                Ok(())
            }),
        )
    })
}

// GPUI sends hover-style changes to the view that painted the hitbox.
// Keep the entity stable across parent renders so keyboard focus survives.
#[derive(gpui::IntoElement)]
pub(crate) struct SidebarItem {
    id: gpui::ElementId,
    build: Box<dyn Fn() -> AnyElement>,
}

impl SidebarItem {
    pub(crate) fn new(id: gpui::ElementId, build: impl Fn() -> AnyElement + 'static) -> Self {
        Self {
            id,
            build: Box::new(build),
        }
    }
}

impl gpui::RenderOnce for SidebarItem {
    fn render(self, window: &mut gpui::Window, cx: &mut gpui::App) -> impl IntoElement {
        window.with_global_id(self.id.clone(), |id, window| {
            window.with_element_state(id, |view: Option<gpui::Entity<Self>>, _| {
                let view = if let Some(view) = view {
                    view.update(cx, |item, _| *item = self);
                    view
                } else {
                    cx.new(|_| self)
                };
                (view.clone(), view)
            })
        })
    }
}

impl gpui::Render for SidebarItem {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        (self.build)()
    }
}

// NavigationMenuItem has a fixed text slot and menu-level arrow handling.
// A Button keeps each glyph, ellipsized label and badge on its own tab stop.
pub(crate) fn sidebar_nav_item(
    id: impl Into<gpui::ElementId>,
    theme: &UiTheme,
    glyph: &'static str,
    label: impl Into<SharedString>,
    state: SidebarNavState,
    min_height: f32,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> SidebarItem {
    let id = id.into();
    let label = label.into();
    let theme = *theme;
    let on_click = std::rc::Rc::new(on_click);
    SidebarItem::new(id.clone(), move || {
        let theme = &theme;
        let label = label.clone();
        let on_click = on_click.clone();
        let SidebarNavState {
            count_badge,
            active,
            icon_only,
        } = state.clone();
        let bg = if active {
            theme.surface_muted
        } else {
            0x00000000
        };
        let fg = if active {
            theme.text_primary
        } else {
            theme.text_secondary
        };
        let hover = if active {
            theme.surface_muted
        } else {
            theme.surface_hover
        };

        let mut content = div()
            .flex()
            .flex_1()
            .items_center()
            .min_w_0()
            .w_full()
            .when(icon_only, gpui::Styled::justify_center)
            .when(!icon_only, gpui::Styled::justify_between)
            .child(
                div()
                    .flex()
                    .items_center()
                    .when(
                        opentaskbar_core::i18n::direction().is_rtl(),
                        gpui::Styled::flex_row_reverse,
                    )
                    .gap(px(if icon_only { 0.0 } else { 9.0 }))
                    .when(!icon_only, gpui::Styled::flex_1)
                    .min_w_0()
                    .overflow_hidden()
                    .child(icon_glyph(glyph, 16.0, fg))
                    .when(!icon_only, |item| {
                        item.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(fonts::scaled_role_size(TypeRole::Control)))
                                .font_weight(if active {
                                    gpui::FontWeight::SEMIBOLD
                                } else {
                                    gpui::FontWeight::MEDIUM
                                })
                                .text_color(rgba(fg))
                                .child(label.clone()),
                        )
                    }),
            );

        if let Some(cnt) = count_badge.filter(|_| !icon_only) {
            content = content.child(badge(theme, cnt, active));
        }
        let row = action_button(id.clone(), label.clone(), theme, bg, hover, fg, 0)
            .style(
                Style::new()
                    .h_auto()
                    .min_h(if icon_only {
                        min_height.max(40.0)
                    } else {
                        min_height
                    })
                    .rounded(6.0)
                    .px(if icon_only { 0.0 } else { 10.0 }),
            )
            .customize(move |row| {
                let row = row.flex_col().items_stretch().min_w_0().flex_shrink_0();
                if icon_only {
                    row.w(px(40.0))
                } else {
                    row.w_full()
                }
            })
            .active_style(Style::new().opacity(0.86))
            .accessibility(
                plainui::accessibility::AccessibilityConfig::new()
                    .current(active.then_some(plainui::accessibility::AriaCurrent::Page)),
            )
            .content(content)
            .on_click(move |event, window, cx| on_click(event, window, cx));
        // An explicit handle (same tab stop as the internal one) lets the
        // accessibility node report keyboard focus.
        let row = crate::a11y::focus_tracked(id.clone(), move |_, focus, _, _| {
            row.focus_handle(focus).into_any_element()
        });
        if !icon_only {
            return row.into_any_element();
        }
        Tooltip::new((id.clone(), "tooltip"), label)
            .hover_delay(std::time::Duration::from_millis(500))
            .child(row)
            .into_any_element()
    })
}
