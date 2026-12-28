//! OpenCode usage widget settings drawer: accessible 2x3 visual appearance cards,
//! priority period, high-quota warning threshold, reset-time toggle, and compact mode.

use std::rc::Rc;

use opentaskbar_core::settings::{
    OPENCODE_WARNING_THRESHOLDS, OpenCodeAppearance, OpenCodeFocusPeriod,
};
use plainui::accessibility::{
    AccessibilityInfo, SemanticRole, wrap_accessible, wrap_accessible_with_actions,
};
use plainui::semantic_actions::{ActionError, SemanticAction};

use crate::*;

impl SettingsView {
    /// Renders the 2x3 visual appearance card radio group following the Wireless Battery
    /// appearance picker pattern (accessible radio group, roving tabindex, keyboard arrow
    /// navigation, inset miniature D2D preview well).
    fn render_opencode_appearance_picker(&self, t: &UiTheme, cx: &mut Context<Self>) -> AnyElement {
        let options = [
            (
                OpenCodeAppearance::Bars,
                "OpenCodeAppearanceBars",
                loc::t("OpenCodeAppearanceBars"),
                loc::t("OpenCodeAppearanceBarsDesc"),
            ),
            (
                OpenCodeAppearance::Focus,
                "OpenCodeAppearanceFocus",
                loc::t("OpenCodeAppearanceFocus"),
                loc::t("OpenCodeAppearanceFocusDesc"),
            ),
            (
                OpenCodeAppearance::Rings,
                "OpenCodeAppearanceRings",
                loc::t("OpenCodeAppearanceRings"),
                loc::t("OpenCodeAppearanceRingsDesc"),
            ),
            (
                OpenCodeAppearance::Columns,
                "OpenCodeAppearanceColumns",
                loc::t("OpenCodeAppearanceColumns"),
                loc::t("OpenCodeAppearanceColumnsDesc"),
            ),
            (
                OpenCodeAppearance::Reset,
                "OpenCodeAppearanceReset",
                loc::t("OpenCodeAppearanceReset"),
                loc::t("OpenCodeAppearanceResetDesc"),
            ),
        ];
        let active = self.settings.opencode_appearance.resolved();
        let handles = options.each_ref().map(|(choice, key, _, _)| {
            self.switch_focus_handle(&(*key).into(), cx)
                .tab_index(0)
                .tab_stop(active == *choice)
        });
        let targets = options.each_ref().map(|(choice, _, _, _)| *choice);
        let focus_targets = handles.clone();
        let select = Rc::new(cx.listener(move |this, index: &usize, window, cx| {
            let Some(&next) = targets.get(*index) else {
                return;
            };
            focus_targets[*index].focus(window, cx);
            if this.settings.opencode_appearance != next {
                this.settings.opencode_appearance = next;
                this.auto_save(cx);
                cx.notify();
            }
        }));
        let count = options.len();
        let mut grid = div().w_full().flex().flex_col().gap(px(7.));
        for (row_index, chunk) in options.chunks(2).enumerate() {
            let mut row = div().w_full().flex().gap(px(7.));
            for (column, (choice, key, title, description)) in chunk.iter().enumerate() {
                let index = row_index * 2 + column;
                let selected = active == *choice;
                let focus = handles[index].clone();
                let click = select.clone();
                let key_select = select.clone();
                let invoke = select.clone();
                let hover = style_card_hover(t);
                let accent = t.accent;
                let border = t.line_strong;
                let selected_hover = t.accent_hover;
                let indicator = div()
                    .size(px(15.))
                    .flex_shrink_0()
                    .rounded_full()
                    .border_1()
                    .border_color(rgba(if selected { accent } else { t.switch_off }))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(selected, |dot| {
                        dot.bg(rgba(accent))
                            .child(icon_glyph("\u{E73E}", 11., t.accent_fg))
                    });
                let labels = div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_size(px(fonts::scaled_size(12.0)))
                            .line_height(px(fonts::scaled_size(15.0)))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgba(t.text_primary))
                            .child(*title),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_size(px(fonts::scaled_size(11.0)))
                            .line_height(px(fonts::scaled_size(14.0)))
                            .text_color(rgba(t.text_secondary))
                            .child(*description),
                    );
                let preview = div()
                    .w_full()
                    .h(px(super::preview::appearance_preview_box_height(
                        &self.settings,
                        super::preview::OPENCODE_CHIP_FIT,
                    )))
                    .flex_shrink_0()
                    .rounded(px(7.))
                    .bg(rgba(t.canvas_bg))
                    .border_1()
                    .border_color(rgba(t.separator))
                    .flex()
                    .items_center()
                    .justify_center()
                    .overflow_hidden()
                    .child(
                        div()
                            .max_w_full()
                            .max_h_full()
                            .min_w_0()
                            .rounded(px(7.))
                            .bg(rgba(t.surface_muted))
                            .overflow_hidden()
                            .child(self.render_opencode_appearance_preview(key, *choice)),
                    );
                let frame = apply_focus_ring(
                    div()
                        .id(*key)
                        .track_focus(&focus)
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .px(px(8.))
                        .py(px(7.))
                        .rounded(px(9.))
                        .border_1()
                        .border_color(rgba(if selected { accent } else { t.border }))
                        .bg(rgba(if selected {
                            t.accent_soft
                        } else {
                            t.surface_muted
                        }))
                        .cursor_pointer()
                        .hover(move |style| {
                            if selected {
                                style.border_color(rgba(selected_hover))
                            } else {
                                style.bg(rgba(hover)).border_color(rgba(border))
                            }
                        }),
                    t,
                    FocusPolicy::FocusVisible,
                )
                .child(preview)
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(labels)
                        .child(indicator),
                )
                .on_click(move |_, win, app| click(&index, win, app))
                .on_key_down(move |event: &gpui::KeyDownEvent, win, app| {
                    let modifiers = &event.keystroke.modifiers;
                    if modifiers.control
                        || modifiers.alt
                        || modifiers.platform
                        || modifiers.function
                        || modifiers.shift
                    {
                        return;
                    }
                    let next = match event.keystroke.key.as_str() {
                        "space" | "enter" => index,
                        "left" => (index + count - 1) % count,
                        "right" => (index + 1) % count,
                        "up" => (index + count - 2.min(count)) % count,
                        "down" => (index + 2) % count,
                        "home" => 0,
                        "end" => count.saturating_sub(1),
                        _ => return,
                    };
                    key_select(&next, win, app);
                    app.stop_propagation();
                });
                let mut info = AccessibilityInfo::for_role(SemanticRole::RadioButton);
                info.name = Some((*title).into());
                info.description = Some((*description).into());
                info.checked = Some(selected);
                info.selected = Some(selected);
                row = row.child(wrap_accessible_with_actions(
                    frame.into_any_element(),
                    info,
                    Some(focus),
                    Rc::new(move |action, _, win, app| match action {
                        SemanticAction::Select
                        | SemanticAction::AddToSelection
                        | SemanticAction::Invoke => {
                            invoke(&index, win, app);
                            Ok(())
                        }
                        _ => Err(ActionError::Unsupported),
                    }),
                ));
            }
            grid = grid.child(row);
        }
        let title = loc::t("OpenCodeAppearance");
        let mut info = AccessibilityInfo::for_role(SemanticRole::RadioGroup);
        info.name = Some(title.into());
        info.selection_required = true;
        let group = wrap_accessible(grid.into_any_element(), info, None);
        div()
            .w_full()
            .flex_shrink_0()
            .border_t_1()
            .border_b_1()
            .border_color(rgba(t.separator))
            .child(self.setting_row(
                None,
                t,
                Some("\u{E790}"),
                title,
                None,
                group,
                SettingRowLayout::Stack,
            ))
            .into_any_element()
    }

    /// Dedicated widget settings drawer for `aiusage_opencode`.
    pub(crate) fn render_opencode_drawer(
        &self,
        t: &UiTheme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows = vec![
            self.render_ai_account_status_row("aiusage_opencode", t, cx),
            self.render_opencode_appearance_picker(t, cx),
        ];

        let active_focus = widgets::opencode::opencode_effective_focus_period(&self.settings);
        let focus_dropdown = self.enum_dropdown(
            "opencode-focus-period",
            t,
            OpenCodeFocusPeriod::ALL
                .into_iter()
                .map(|period| (loc::t(period.label_key()), period))
                .collect(),
            active_focus,
            |this, period, cx| {
                // Drops legacy OpenCode ring overrides and keeps "closest to limit"
                // selectable even when the global AI ring pins Session/Weekly.
                widgets::opencode::apply_opencode_focus_period(&mut this.settings, period);
                this.auto_save(cx);
            },
            cx,
        );
        rows.push(
            self.setting_row(
                None,
                t,
                Some("\u{E99A}"),
                loc::t("OpenCodeFocusPeriod"),
                Some(loc::t("OpenCodeFocusPeriodDesc").into()),
                focus_dropdown,
                SettingRowLayout::Inline,
            )
            .into_any_element(),
        );

        let current_threshold = widgets::opencode::opencode_warning_threshold(&self.settings);
        let threshold_dropdown = self.enum_dropdown(
            "opencode-warning-threshold",
            t,
            OPENCODE_WARNING_THRESHOLDS
                .into_iter()
                .map(|pct| (widgets::format_percent(u32::from(pct)), pct))
                .collect(),
            current_threshold,
            |this, threshold, cx| {
                this.settings.opencode_warning_threshold = threshold;
                this.auto_save(cx);
            },
            cx,
        );
        rows.push(
            self.setting_row(
                None,
                t,
                Some("\u{E7BA}"),
                loc::t("OpenCodeWarningThreshold"),
                Some(loc::t("OpenCodeWarningThresholdDesc").into()),
                threshold_dropdown,
                SettingRowLayout::Inline,
            )
            .into_any_element(),
        );

        rows.push(
            self.setting_row(
                None,
                t,
                Some("\u{E72C}"),
                loc::t("OpenCodeShowReset"),
                Some(loc::t("OpenCodeShowResetDesc").into()),
                self.bool_switch(
                    "sw-opencode-show-reset",
                    t,
                    BoolSwitchBinding::Field {
                        checked: self.settings.opencode_show_reset,
                        field: |s| &mut s.opencode_show_reset,
                    },
                    cx,
                ),
                SettingRowLayout::Inline,
            )
            .into_any_element(),
        );

        rows.push(
            self.setting_row(
                None,
                t,
                Some("\u{E73F}"),
                loc::t("OpenCodeCompactMode"),
                Some(loc::t("OpenCodeCompactModeDesc").into()),
                self.bool_switch(
                    "sw-opencode-compact",
                    t,
                    BoolSwitchBinding::Field {
                        checked: self.settings.opencode_compact,
                        field: |s| &mut s.opencode_compact,
                    },
                    cx,
                ),
                SettingRowLayout::Inline,
            )
            .into_any_element(),
        );

        rows
    }
}
