#![allow(clippy::unreadable_literal)]
use gpui::CursorStyle;
use plainui::components::{Button, ButtonStyleOverride, ButtonVariant as PlainButtonVariant};
use plainui::style::{Style, StyleColor};

use crate::components::*;

struct SidebarTooltip {
    label: SharedString,
    background: u32,
    foreground: u32,
    border: u32,
}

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

impl Render for SidebarTooltip {
    fn render(&mut self, _window: &mut gpui::Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(8.0))
            .py(px(6.0))
            .rounded(px(6.0))
            .border_1()
            .border_color(rgba(self.border))
            .bg(rgba(self.background))
            .text_size(px(fonts::scaled_size(12.0)))
            .text_color(rgba(self.foreground))
            .child(self.label.clone())
    }
}

/// Desktop toggle with a 36x20 track and a larger interactive target.
pub fn ios_switch(
    id: impl Into<gpui::ElementId>,
    theme: &UiTheme,
    checked: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let track_bg = if checked {
        theme.switch_on
    } else {
        theme.switch_off
    };
    let thumb_left = if checked { px(18.0) } else { px(2.0) };
    let thumb_bg = switch_thumb_color(theme, checked);
    let track_border = if checked {
        track_bg
    } else {
        theme.text_secondary
    };

    apply_focus_ring(
        div()
            .id(id)
            .w(px(40.0))
            .h(px(28.0))
            .rounded(px(14.0))
            .border_2()
            .border_color(rgba(0x00000000))
            .tab_index(0)
            .hover(|style| style.opacity(0.92))
            .active(|style| style.opacity(0.82))
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_center()
            .on_click(on_click),
        theme,
        FocusPolicy::FocusVisible,
    )
    .child(
        div()
            .w(px(36.0))
            .h(px(20.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(rgba(track_border))
            .bg(rgba(track_bg))
            .flex()
            .items_center()
            .child(
                div()
                    .w(px(16.0))
                    .h(px(16.0))
                    .rounded(px(8.0))
                    .bg(rgba(thumb_bg))
                    .ml(thumb_left - px(1.0)),
            ),
    )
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
    button.customize(move |element| {
        let element = element.flex_shrink_0();
        if suppress_tab {
            element.tab_stop(false)
        } else {
            element
        }
    })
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

/// Settings widget-card pill: glyph + label with the card click suppressed.
pub fn card_button(
    id: impl Into<SharedString>,
    theme: &UiTheme,
    glyph: Option<&'static str>,
    label: impl Into<SharedString>,
    selected: bool,
    on_press: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> gpui::Stateful<Div> {
    let id: SharedString = id.into();
    let metrics = ButtonSize::Card.metrics();
    let bg = if selected {
        theme.accent_soft
    } else {
        theme.surface_muted
    };
    let border = if selected {
        theme.line_strong
    } else {
        theme.border
    };
    let fg = if selected {
        theme.accent
    } else {
        theme.text_secondary
    };
    let hover = if selected {
        theme.accent_soft
    } else {
        theme.surface_hover
    };
    let mut row = apply_focus_ring(
        div()
            .id(id)
            .when_some(metrics.min_height(), |el, min_h| el.min_h(px(min_h)))
            .px(px(metrics.px))
            .py(px(metrics.py))
            .rounded(px(metrics.radius))
            .bg(rgba(bg))
            .border_1()
            .border_color(rgba(border))
            .flex()
            .items_center()
            .gap(px(5.0))
            .cursor_pointer()
            .tab_index(0),
        theme,
        FocusPolicy::FocusVisible,
    )
    .hover(move |s| s.bg(rgba(hover)))
    .active(|s| s.opacity(BUTTON_ACTIVE_OPACITY))
    .on_click(on_press);
    if let Some(g) = glyph {
        row = row.child(icon_glyph(g, metrics.font_size, fg));
    }
    row.child(
        div()
            .whitespace_nowrap()
            .text_size(px(fonts::scaled_size(metrics.font_size)))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(rgba(fg))
            .child(label.into()),
    )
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
) -> gpui::Stateful<Div> {
    let id: SharedString = id.into();
    let metrics = ButtonSize::Compact.metrics();
    let (bg, hover_bg, fg, border) = match variant {
        ButtonVariant::Primary => (
            theme.accent_soft,
            theme.accent_soft,
            theme.accent,
            theme.accent,
        ),
        ButtonVariant::Secondary => (
            theme.surface_muted,
            theme.surface_hover,
            theme.text_secondary,
            theme.border,
        ),
        ButtonVariant::Danger => (
            theme.destructive,
            theme.destructive_hover_solid,
            theme.destructive_fg,
            theme.destructive,
        ),
        ButtonVariant::DangerSubtle => (
            theme.destructive_soft,
            theme.destructive_hover,
            theme.destructive,
            theme.destructive,
        ),
        ButtonVariant::Warning => (
            theme.warning_soft,
            theme.warning_hover,
            theme.warning_fg,
            theme.warning,
        ),
    };
    apply_focus_ring(
        div()
            .id(id)
            .when_some(metrics.min_height(), |el, min_h| el.min_h(px(min_h)))
            .px(px(metrics.px))
            .py(px(metrics.py))
            .rounded(px(metrics.radius))
            .bg(rgba(bg))
            .border_1()
            .border_color(rgba(border))
            .cursor_pointer()
            .tab_index(0),
        theme,
        FocusPolicy::FocusVisible,
    )
    .hover(move |s| s.bg(rgba(hover_bg)))
    .active(|s| s.opacity(BUTTON_ACTIVE_OPACITY))
    .on_click(on_press)
    .child(
        div()
            .text_size(px(fonts::scaled_size(metrics.font_size)))
            .text_color(rgba(fg))
            .child(label.into()),
    )
}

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

pub fn segmented_item(
    id: impl Into<gpui::ElementId>,
    theme: &UiTheme,
    label: impl Into<SharedString>,
    active: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let bg = if active { theme.surface } else { 0x00000000 };
    let fg = if active {
        theme.text_primary
    } else {
        theme.text_secondary
    };
    let hover_bg = if active {
        theme.surface
    } else {
        theme.surface_hover
    };
    apply_focus_ring(
        div()
            .id(id)
            .px(px(9.0))
            .py(px(5.0))
            .rounded(px(CONTROL_INNER_RADIUS))
            .border_1()
            .border_color(rgba(if active { theme.border } else { 0 }))
            .bg(rgba(bg))
            .text_size(px(fonts::scaled_size(CONTROL_FONT_SIZE)))
            .font_weight(if active {
                gpui::FontWeight::SEMIBOLD
            } else {
                gpui::FontWeight::MEDIUM
            })
            .text_color(rgba(fg))
            .cursor_pointer()
            .tab_index(0),
        theme,
        FocusPolicy::FocusVisible,
    )
    .hover(move |s| s.bg(rgba(hover_bg)))
    .active(|s| s.opacity(BUTTON_ACTIVE_OPACITY))
    .on_click(on_click)
    .child(label.into())
    .into_any_element()
}

/// Maps a normalized `[0.0, 1.0]` pointer position on a slider track to a bounded step index.
pub(crate) fn slider_step_from_ratio(ratio: f32, steps: usize) -> usize {
    let count = steps.max(2);
    let max_idx = count - 1;
    let clamped = if ratio.is_finite() {
        ratio.clamp(0.0, 1.0)
    } else {
        0.0
    };
    ((clamped * max_idx as f32).round() as usize).min(max_idx)
}

/// Drag payload of a slider track, so one slider never reacts to another's drag.
struct SliderDrag(&'static str);

/// Interactive live slider supporting click, continuous drag, and keyboard arrow adjustments.
/// A drag keeps tracking the pointer after it leaves the track.
pub fn live_slider<F>(
    id_prefix: &'static str,
    theme: &UiTheme,
    ratio: f32,
    steps: usize,
    value_text: impl Into<SharedString>,
    make_handler: F,
) -> Div
where
    F: Fn(usize) -> std::rc::Rc<dyn Fn(&mut gpui::Window, &mut gpui::App)>,
{
    let clamped = ratio.clamp(0.0, 1.0);
    let track_w = 132.0_f32;
    let fill_w = (track_w * clamped).round().clamp(0.0, track_w);
    let thumb_x = (fill_w - 7.0).clamp(0.0, track_w - 14.0);
    let count = steps.max(2);
    let max_idx = count - 1;
    let cur_idx = slider_step_from_ratio(clamped, count);

    // Match the 132 DIP track width (1 DIP per hit cell) so pointer selection achieves full
    // track precision while keyboard arrows still step by 1 across arbitrarily dense ranges.
    let slices = count.min(track_w as usize);
    let mut stops = div().absolute().inset_0().flex().items_center();
    for s in 0..slices {
        let mapped_idx = if slices == count {
            s
        } else {
            slider_step_from_ratio(s as f32 / (slices - 1) as f32, count)
        };
        let cb_down = make_handler(mapped_idx);
        stops = stops.child(
            div()
                .id(SharedString::from(format!("{id_prefix}-{s}")))
                .flex_1()
                .h_full()
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, move |_, win, cx| cb_down(win, cx)),
        );
    }

    let cb_dec = make_handler(cur_idx.saturating_sub(1));
    let cb_inc = make_handler((cur_idx + 1).min(max_idx));
    let cb_min = make_handler(0);
    let cb_max = make_handler(max_idx);
    // Built up front: the drag listener outlives this call, `make_handler` may not.
    let drag_handlers: Vec<_> = (0..count).map(&make_handler).collect();
    // The step last sent by this drag; moves inside one step are ignored.
    let dragged_step = std::cell::Cell::new(None);

    div()
        .flex()
        .items_center()
        .gap(px(10.0))
        .flex_shrink_0()
        .child(
            apply_focus_ring(
                div()
                    .id(SharedString::from(format!("{id_prefix}-track")))
                    .relative()
                    .w(px(track_w))
                    .h(px(22.0))
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(rgba(0))
                    .tab_index(0),
                theme,
                FocusPolicy::FocusVisible,
            )
            .on_key_down(
                move |ev: &KeyDownEvent, win, cx| match ev.keystroke.key.as_str() {
                    "left" | "down" => cb_dec(win, cx),
                    "right" | "up" => cb_inc(win, cx),
                    "home" => cb_min(win, cx),
                    "end" => cb_max(win, cx),
                    _ => {}
                },
            )
            .on_drag(SliderDrag(id_prefix), |_, _, _, cx| cx.new(|_| gpui::Empty))
            .on_drag_move::<SliderDrag>(move |ev, win, cx| {
                if ev.drag(cx).0 != id_prefix {
                    return;
                }
                let width = f32::from(ev.bounds.size.width).max(1.0);
                let offset = f32::from(ev.event.position.x - ev.bounds.origin.x);
                let step = slider_step_from_ratio(offset / width, count);
                if dragged_step.replace(Some(step)) != Some(step) {
                    drag_handlers[step](win, cx);
                }
            })
            .flex()
            .items_center()
            .child(
                div()
                    .w_full()
                    .h(px(5.0))
                    .rounded(px(3.0))
                    .bg(rgba(theme.switch_off))
                    .overflow_hidden()
                    .child(
                        div()
                            .w(px(fill_w))
                            .h_full()
                            .rounded(px(3.0))
                            .bg(rgba(theme.line_strong)),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .left(px(thumb_x))
                    .w(px(14.0))
                    .h(px(14.0))
                    .rounded(px(7.0))
                    .bg(rgba(theme.switch_thumb))
                    .border_1()
                    .border_color(rgba(theme.line_strong)),
            )
            .child(stops),
        )
        .child(
            div()
                .w(px(SLIDER_VALUE_WIDTH))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_end()
                .whitespace_nowrap()
                .text_size(px(fonts::scaled_size(CONTROL_FONT_SIZE)))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgba(theme.text_primary))
                .child(value_text.into()),
        )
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
                .text_size(px(fonts::scaled_size(11.5)))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgba(theme.text_primary))
                .child(value),
        )
        .child(plus)
}

/// Stepper whose +/- buttons apply one step on press and then repeat with acceleration
/// while the mouse button stays down. Shift/Ctrl select the fine/coarse increment and
/// `on_release` is called on mouse up, mouse out and window focus loss so the owner can
/// stop its repeat task and persist one debounced save.
#[allow(clippy::too_many_arguments)]
pub fn hold_stepper(
    id_minus: impl Into<gpui::ElementId>,
    id_plus: impl Into<gpui::ElementId>,
    theme: &UiTheme,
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
            "-",
            {
                let step = on_minus.clone();
                move |kind, window, app| step(kind, window, app)
            },
            on_release.clone(),
        ),
        hold_stepper_button(
            id_plus.into(),
            theme,
            "+",
            move |kind, window, app| on_plus(kind, window, app),
            on_release,
        ),
    )
}

