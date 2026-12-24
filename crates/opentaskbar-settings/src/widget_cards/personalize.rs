//! Per-widget personalization rows inside the widget editor modal:
//! chip part layout, hover expansion, conditional visibility rules, and per-widget glass.

use std::rc::Rc;

use opentaskbar_core::settings::{
    ChipPart, ChipPartLayout, DEFAULT_GLASS_OPACITY, QuickSettingsGroup, QuickSettingsOrder,
    VisibilityRule, VisibilityTrigger, WidgetGlass, supports_button_order, supports_chip_layout,
};
use plainui::components::{
    Button, ButtonSize as PlainButtonSize, ButtonStyleOverride, ButtonVariant as PlainButtonVariant,
};
use plainui::style::Style;

use crate::components::{control_paint, square_icon_button};
use crate::plainui_theme::rgba_u32_to_hsla;
use crate::*;

const RULE_MINUTE_STEP: i32 = 30;
const RULE_MINUTE_MAX: i32 = 24 * 60 - RULE_MINUTE_STEP;

/// Curated glass tint presets paired with the active theme accent.
const GLASS_PRESET_HEXES: [&str; 8] = [
    "#3B82F6", "#6366F1", "#A855F7", "#EC4899", "#10B981", "#F59E0B", "#EF4444", "#64748B",
];

const fn chip_part_slug(part: ChipPart) -> &'static str {
    match part {
        ChipPart::Icon => "icon",
        ChipPart::Text => "text",
        ChipPart::Value => "value",
        ChipPart::Graph => "graph",
    }
}

/// `order` with `group` one step earlier or later; unchanged at the end it is moved to.
fn move_button_group(
    mut order: QuickSettingsOrder,
    group: QuickSettingsGroup,
    later: bool,
) -> QuickSettingsOrder {
    if let Some(from) = order.iter().position(|item| *item == group) {
        let to = if later {
            (from + 1).min(order.len() - 1)
        } else {
            from.saturating_sub(1)
        };
        order.swap(from, to);
    }
    order
}

/// One line of a reorderable list: its name and the controls that change it.
fn order_line(
    label: &'static str,
    active: bool,
    controls: impl IntoIterator<Item = AnyElement>,
    t: &UiTheme,
) -> gpui::Div {
    div()
        .w_full()
        .min_w_0()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(spacing::LG))
        .px(px(10.0))
        .py(px(6.0))
        .rounded(px(8.0))
        .bg(rgba(t.surface_muted))
        .border_1()
        .border_color(rgba(t.border))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(fonts::scaled_role_size(
                    opentaskbar_design::tokens::TypeRole::Control,
                )))
                .text_color(rgba(if active {
                    t.text_primary
                } else {
                    t.text_secondary
                }))
                .child(label),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(spacing::MD))
                .children(controls),
        )
}

/// Applies one reorder step starting from the stored layout or the default chip layout.
/// Even if the resulting order matches `ChipPartLayout::default()`, it stays an explicit layout.
pub(crate) fn apply_part_move(
    current: Option<&ChipPartLayout>,
    part: ChipPart,
    towards_end: bool,
) -> Option<ChipPartLayout> {
    let mut next = current.cloned().unwrap_or_default();
    next.move_part(part, towards_end).then_some(next)
}

/// Applies one visibility toggle starting from the stored layout or the default chip layout.
/// Returns `None` when hiding the last visible part (which `ChipPartLayout::set_visible` refuses).
pub(crate) fn apply_part_visible(
    current: Option<&ChipPartLayout>,
    part: ChipPart,
    visible: bool,
) -> Option<ChipPartLayout> {
    let mut next = current.cloned().unwrap_or_default();
    next.set_visible(part, visible).then_some(next)
}

/// Whether `part`'s visibility switch can be toggled without leaving an empty chip.
pub(crate) fn can_toggle_part_visible(layout: &ChipPartLayout, part: ChipPart) -> bool {
    !(layout.is_visible(part) && layout.visible().count() <= 1)
}

/// Visibility rule choices offered for `id`: Always (`None`) plus every trigger that applies.
pub(crate) fn visibility_trigger_options(id: &str) -> Vec<Option<VisibilityTrigger>> {
    std::iter::once(None)
        .chain(
            VisibilityTrigger::ALL
                .into_iter()
                .filter(|trigger| trigger.applies_to(id))
                .map(Some),
        )
        .collect()
}

/// Switches the active visibility trigger while preserving any previously chosen percent
/// limit and time window.
pub(crate) fn switch_visibility_trigger(
    current: Option<VisibilityRule>,
    next: Option<VisibilityTrigger>,
) -> Option<VisibilityRule> {
    let when = next?;
    let mut rule = current.unwrap_or_else(|| VisibilityRule::new(when));
    rule.when = when;
    Some(rule)
}

