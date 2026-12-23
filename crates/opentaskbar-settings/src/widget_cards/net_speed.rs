use crate::*;

impl SettingsView {
    fn net_speed_appearance_picker(&self, t: &UiTheme, cx: &mut Context<Self>) -> AnyElement {
        use opentaskbar_core::settings::NetSpeedAppearance as Look;
        use plainui::accessibility::{
            AccessibilityInfo, SemanticRole, wrap_accessible, wrap_accessible_with_actions,
        };
        use plainui::semantic_actions::{ActionError, SemanticAction};
        use std::rc::Rc;

        let options = [
            (
                Look::Original,
                "NetSpeedAppearanceOriginal",
                loc::t("NetSpeedAppearanceOriginal"),
                loc::t("NetSpeedAppearanceOriginalDesc"),
            ),
            (
                Look::Stacked,
                "NetSpeedAppearanceStacked",
                loc::t("NetSpeedAppearanceStacked"),
                loc::t("NetSpeedAppearanceStackedDesc"),
            ),
            (
                Look::Horizontal,
                "NetSpeedAppearanceHorizontal",
                loc::t("NetSpeedAppearanceHorizontal"),
                loc::t("NetSpeedAppearanceHorizontalDesc"),
            ),
            (
                Look::DirectionBars,
                "NetSpeedAppearanceDirectionBars",
                loc::t("NetSpeedAppearanceDirectionBars"),
                loc::t("NetSpeedAppearanceDirectionBarsDesc"),
            ),
            (
                Look::CompactColumns,
                "NetSpeedAppearanceCompactColumns",
                loc::t("NetSpeedAppearanceCompactColumns"),
                loc::t("NetSpeedAppearanceCompactColumnsDesc"),
            ),
            (
                Look::FilledCapsule,
                "NetSpeedAppearanceFilledCapsule",
                loc::t("NetSpeedAppearanceFilledCapsule"),
                loc::t("NetSpeedAppearanceFilledCapsuleDesc"),
            ),
            (
                Look::SingleFocus,
                "NetSpeedAppearanceSingleFocus",
                loc::t("NetSpeedAppearanceSingleFocus"),
                loc::t("NetSpeedAppearanceSingleFocusDesc"),
            ),
        ];
        let active = self.settings.net_speed_appearance.resolved();
        let handles = options.each_ref().map(|(choice, key, _, _)| {
            self.switch_focus_handle(&(*key).into(), cx)
                .tab_index(0)
                .tab_stop(active == *choice)
        });
        let targets = options.each_ref().map(|(choice, _, _, _)| *choice);
        let focus_targets = handles.clone();
        let select = Rc::new(cx.listener(move |this, index: &usize, window, cx| {
            focus_targets[*index].focus(window, cx);
            let next = targets[*index];
            if this.settings.net_speed_appearance != next {
                this.settings.net_speed_appearance = next;
                this.auto_save(cx);
                cx.notify();
            }
        }));

        let count = options.len();
        let mut grid = div().w_full().flex().flex_col().gap(px(7.));
        for (row_index, pair) in options.chunks(2).enumerate() {
            let mut row = div().w_full().flex().gap(px(7.));
            for (column, (choice, key, title, description)) in pair.iter().enumerate() {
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
                    .h(px(38.))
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
                            .child(self.render_netspeed_appearance_preview(*choice, key)),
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
                        "up" => (index + count - 2) % count,
                        "down" => (index + 2) % count,
                        "home" => 0,
                        "end" => count - 1,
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

        let title = loc::t("NetSpeedAppearance");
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
                Some("NetSpeedAppearance"),
                t,
                Some("\u{E790}"),
                title,
                None,
                group,
                SettingRowLayout::Stack,
            ))
            .into_any_element()
    }