fn hold_stepper_button(
    id: gpui::ElementId,
    theme: &UiTheme,
    label: &'static str,
    on_step: impl Fn(&StepKind, &mut gpui::Window, &mut gpui::App) + 'static,
    on_release: std::rc::Rc<StepReleaseHandler>,
) -> gpui::Stateful<Div> {
    let hover = theme.surface_hover;
    let step = std::rc::Rc::new(on_step);
    let step_mouse = step.clone();
    let step_keys = step;
    let release_mouse = on_release.clone();
    let release_out = on_release.clone();
    apply_focus_ring(
        div()
            .id(id)
            .w(px(STEPPER_BUTTON_W))
            .h(px(26.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(CONTROL_INNER_RADIUS))
            .border_1()
            .border_color(rgba(0))
            .tab_index(0),
        theme,
        FocusPolicy::FocusVisible,
    )
    .text_size(px(fonts::scaled_size(13.0)))
    .text_color(rgba(theme.text_primary))
    .cursor_pointer()
    .hover(move |s| s.bg(rgba(hover)))
    .active(|s| s.opacity(0.82))
    .on_mouse_down(
        gpui::MouseButton::Left,
        move |event: &gpui::MouseDownEvent, window, app| {
            let kind = StepKind::from_modifiers(event.modifiers.shift, event.modifiers.control);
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
            on_release(window, app);
        }
    })
    .child(label)
}