/// Formats a minute-of-day (`0..=1439`) respecting the user's 24-hour clock preference.
pub(crate) fn format_rule_minute(minute: u16, clock_24_hour: bool) -> String {
    let clamped = minute.min(24 * 60 - 1);
    widgets::telemetry::format_world_time((clamped / 60) as u8, (clamped % 60) as u8, clock_24_hour)
}

/// Converts a GPUI packed `0xRRGGBBAA` color to `#RRGGBB`.
pub(crate) fn gpui_rgba_to_hex(color: u32) -> String {
    let r = (color >> 24) & 0xff;
    let g = (color >> 16) & 0xff;
    let b = (color >> 8) & 0xff;
    format!("#{r:02X}{g:02X}{b:02X}")
}

/// Maps a widget glass opacity percentage (`0..=100`) to an 8-bit brush alpha (`0..=255`).
pub(crate) fn glass_opacity_to_alpha(percent: u8) -> u8 {
    ((f32::from(percent.min(100)) * 255.0) / 100.0).round() as u8
}

/// Maps an 8-bit brush alpha (`0..=255`) to a widget glass opacity percentage (`0..=100`).
pub(crate) fn glass_alpha_to_opacity(alpha: u8) -> u8 {
    ((f32::from(alpha) / 255.0) * 100.0).round() as u8
}

/// Default per-widget glass created when toggling widget glass on: the theme accent at
/// `DEFAULT_GLASS_OPACITY`.
pub(crate) fn default_widget_glass(accent_rgba: u32) -> Option<WidgetGlass> {
    WidgetGlass::new(&gpui_rgba_to_hex(accent_rgba), DEFAULT_GLASS_OPACITY)
}

/// Swatch presets shown for `WidgetGlassColor`: active theme accent first, then curated
/// tints without duplicating the accent hex.
pub(crate) fn glass_preset_colors(accent_rgba: u32) -> Vec<(String, u32)> {
    let accent_hex = gpui_rgba_to_hex(accent_rgba);
    let accent_opaque = (accent_rgba & 0xffff_ff00) | 0xff;
    let mut presets = Vec::with_capacity(GLASS_PRESET_HEXES.len() + 1);
    presets.push((accent_hex.clone(), accent_opaque));
    for hex in GLASS_PRESET_HEXES {
        if hex.eq_ignore_ascii_case(&accent_hex) {
            continue;
        }
        if let Some(rgb) = opentaskbar_design::parse_hex_rgb(hex) {
            presets.push((hex.to_owned(), opentaskbar_design::gpui_rgba(rgb, 0xff)));
        }
    }
    presets
}

impl SettingsView {
    /// Renders per-widget personalization controls inside the widget editor modal.
    pub(crate) fn render_widget_personal_rows(
        &self,
        id: &str,
        t: &UiTheme,
        _window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        let personal = self.settings.widget_personal(id);

        if supports_chip_layout(id) {
            rows.push(self.render_chip_layout_row(
                id,
                personal.and_then(|p| p.layout.as_ref()),
                t,
                cx,
            ));
        }
        if supports_button_order(id) {
            rows.push(self.render_button_order_row(t, cx));
        }
        rows.push(self.render_widget_expand_row(id, personal.is_some_and(|p| p.expand), t, cx));

        rows.extend(self.render_visibility_rule_rows(id, personal.and_then(|p| p.rule), t, cx));
        rows.extend(self.render_widget_glass_rows(
            id,
            personal.and_then(|p| p.glass.as_ref()),
            t,
            cx,
        ));

        rows
    }

    fn render_chip_layout_row(
        &self,
        id: &str,
        stored: Option<&ChipPartLayout>,
        t: &UiTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let layout = stored.cloned().unwrap_or_default();
        let total = ChipPart::ALL.len();
        let mut list = div().w_full().flex().flex_col().gap(px(spacing::MD));

        for (index, (part, visible)) in layout.parts().enumerate() {
            let slug = chip_part_slug(part);
            let part_label = loc::t(part.label_key());
            let can_toggle = can_toggle_part_visible(&layout, part);
            let widget_id = id.to_owned();
            let [earlier_btn, later_btn] = self.move_buttons(
                slug,
                part_label,
                (index, total),
                t,
                move |settings, later| {
                    let current = settings
                        .widget_personal(&widget_id)
                        .and_then(|p| p.layout.as_ref());
                    if let Some(next) = apply_part_move(current, part, later) {
                        settings.set_chip_part_layout(&widget_id, Some(next));
                    }
                },
                cx,
            );

            let widget_id = id.to_owned();
            let toggle = crate::a11y::name_scope(
                SharedString::from(part_label),
                self.bool_switch_with_state(
                    SharedString::from(format!("chip-part-visible-{slug}")),
                    t,
                    can_toggle,
                    BoolSwitchBinding::Custom {
                        checked: visible,
                        on_toggle: Rc::new(move |this, _, cx| {
                            let current = this
                                .settings
                                .widget_personal(&widget_id)
                                .and_then(|p| p.layout.as_ref());
                            if let Some(next) = apply_part_visible(current, part, !visible) {
                                this.settings.set_chip_part_layout(&widget_id, Some(next));
                                this.auto_save(cx);
                                cx.notify();
                            }
                        }),
                    },
                    cx,
                ),
            );

            list = list.child(order_line(
                part_label,
                visible,
                [earlier_btn, later_btn, toggle.into_any_element()],
                t,
            ));
        }

        if stored.is_some() {
            let widget_id = id.to_owned();
            list = list.child(self.order_reset(
                t,
                move |settings| settings.set_chip_part_layout(&widget_id, None),
                cx,
            ));
        }

        self.setting_row(
            None,
            t,
            Some("\u{E80A}"),
            loc::t(loc::Key::ChipPartsTitle),
            Some(loc::t(loc::Key::SettingDescChipParts).into()),
            list,
            SettingRowLayout::Stack,
        )
    }

