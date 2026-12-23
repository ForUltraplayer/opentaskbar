//! Weather widget appearance preview-card picker and detail-mode selector.
//!
//! Mirrors the accessible two-column radio-card pattern established by the
//! Wireless Battery appearance picker, keeping `drawer.rs` to a minimal hook.

use crate::*;

impl SettingsView {
    pub(super) fn weather_appearance_picker(
        &self,
        t: &UiTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use opentaskbar_core::settings::WeatherAppearance as Look;
        use plainui::accessibility::{
            AccessibilityInfo, SemanticRole, wrap_accessible, wrap_accessible_with_actions,
        };
        use plainui::semantic_actions::{ActionError, SemanticAction};
        use std::rc::Rc;

        let options: Vec<(Look, &'static str, String, String)> = Look::ALL
            .into_iter()
            .map(|choice| {
                let key = choice.label_key();
                (
                    choice,
                    key,
                    loc::t(choice.label_key()).to_owned(),
                    loc::t(choice.desc_key()).to_owned(),
                )
            })
            .collect();
        let count = options.len();
        let active = self.settings.weather_appearance.resolved();
        let handles: Vec<FocusHandle> = options
            .iter()
            .map(|(choice, key, _, _)| {
                self.switch_focus_handle(&(*key).into(), cx)
                    .tab_index(0)
                    .tab_stop(active == *choice)
            })
            .collect();
        let targets: Vec<Look> = options.iter().map(|(choice, _, _, _)| *choice).collect();
        let focus_targets = handles.clone();
        let select = Rc::new(cx.listener(move |this, index: &usize, window, cx| {
            if let Some(handle) = focus_targets.get(*index) {
                handle.focus(window, cx);
            }
            if let Some(&next) = targets.get(*index)
                && this.settings.weather_appearance != next
            {
                this.settings.weather_appearance = next;
                this.auto_save(cx);
                cx.notify();
            }
        }));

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
                            .child(title.clone()),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_size(px(fonts::scaled_size(11.0)))
                            .line_height(px(fonts::scaled_size(14.0)))
                            .text_color(rgba(t.text_secondary))
                            .child(description.clone()),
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
                            .min_w_0()
                            .rounded(px(7.))
                            .bg(rgba(t.surface_muted))
                            .overflow_hidden()
                            .child(self.render_weather_appearance_preview(key, *choice)),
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
                info.name = Some(title.clone().into());
                info.description = Some(description.clone().into());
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
            if pair.len() == 1 {
                row = row.child(div().flex_1().min_w_0());
            }
            grid = grid.child(row);
        }

        let title = loc::t("WeatherAppearance");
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

    pub(super) fn weather_detail_mode_row(
        &self,
        t: &UiTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use opentaskbar_core::settings::WeatherDetailMode;

        let active = self.settings.weather_detail_mode.resolved();
        let detail_opts: Vec<DropdownOption> = WeatherDetailMode::ALL
            .into_iter()
            .map(|mode| {
                let entity = cx.entity().downgrade();
                DropdownOption {
                    label: SharedString::from(loc::t(mode.label_key())),
                    flag_path: None,
                    glyph: None,
                    selected: active == mode,
                    on_select: std::rc::Rc::new(move |_win, app| {
                        let _ = entity.update(app, |this, cx| {
                            this.open_dropdown = None;
                            if this.settings.weather_detail_mode != mode {
                                this.settings.weather_detail_mode = mode;
                                this.auto_save(cx);
                            }
                        });
                    }),
                }
            })
            .collect();

        self.setting_row(
            Some("WeatherDetailMode"),
            t,
            Some("\u{E946}"),
            loc::t("WeatherDetailMode"),
            Some(loc::t("WeatherDetailModeDesc").into()),
            self.make_dropdown("weather-detail-mode", t, detail_opts, cx),
            SettingRowLayout::Inline,
        )
        .into_any_element()
    }
}