pub fn sidebar_nav_item(
    id: impl Into<gpui::ElementId>,
    theme: &UiTheme,
    glyph: &'static str,
    label: impl Into<SharedString>,
    state: SidebarNavState,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> gpui::Stateful<Div> {
    let label = label.into();
    let SidebarNavState {
        count_badge,
        active,
        icon_only,
    } = state;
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

    let mut row = apply_focus_ring(
        div()
            .id(id)
            .relative()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .px(px(10.0))
            .min_h(px(38.0))
            .rounded(px(6.0))
            .border_1()
            .border_color(rgba(0))
            .bg(rgba(bg))
            .when(icon_only, |item| {
                item.w(px(40.0))
                    .h(px(40.0))
                    .min_h(px(40.0))
                    .px(px(0.0))
                    .justify_center()
            })
            .tab_index(0),
        theme,
        FocusPolicy::FocusVisible,
    )
    .cursor_pointer()
    .hover(move |s| s.bg(rgba(hover)))
    .active(|s| s.opacity(0.86))
    .on_click(on_click)
    .child(
        div()
            .flex()
            .items_center()
            .gap(px(if icon_only { 0.0 } else { 9.0 }))
            .flex_1()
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
                        .text_size(px(fonts::scaled_size(13.0)))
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

    // The full label stays reachable on hover in both layouts: localized names can
    // be ellipsized in the expanded sidebar just as they are hidden in the icon rail.
    {
        let tooltip_label = label.clone();
        let background = theme.surface;
        let foreground = theme.text_primary;
        let border = theme.border;
        row = row.tooltip(move |_, cx| {
            cx.new(|_| SidebarTooltip {
                label: tooltip_label.clone(),
                background,
                foreground,
                border,
            })
            .into()
        });
    }

    if let Some(cnt) = count_badge.filter(|_| !icon_only) {
        row = row.child(badge(theme, cnt, active));
    }
    row
}