    pub(crate) fn render_netspeed_drawer(
        &self,
        t: &UiTheme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        use opentaskbar_core::settings::NetSpeedUnit;

        let current_unit = self.settings.net_speed_unit.resolved();
        let unit_opts: Vec<DropdownOption> = NetSpeedUnit::ALL
            .into_iter()
            .map(|unit| {
                let entity = cx.entity().downgrade();
                DropdownOption {
                    label: SharedString::from(loc::t(unit.label_key())),
                    flag_path: None,
                    glyph: None,
                    selected: current_unit == unit,
                    on_select: std::rc::Rc::new(move |_win, app| {
                        let _ = entity.update(app, |this, cx| {
                            this.open_dropdown = None;
                            if this.settings.net_speed_unit != unit {
                                this.settings.net_speed_unit = unit;
                                this.auto_save(cx);
                            }
                            cx.notify();
                        });
                    }),
                }
            })
            .collect();

        let current_poll = self.settings.net_speed_poll_interval_seconds() as i32;
        let poll_opts: Vec<DropdownOption> = [1_i32, 2, 3, 5]
            .into_iter()
            .map(|secs| {
                let entity = cx.entity().downgrade();
                DropdownOption {
                    label: SharedString::from(loc::t_fmt(
                        "NetSpeedPollIntervalValue",
                        &[&secs.to_string()],
                    )),
                    flag_path: None,
                    glyph: None,
                    selected: current_poll == secs,
                    on_select: std::rc::Rc::new(move |_win, app| {
                        let _ = entity.update(app, |this, cx| {
                            this.open_dropdown = None;
                            if this.settings.net_speed_poll_seconds != secs {
                                this.settings.net_speed_poll_seconds = secs;
                                this.auto_save(cx);
                            }
                            cx.notify();
                        });
                    }),
                }
            })
            .collect();

        vec![
            self.net_speed_appearance_picker(t, cx),
            self.setting_row(
                Some("NetSpeedUnit"),
                t,
                Some("\u{EC4A}"),
                loc::t("NetSpeedUnit"),
                None,
                self.make_dropdown("dd-netspeed-unit", t, unit_opts, cx),
                SettingRowLayout::Inline,
            ),
            self.setting_row(
                Some("NetSpeedPollSeconds"),
                t,
                Some("\u{E916}"),
                loc::t_fmt("NetSpeedPollIntervalTitle", &[&current_poll.to_string()]),
                None,
                self.make_dropdown("dd-netspeed-poll", t, poll_opts, cx),
                SettingRowLayout::Inline,
            ),
            self.setting_row(
                Some("NetSpeedShowIcon"),
                t,
                Some("\u{E701}"),
                loc::t("NetSpeedShowIcon"),
                None,
                self.bool_switch(
                    "sw-netspeed-show-icon",
                    t,
                    BoolSwitchBinding::Custom {
                        checked: self.settings.net_speed_show_icon,
                        on_toggle: std::rc::Rc::new(|this, _win, cx| {
                            this.settings.net_speed_show_icon = !this.settings.net_speed_show_icon;
                            this.auto_save(cx);
                            cx.notify();
                        }),
                    },
                    cx,
                ),
                SettingRowLayout::Inline,
            ),
            self.setting_row(
                Some("NetSpeedShowDecimals"),
                t,
                Some("\u{E8EF}"),
                loc::t("NetSpeedShowDecimals"),
                None,
                self.bool_switch(
                    "sw-netspeed-show-decimals",
                    t,
                    BoolSwitchBinding::Custom {
                        checked: self.settings.net_speed_show_decimals,
                        on_toggle: std::rc::Rc::new(|this, _win, cx| {
                            this.settings.net_speed_show_decimals =
                                !this.settings.net_speed_show_decimals;
                            this.auto_save(cx);
                            cx.notify();
                        }),
                    },
                    cx,
                ),
                SettingRowLayout::Inline,
            ),
            self.setting_row(
                Some("NetSpeedCompactMode"),
                t,
                Some("\u{E8A9}"),
                loc::t("NetSpeedCompactMode"),
                None,
                self.bool_switch(
                    "sw-netspeed-compact",
                    t,
                    BoolSwitchBinding::Extra {
                        key: "NetSpeedCompactMode".into(),
                        default: false,
                    },
                    cx,
                ),
                SettingRowLayout::Inline,
            ),
            self.setting_row(
                Some("NetSpeedPerAppUsage"),
                t,
                Some("\u{E7FC}"),
                loc::t("NetSpeedPerAppUsage"),
                None,
                self.bool_switch(
                    "sw-netspeed-per-app",
                    t,
                    BoolSwitchBinding::Extra {
                        key: "NetSpeedPerAppUsage".into(),
                        default: false,
                    },
                    cx,
                ),
                SettingRowLayout::Inline,
            ),
        ]
    }
}