    /// The order of the buttons on the quick settings chip.
    fn render_button_order_row(&self, t: &UiTheme, cx: &mut Context<Self>) -> AnyElement {
        let order = self.settings.quick_settings_order();
        let mut list = div().w_full().flex().flex_col().gap(px(spacing::MD));
        for (index, group) in order.into_iter().enumerate() {
            let label = loc::t(group.label_key());
            let buttons = self.move_buttons(
                &(group as u8).to_string(),
                label,
                (index, order.len()),
                t,
                move |settings, later| {
                    let order = move_button_group(settings.quick_settings_order(), group, later);
                    settings.set_quick_settings_order(order);
                },
                cx,
            );
            list = list.child(order_line(label, true, buttons, t));
        }
        if order != QuickSettingsGroup::ALL {
            list = list.child(self.order_reset(
                t,
                |settings| settings.set_quick_settings_order(QuickSettingsGroup::ALL),
                cx,
            ));
        }
        self.setting_row(
            None,
            t,
            Some("\u{E80A}"),
            loc::t(loc::Key::ChipPartsTitle),
            Some(loc::t(loc::Key::SettingDescChipParts).into()),
            list,
            SettingRowLayout::Stack,
        )
    }

    /// The arrows that move the item named `label` one step `(earlier, later)` from its
    /// `place` (index and count). `apply` learns whether it moves later.
    fn move_buttons(
        &self,
        slug: &str,
        label: &str,
        place: (usize, usize),
        t: &UiTheme,
        apply: impl Fn(&mut DockSettings, bool) + Clone + 'static,
        cx: &mut Context<Self>,
    ) -> [AnyElement; 2] {
        let steps = [
            (
                "earlier",
                "\u{E70E}",
                loc::Key::ChipPartMoveEarlier.arg(label),
                place.0 > 0,
            ),
            (
                "later",
                "\u{E70D}",
                loc::Key::ChipPartMoveLater.arg(label),
                place.0 + 1 < place.1,
            ),
        ];
        steps.map(|(step, glyph, name, enabled)| {
            let id = SharedString::from(format!("chip-part-{step}-{slug}"));
            let focus = enabled.then(|| self.switch_focus_handle(&id.clone().into(), cx));
            let ink = if enabled {
                t.text_primary
            } else {
                t.text_secondary
            };
            let apply = apply.clone();
            let later = step == "later";
            let button = square_icon_button(id, icon_glyph(glyph, 11.0, ink), 26.0)
                .accessible_label(loc::t(name))
                .disabled(!enabled)
                .style(
                    Style::new()
                        .rounded(6.0)
                        .bg(control_paint(t.surface_muted))
                        .border_width(1.0)
                        .border_color(control_paint(t.border)),
                )
                .hover_style(Style::new().bg(control_paint(t.surface_hover)))
                .focus_style(Style::new().border_width(1.0).border_color(control_paint(
                    if t.focus_visible {
                        t.focus_indicator
                    } else {
                        t.border
                    },
                )))
                .on_click(cx.listener(move |this, _, _, cx| {
                    apply(&mut this.settings, later);
                    this.auto_save(cx);
                    cx.notify();
                }));
            match focus {
                Some(focus) => button.focus_handle(focus).into_any_element(),
                None => button.into_any_element(),
            }
        })
    }

    /// The button below a changed order that brings the original back.
    fn order_reset(
        &self,
        t: &UiTheme,
        apply: impl Fn(&mut DockSettings) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .w_full()
            .flex()
            .justify_end()
            .pt(px(spacing::XS))
            .child(
                Button::with_id("chip-part-reset", loc::t(loc::Key::ThemeEditorReset))
                    .variant(PlainButtonVariant::Secondary)
                    .size(PlainButtonSize::Sm)
                    .style_override(crate::plainui_theme::secondary_button_override(t))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        apply(&mut this.settings);
                        this.auto_save(cx);
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    fn render_widget_expand_row(
        &self,
        id: &str,
        expand: bool,
        t: &UiTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let widget_id = id.to_owned();
        let control = self.bool_switch(
            "widget-personal-expand",
            t,
            BoolSwitchBinding::Custom {
                checked: expand,
                on_toggle: Rc::new(move |this, _, cx| {
                    this.settings.set_widget_expand(&widget_id, !expand);
                    this.auto_save(cx);
                    cx.notify();
                }),
            },
            cx,
        );
        self.setting_row(
            None,
            t,
            Some("\u{E740}"),
            loc::t(loc::Key::WidgetExpandTitle),
            Some(loc::t(loc::Key::SettingDescWidgetExpand).into()),
            control,
            SettingRowLayout::Inline,
        )
    }

    fn render_visibility_rule_rows(
        &self,
        id: &str,
        rule: Option<VisibilityRule>,
        t: &UiTheme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        let current_trigger = rule.map(|r| r.when);
        let options: Vec<(&'static str, Option<VisibilityTrigger>)> =
            visibility_trigger_options(id)
                .into_iter()
                .map(|trigger| {
                    let label = match trigger {
                        None => loc::t(loc::Key::VisibilityRuleAlways),
                        Some(trigger) => loc::t(trigger.label_key()),
                    };
                    (label, trigger)
                })
                .collect();

        let widget_id = id.to_owned();
        let dropdown = self.enum_dropdown(
            "widget-vis-rule",
            t,
            options,
            current_trigger,
            move |this, next, cx| {
                let current = this
                    .settings
                    .widget_personal(&widget_id)
                    .and_then(|p| p.rule);
                let updated = switch_visibility_trigger(current, next);
                this.settings.set_visibility_rule(&widget_id, updated);
                this.auto_save(cx);
                cx.notify();
            },
            cx,
        );
        rows.push(self.setting_row(
            None,
            t,
            Some("\u{E890}"),
            loc::t(loc::Key::VisibilityRuleTitle),
            Some(loc::t(loc::Key::SettingDescVisibilityRule).into()),
            dropdown,
            SettingRowLayout::Inline,
        ));

        let Some(active_rule) = rule else {
            return rows;
        };

        if active_rule.when.uses_percent() {
            let readout_text = SharedString::from(loc::t(
                loc::Key::Percent.arg(&active_rule.percent.to_string()),
            ));
            let read_id = id.to_owned();
            let write_id = id.to_owned();
            let stepper = self.stepper_with_readout(
                "widget-vis-limit",
                t,
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(readout_text.clone()),
                readout_text,
                1,
                99,
                1,
                Rc::new(move |s: &DockSettings| {
                    i32::from(
                        s.widget_personal(&read_id)
                            .and_then(|p| p.rule)
                            .map_or(active_rule.percent, |r| r.percent),
                    )
                }),
                Rc::new(move |s: &mut DockSettings, value: i32| {
                    if let Some(mut r) = s.widget_personal(&write_id).and_then(|p| p.rule) {
                        r.percent = value.clamp(1, 99) as u8;
                        s.set_visibility_rule(&write_id, Some(r));
                    }
                }),
                cx,
            );
            rows.push(self.setting_row(
                None,
                t,
                Some("\u{E94E}"),
                loc::t(loc::Key::VisibilityRuleLimit),
                None,
                stepper,
                SettingRowLayout::Inline,
            ));
        } else if active_rule.when == VisibilityTrigger::TimeRange {
            let clock_24 = self.settings.clock_24_hour;
            let from_text =
                SharedString::from(format_rule_minute(active_rule.start_minute, clock_24));
            let from_read_id = id.to_owned();
            let from_write_id = id.to_owned();
            let from_stepper = self.stepper_with_readout(
                "widget-vis-from",
                t,
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(from_text.clone()),
                from_text,
                0,
                RULE_MINUTE_MAX,
                RULE_MINUTE_STEP,
                Rc::new(move |s: &DockSettings| {
                    i32::from(
                        s.widget_personal(&from_read_id)
                            .and_then(|p| p.rule)
                            .map_or(active_rule.start_minute, |r| r.start_minute),
                    )
                }),
                Rc::new(move |s: &mut DockSettings, value: i32| {
                    if let Some(mut r) = s.widget_personal(&from_write_id).and_then(|p| p.rule) {
                        r.start_minute = value.clamp(0, RULE_MINUTE_MAX) as u16;
                        s.set_visibility_rule(&from_write_id, Some(r));
                    }
                }),
                cx,
            );
            rows.push(self.setting_row(
                None,
                t,
                Some("\u{E823}"),
                loc::t(loc::Key::VisibilityRuleFrom),
                None,
                from_stepper,
                SettingRowLayout::Inline,
            ));

            let until_text =
                SharedString::from(format_rule_minute(active_rule.end_minute, clock_24));
            let until_read_id = id.to_owned();
            let until_write_id = id.to_owned();
            let until_stepper = self.stepper_with_readout(
                "widget-vis-until",
                t,
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(until_text.clone()),
                until_text,
                0,
                RULE_MINUTE_MAX,
                RULE_MINUTE_STEP,
                Rc::new(move |s: &DockSettings| {
                    i32::from(
                        s.widget_personal(&until_read_id)
                            .and_then(|p| p.rule)
                            .map_or(active_rule.end_minute, |r| r.end_minute),
                    )
                }),
                Rc::new(move |s: &mut DockSettings, value: i32| {
                    if let Some(mut r) = s.widget_personal(&until_write_id).and_then(|p| p.rule) {
                        r.end_minute = value.clamp(0, RULE_MINUTE_MAX) as u16;
                        s.set_visibility_rule(&until_write_id, Some(r));
                    }
                }),
                cx,
            );
            rows.push(self.setting_row(
                None,
                t,
                Some("\u{E823}"),
                loc::t(loc::Key::VisibilityRuleUntil),
                None,
                until_stepper,
                SettingRowLayout::Inline,
            ));
        }

        rows
    }

    fn render_widget_glass_rows(
        &self,
        id: &str,
        glass: Option<&WidgetGlass>,
        t: &UiTheme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        let enabled = glass.is_some();
        let accent_rgba = t.accent;
        let widget_id = id.to_owned();
        let toggle = self.bool_switch(
            "widget-glass-enabled",
            t,
            BoolSwitchBinding::Custom {
                checked: enabled,
                on_toggle: Rc::new(move |this, _, cx| {
                    let next = if enabled {
                        None
                    } else {
                        default_widget_glass(accent_rgba)
                    };
                    this.settings.set_widget_glass(&widget_id, next);
                    this.auto_save(cx);
                    cx.notify();
                }),
            },
            cx,
        );
        rows.push(self.setting_row(
            None,
            t,
            Some("\u{E790}"),
            loc::t(loc::Key::WidgetGlassTitle),
            Some(loc::t(loc::Key::SettingDescWidgetGlass).into()),
            toggle,
            SettingRowLayout::Inline,
        ));

        let Some(active_glass) = glass else {
            return rows;
        };

        let presets = glass_preset_colors(t.accent);
        let ring_color = if t.focus_visible {
            t.focus_indicator
        } else {
            t.border
        };
        let mut swatches = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(px(spacing::MD));
        for (index, (hex, color)) in presets.into_iter().enumerate() {
            let selected = active_glass.color.eq_ignore_ascii_case(&hex);
            let border = if selected { t.text_primary } else { t.border };
            let swatch_id = SharedString::from(format!("widget-glass-swatch-{index}"));
            let widget_id = id.to_owned();
            let chosen_hex = hex.clone();
            let fill = rgba_u32_to_hsla(color);
            swatches = swatches.child(
                Button::with_id(swatch_id, hex)
                    .variant(PlainButtonVariant::Secondary)
                    .style_override(ButtonStyleOverride {
                        background: Some(fill),
                        hover_background: Some(fill),
                        active_background: Some(fill),
                        border_color: Some(rgba_u32_to_hsla(border)),
                        ..ButtonStyleOverride::default()
                    })
                    .style(
                        Style::new()
                            .w(22.0)
                            .h(22.0)
                            .px(0.0)
                            .py(0.0)
                            .rounded(99.0)
                            .border_width(2.0),
                    )
                    .content(div())
                    .hover_style(Style::new().opacity(0.88))
                    .focus_style(
                        Style::new()
                            .border_width(2.0)
                            .border_color(control_paint(ring_color)),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let opacity = this
                            .settings
                            .widget_personal(&widget_id)
                            .and_then(|p| p.glass.as_ref())
                            .map_or(DEFAULT_GLASS_OPACITY, |g| g.opacity);
                        if let Some(next) = WidgetGlass::new(&chosen_hex, opacity) {
                            this.settings.set_widget_glass(&widget_id, Some(next));
                            this.auto_save(cx);
                            cx.notify();
                        }
                    }))
                    .customize(gpui::Styled::flex_shrink_0),
            );
        }
        swatches = swatches.child(
            color_field(
                "widget-glass-color-picker",
                t,
                true,
                parse_hex_color(&active_glass.color),
                active_glass.color.clone(),
                None,
                false,
                cx.listener(|this, _, _, cx| {
                    this.open_brush_picker(BrushPickerTarget::WidgetGlass, cx);
                }),
                None::<fn(&gpui::ClickEvent, &mut Window, &mut gpui::App)>,
            )
            .flex_shrink_0(),
        );
        rows.push(self.setting_row(
            None,
            t,
            Some("\u{E790}"),
            loc::t(loc::Key::WidgetGlassColor),
            None,
            swatches,
            SettingRowLayout::Inline,
        ));

        let opacity = active_glass.opacity.min(100);
        let opacity_label = loc::t(loc::Key::Percent.arg(&opacity.to_string()));
        let widget_id = id.to_owned();
        let opacity_slider = self.setting_slider(
            "widget-glass-opacity",
            t,
            f32::from(opacity) / 100.0,
            101,
            opacity_label,
            move |this, index, _, cx| {
                let next_opacity = index.min(100) as u8;
                let color = this
                    .settings
                    .widget_personal(&widget_id)
                    .and_then(|p| p.glass.as_ref())
                    .map(|g| g.color.clone());
                if let Some(color) = color
                    && let Some(next) = WidgetGlass::new(&color, next_opacity)
                {
                    this.settings.set_widget_glass(&widget_id, Some(next));
                    this.auto_save(cx);
                    cx.notify();
                }
            },
            cx,
        );
        rows.push(self.setting_row(
            None,
            t,
            Some("\u{E793}"),
            loc::t(loc::Key::WidgetGlassOpacity),
            None,
            opacity_slider,
            SettingRowLayout::Inline,
        ));

        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn part_layout_edits_preserve_explicit_layout_and_protect_last_visible_part() {
        // First move starts from default order [Icon, Text, Value, Graph].
        let moved = apply_part_move(None, ChipPart::Icon, true).expect("icon moves later");
        let order: Vec<ChipPart> = moved.parts().map(|(part, _)| part).collect();
        assert_eq!(
            order,
            vec![
                ChipPart::Text,
                ChipPart::Icon,
                ChipPart::Value,
                ChipPart::Graph
            ]
        );
        // Moving back to default still yields an explicit layout.
        let back = apply_part_move(Some(&moved), ChipPart::Icon, false).expect("icon moves back");
        assert_eq!(back, ChipPartLayout::default());
        // Cannot move past the ends.
        assert!(apply_part_move(None, ChipPart::Icon, false).is_none());
        assert!(apply_part_move(None, ChipPart::Graph, true).is_none());

        // Hide three parts; the last visible part must be protected.
        let mut layout = ChipPartLayout::default();
        for part in [ChipPart::Text, ChipPart::Value, ChipPart::Graph] {
            assert!(can_toggle_part_visible(&layout, part));
            layout = apply_part_visible(Some(&layout), part, false).expect("hide part");
        }
        assert!(!can_toggle_part_visible(&layout, ChipPart::Icon));
        assert!(apply_part_visible(Some(&layout), ChipPart::Icon, false).is_none());
        // Showing a hidden part is still allowed.
        assert!(can_toggle_part_visible(&layout, ChipPart::Value));
        let restored = apply_part_visible(Some(&layout), ChipPart::Value, true).expect("show part");
        assert!(can_toggle_part_visible(&restored, ChipPart::Icon));
    }

    #[test]
    fn visibility_rule_options_match_widget_capabilities() {
        let stats = visibility_trigger_options("stats");
        assert_eq!(stats[0], None);
        assert!(stats.contains(&Some(VisibilityTrigger::ValueBelow)));
        assert!(stats.contains(&Some(VisibilityTrigger::ValueAbove)));
        assert!(stats.contains(&Some(VisibilityTrigger::TimeRange)));
        assert!(!stats.contains(&Some(VisibilityTrigger::Active)));

        let media = visibility_trigger_options("media");
        assert_eq!(media[0], None);
        assert!(!media.contains(&Some(VisibilityTrigger::ValueBelow)));
        assert!(!media.contains(&Some(VisibilityTrigger::ValueAbove)));
        assert!(media.contains(&Some(VisibilityTrigger::Active)));
        assert!(media.contains(&Some(VisibilityTrigger::TimeRange)));

        let clock = visibility_trigger_options("clock");
        assert_eq!(clock[0], None);
        assert!(!clock.contains(&Some(VisibilityTrigger::ValueBelow)));
        assert!(!clock.contains(&Some(VisibilityTrigger::Active)));
        assert!(clock.contains(&Some(VisibilityTrigger::BatteryBelow)));
    }

    #[test]
    fn switching_visibility_trigger_keeps_percent_and_time_range() {
        let initial = VisibilityRule {
            when: VisibilityTrigger::ValueBelow,
            percent: 42,
            start_minute: 8 * 60 + 30,
            end_minute: 21 * 60,
        };
        let switched = switch_visibility_trigger(Some(initial), Some(VisibilityTrigger::TimeRange))
            .expect("switched rule");
        assert_eq!(switched.when, VisibilityTrigger::TimeRange);
        assert_eq!(switched.percent, 42);
        assert_eq!(switched.start_minute, 8 * 60 + 30);
        assert_eq!(switched.end_minute, 21 * 60);

        let cleared = switch_visibility_trigger(Some(switched), None);
        assert!(cleared.is_none());
    }

    #[test]
    fn glass_toggle_default_produces_valid_glass_and_presets() {
        let accent = 0x2563_EBFF;
        let glass = default_widget_glass(accent).expect("valid default glass");
        assert_eq!(glass.color, "#2563EB");
        assert_eq!(glass.opacity, DEFAULT_GLASS_OPACITY);
        assert_eq!(glass.rgb(), Some((0x25, 0x63, 0xEB)));

        let presets = glass_preset_colors(accent);
        assert_eq!(presets[0].0, "#2563EB");
        assert!(presets.len() >= 2);
        // When the theme accent matches a preset, it is not duplicated.
        let dup_accent = 0x3B82_F6FF;
        let deduped = glass_preset_colors(dup_accent);
        assert_eq!(
            deduped
                .iter()
                .filter(|(hex, _)| hex.eq_ignore_ascii_case("#3B82F6"))
                .count(),
            1
        );
    }

    #[test]
    fn format_rule_minute_honours_clock_format() {
        assert_eq!(format_rule_minute(0, true), "00:00");
        assert_eq!(format_rule_minute(9 * 60 + 30, true), "09:30");
        assert_eq!(format_rule_minute(18 * 60, true), "18:00");
        let twelve = format_rule_minute(18 * 60, false);
        assert!(twelve.starts_with("6:00 "), "got {twelve}");
    }

    #[gpui::test]
    fn render_widget_personal_rows_renders_supported_and_media_without_panicking(
        cx: &mut gpui::TestAppContext,
    ) {
        let _window_guard = crate::window_chrome::settings_view_test_guard();
        let mut settings = DockSettings::default();
        settings.set_chip_part_layout("stats", Some(ChipPartLayout::default()));
        settings.set_widget_expand("stats", true);
        settings.set_visibility_rule(
            "stats",
            Some(VisibilityRule::new(VisibilityTrigger::ValueAbove)),
        );
        settings.set_widget_glass("stats", default_widget_glass(0x3B82_F6FF));

        let (view, cx) = cx.add_window_view(|window, cx| {
            SettingsView::new_with_recovery(
                settings,
                None,
                gpui::size(px(1180.0), px(860.0)),
                window,
                cx,
            )
        });
        cx.run_until_parked();

        for id in ["stats", "media", "quicksettings", "screenshot"] {
            view.update(cx, |this, cx| {
                this.open_widget_editor(WidgetEditor::Widget(id.to_owned()), cx);
            });
            cx.update(|window, _| window.refresh());
            cx.run_until_parked();
        }

        // A changed button order adds the reset button to its row.
        view.update(cx, |this, cx| {
            let order = move_button_group(
                this.settings.quick_settings_order(),
                QuickSettingsGroup::Panel,
                false,
            );
            this.settings.set_quick_settings_order(order);
            this.open_widget_editor(WidgetEditor::Widget("quicksettings".to_owned()), cx);
        });
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();

        // Also exercise the TimeRange stepper rows.
        view.update(cx, |this, cx| {
            this.settings.set_visibility_rule(
                "stats",
                Some(VisibilityRule::new(VisibilityTrigger::TimeRange)),
            );
            this.open_widget_editor(WidgetEditor::Widget("stats".to_owned()), cx);
        });
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
    }

    #[test]
    fn every_special_widget_can_be_arranged_by_parts_or_by_buttons() {
        for (id, layout) in [
            ("media", true),
            ("quicksettings", false),
            ("screenshot", true),
            ("awake", true),
            ("bluetoothbattery", true),
            ("powermode", true),
            ("stopwatch", true),
            ("countdown", true),
            ("focus", true),
            ("filedrop", true),
        ] {
            assert_eq!(supports_chip_layout(id), layout, "layout gating for {id}");
            assert_eq!(supports_button_order(id), !layout, "button gating for {id}");
        }
    }

    #[test]
    fn a_button_group_moves_one_step_and_stops_at_the_ends() {
        use QuickSettingsGroup::{Bluetooth, NightLight, Panel, WiFi};
        let start = QuickSettingsGroup::ALL;
        assert_eq!(
            move_button_group(start, Panel, false),
            [WiFi, Bluetooth, Panel, NightLight]
        );
        assert_eq!(
            move_button_group(start, WiFi, true),
            [Bluetooth, WiFi, NightLight, Panel]
        );
        assert_eq!(move_button_group(start, WiFi, false), start);
        assert_eq!(move_button_group(start, Panel, true), start);
    }

    #[test]
    fn glass_opacity_alpha_round_trips_all_percents() {
        assert_eq!(glass_opacity_to_alpha(0), 0);
        assert_eq!(glass_opacity_to_alpha(100), 255);
        assert_eq!(glass_alpha_to_opacity(0), 0);
        assert_eq!(glass_alpha_to_opacity(255), 100);
        for percent in 0..=100u8 {
            let alpha = glass_opacity_to_alpha(percent);
            assert_eq!(
                glass_alpha_to_opacity(alpha),
                percent,
                "round trip failed for {percent}% (alpha={alpha})"
            );
        }
    }

    #[gpui::test]
    fn widget_glass_brush_picker_loads_applies_cancels_guards_and_resets(
        cx: &mut gpui::TestAppContext,
    ) {
        let _window_guard = crate::window_chrome::settings_view_test_guard();
        let initial_stats_glass = WidgetGlass::new("#12AB34", 42).expect("valid stats glass");
        let initial_media_glass = WidgetGlass::new("#F59E0B", 80).expect("valid media glass");
        let mut settings = DockSettings::default();
        settings.set_widget_glass("stats", Some(initial_stats_glass.clone()));
        settings.set_widget_glass("media", Some(initial_media_glass.clone()));

        let (view, cx) = cx.add_window_view(|window, cx| {
            SettingsView::new_with_recovery(
                settings,
                None,
                gpui::size(px(1180.0), px(860.0)),
                window,
                cx,
            )
        });
        cx.run_until_parked();

        // Without an open widget editor, the WidgetGlass target must not open the picker.
        view.update(cx, |this, cx| {
            this.open_brush_picker(BrushPickerTarget::WidgetGlass, cx);
            assert!(!this.brush_picker_open);
        });

        // Opening the picker for a widget with glass loads its color and mapped opacity.
        view.update(cx, |this, cx| {
            // Any other page closes the widget editor when it is rendered.
            this.page = crate::SettingsPage::Widgets;
            this.open_widget_editor(WidgetEditor::Widget("stats".to_owned()), cx);
            this.open_brush_picker(BrushPickerTarget::WidgetGlass, cx);
            assert!(this.brush_picker_open);
            assert!(this.brush_picker_target == BrushPickerTarget::WidgetGlass);
            assert!(this.brush_mode == BrushMode::Solid);
            let active = this.brush_active_color();
            assert_eq!((active.r, active.g, active.b), (0x12, 0xAB, 0x34));
            assert_eq!(active.a, glass_opacity_to_alpha(42));
        });
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();

        // Closing without applying leaves settings unchanged.
        cx.update(|window, app| {
            view.update(app, |this, cx| {
                this.set_brush_hsv(Hsv::from(TokenRgba::from_rgb(0x44, 0xCC, 0x88)), cx);
                this.set_brush_alpha(glass_opacity_to_alpha(15), cx);
                this.close_brush_picker(window, cx);
                assert!(!this.brush_picker_open);
                assert_eq!(
                    this.settings
                        .widget_personal("stats")
                        .and_then(|p| p.glass.as_ref()),
                    Some(&initial_stats_glass)
                );
                assert_eq!(
                    this.settings
                        .widget_personal("media")
                        .and_then(|p| p.glass.as_ref()),
                    Some(&initial_media_glass)
                );
            });
        });

        // Applying stores the picked color and opacity for only the open widget.
        cx.update(|window, app| {
            view.update(app, |this, cx| {
                this.open_brush_picker(BrushPickerTarget::WidgetGlass, cx);
                this.set_brush_hsv(Hsv::from(TokenRgba::from_rgb(0x44, 0xCC, 0x88)), cx);
                this.set_brush_alpha(glass_opacity_to_alpha(63), cx);
                this.apply_brush_picker_selection(window, cx);
                assert!(!this.brush_picker_open);
                assert_eq!(
                    this.settings
                        .widget_personal("stats")
                        .and_then(|p| p.glass.as_ref()),
                    WidgetGlass::new("#44CC88", 63).as_ref()
                );
                assert_eq!(
                    this.settings
                        .widget_personal("media")
                        .and_then(|p| p.glass.as_ref()),
                    Some(&initial_media_glass)
                );
            });
        });

        // Opacity 0 is allowed when applied through the picker.
        cx.update(|window, app| {
            view.update(app, |this, cx| {
                this.open_brush_picker(BrushPickerTarget::WidgetGlass, cx);
                this.set_brush_alpha(0, cx);
                this.apply_brush_picker_selection(window, cx);
                assert!(!this.brush_picker_open);
                assert_eq!(
                    this.settings
                        .widget_personal("stats")
                        .and_then(|p| p.glass.as_ref()),
                    WidgetGlass::new("#44CC88", 0).as_ref()
                );
            });
        });

        // Reset removes only the open widget's glass and closes the picker.
        cx.update(|window, app| {
            view.update(app, |this, cx| {
                this.open_brush_picker(BrushPickerTarget::WidgetGlass, cx);
                this.reset_widget_glass_color(window, cx);
                assert!(!this.brush_picker_open);
                assert!(
                    this.settings
                        .widget_personal("stats")
                        .and_then(|p| p.glass.as_ref())
                        .is_none()
                );
                assert_eq!(
                    this.settings
                        .widget_personal("media")
                        .and_then(|p| p.glass.as_ref()),
                    Some(&initial_media_glass)
                );
            });
        });
    }
}
