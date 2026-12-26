//! Accessible appearance preview-card pickers and customization rows for
//! System Resources (`stats`) and Storage (`storage`) widgets.
//!
//! Mirrors the Wireless Battery appearance picker pattern: inset miniature
//! Direct2D chip previews inside a `RadioGroup` with full keyboard navigation.

use crate::*;
use opentaskbar_core::settings::{
    StorageAppearance, StorageCapacityUnit, StorageMetric, SystemStatsAppearance, TemperatureUnit,
};
use plainui::accessibility::{
    AccessibilityInfo, SemanticRole, wrap_accessible, wrap_accessible_with_actions,
};
use plainui::semantic_actions::{ActionError, SemanticAction};
use std::rc::Rc;

use super::preview::ResourcePreviewOverride;

impl SettingsView {
    /// Builds the full settings drawer rows for the System Resources (`stats`) widget.
    pub(super) fn stats_drawer_rows(&self, t: &UiTheme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let meter_sw = |id: &'static str, mask: u32, cx: &mut Context<Self>| -> AnyElement {
            self.bool_switch(
                id,
                t,
                BoolSwitchBinding::Custom {
                    checked: self.settings.stats_meters & mask != 0,
                    on_toggle: Rc::new(move |this, _win, cx| {
                        this.settings.stats_meters ^= mask;
                        this.auto_save(cx);
                    }),
                },
                cx,
            )
            .into_any_element()
        };

        let active_unit = self.settings.effective_stats_temperature_unit();
        vec![
            self.stats_appearance_picker(t, cx),
            self.setting_row(
                Some("Cpu"),
                t,
                Some("\u{E950}"),
                loc::t("Cpu"),
                None,
                meter_sw("sw-meter-cpu", 1, cx),
                SettingRowLayout::Inline,
            ),
            self.setting_row(
                Some("Memory"),
                t,
                Some("\u{E964}"),
                loc::t("Memory"),
                None,
                meter_sw("sw-meter-mem", 2, cx),
                SettingRowLayout::Inline,
            ),
            self.setting_row(
                Some("Gpu"),
                t,
                Some("\u{E7F4}"),
                loc::t("Gpu"),
                None,
                meter_sw("sw-meter-gpu", 16, cx),
                SettingRowLayout::Inline,
            ),
            self.setting_row(
                Some("GpuTemperature"),
                t,
                Some("\u{E9CA}"),
                loc::t("GpuTemperature"),
                Some(loc::t("StatsAvailabilityNote").into()),
                meter_sw("sw-meter-gputemp", 32, cx),
                SettingRowLayout::Inline,
            ),
            self.setting_row(
                Some("StatsTempUnit"),
                t,
                Some("\u{E9CA}"),
                loc::t("StatsTempUnit"),
                Some(loc::t("StatsTempUnitDesc").into()),
                self.enum_dropdown(
                    "stats-temp-unit",
                    t,
                    vec![
                        (loc::t("StatsTempUnitCelsius"), TemperatureUnit::Celsius),
                        (
                            loc::t("StatsTempUnitFahrenheit"),
                            TemperatureUnit::Fahrenheit,
                        ),
                    ],
                    if active_unit == TemperatureUnit::Fahrenheit {
                        TemperatureUnit::Fahrenheit
                    } else {
                        TemperatureUnit::Celsius
                    },
                    |this, unit, cx| {
                        this.settings.stats_temperature_unit = Some(unit);
                        this.auto_save(cx);
                    },
                    cx,
                ),
                SettingRowLayout::Inline,
            ),
            self.setting_row(
                Some("StatsAlertColors"),
                t,
                Some("\u{E7BA}"),
                loc::t("StatsAlertColors"),
                Some(loc::t("StatsAlertColorsDesc").into()),
                self.bool_switch(
                    "sw-stats-alert-colors",
                    t,
                    BoolSwitchBinding::Field {
                        checked: self.settings.stats_alert_colors,
                        field: |s| &mut s.stats_alert_colors,
                    },
                    cx,
                ),
                SettingRowLayout::Inline,
            ),
        ]
    }

    /// Builds the full settings drawer rows for the Storage (`storage`) widget.
    pub(super) fn storage_drawer_rows(
        &self,
        t: &UiTheme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut drive_options: Vec<(String, Option<char>)> =
            vec![(loc::t("StorageDriveAll").to_owned(), None)];
        {
            let snapshot = self.widget_runtime.poll_snapshot();
            let detected = snapshot.fixed_drives();
            if detected.is_empty() {
                drive_options.push(("C:".to_owned(), Some('C')));
            } else {
                for drive in detected {
                    let letter = drive.letter.to_ascii_uppercase();
                    let label = format!(
                        "{letter}: ({})",
                        widgets::format_storage_value(
                            drive.total_gb,
                            drive.total_gb,
                            StorageCapacityUnit::Auto
                        )
                    );
                    drive_options.push((label, Some(letter)));
                }
            }
            drop(snapshot);
        }
        let active_drive = self.settings.normalized_storage_drive_filter();
        if let Some(letter) = active_drive
            && !drive_options.iter().any(|(_, v)| *v == Some(letter))
        {
            drive_options.push((format!("{letter}:"), Some(letter)));
        }

        let metric_options = StorageMetric::ALL
            .into_iter()
            .map(|m| (loc::t(m.label_key()), m))
            .collect();
        let unit_options = StorageCapacityUnit::ALL
            .into_iter()
            .map(|u| (loc::t(u.label_key()), u))
            .collect();

        vec![
            self.storage_appearance_picker(t, cx),
            self.setting_row(
                Some("StorageCompactMode"),
                t,
                Some("\u{EDA2}"),
                loc::t("StorageCompactMode"),
                None,
                self.bool_switch(
                    "sw-storage-compact",
                    t,
                    BoolSwitchBinding::Extra {
                        key: "StorageCompactMode".into(),
                        default: false,
                    },
                    cx,
                ),
                SettingRowLayout::Inline,
            ),
            self.setting_row(
                Some("StorageDriveSelect"),
                t,
                Some("\u{EDA2}"),
                loc::t("StorageDriveSelect"),
                Some(loc::t("StorageDriveSelectDesc").into()),
                self.enum_dropdown(
                    "storage-drive-filter",
                    t,
                    drive_options,
                    active_drive,
                    |this, next, cx| {
                        this.settings.storage_drive_filter =
                            next.map_or_else(String::new, |c| c.to_string());
                        this.auto_save(cx);
                    },
                    cx,
                ),
                SettingRowLayout::Inline,
            ),
            self.setting_row(
                Some("StorageMetricLabel"),
                t,
                Some("\u{E9D2}"),
                loc::t("StorageMetricLabel"),
                Some(loc::t("StorageMetricDesc").into()),
                self.enum_dropdown(
                    "storage-metric",
                    t,
                    metric_options,
                    self.settings.storage_metric.resolved(),
                    |this, next, cx| {
                        this.settings.storage_metric = next;
                        this.auto_save(cx);
                    },
                    cx,
                ),
                SettingRowLayout::Inline,
            ),
            self.setting_row(
                Some("StorageUnitLabel"),
                t,
                Some("\u{E8FD}"),
                loc::t("StorageUnitLabel"),
                Some(loc::t("StorageUnitDesc").into()),
                self.enum_dropdown(
                    "storage-unit",
                    t,
                    unit_options,
                    self.settings.storage_capacity_unit.resolved(),
                    |this, next, cx| {
                        this.settings.storage_capacity_unit = next;
                        this.auto_save(cx);
                    },
                    cx,
                ),
                SettingRowLayout::Inline,
            ),
            self.setting_row(
                Some("StorageAlertColors"),
                t,
                Some("\u{E7BA}"),
                loc::t("StorageAlertColors"),
                Some(loc::t("StorageAlertColorsDesc").into()),
                self.bool_switch(
                    "sw-storage-alert-colors",
                    t,
                    BoolSwitchBinding::Field {
                        checked: self.settings.storage_alert_colors,
                        field: |s| &mut s.storage_alert_colors,
                    },
                    cx,
                ),
                SettingRowLayout::Inline,
            ),
        ]
    }

    fn stats_appearance_picker(&self, t: &UiTheme, cx: &mut Context<Self>) -> AnyElement {
        let active = self.settings.stats_appearance.resolved();
        let options = SystemStatsAppearance::ALL
            .into_iter()
            .map(|choice| {
                (
                    choice,
                    choice.label_key(),
                    loc::t(choice.label_key()).to_owned(),
                    loc::t(choice.desc_key()).to_owned(),
                    ResourcePreviewOverride::Stats(choice),
                )
            })
            .collect();
        self.render_resource_appearance_grid(
            t,
            cx,
            "stats",
            loc::t("StatsAppearanceLabel").to_owned(),
            active,
            options,
            |this, next| {
                if this.settings.stats_appearance != next {
                    this.settings.stats_appearance = next;
                    true
                } else {
                    false
                }
            },
        )
    }

    fn storage_appearance_picker(&self, t: &UiTheme, cx: &mut Context<Self>) -> AnyElement {
        let active = self.settings.storage_appearance.resolved();
        let options = StorageAppearance::ALL
            .into_iter()
            .map(|choice| {
                (
                    choice,
                    choice.label_key(),
                    loc::t(choice.label_key()).to_owned(),
                    loc::t(choice.desc_key()).to_owned(),
                    ResourcePreviewOverride::Storage(choice),
                )
            })
            .collect();
        self.render_resource_appearance_grid(
            t,
            cx,
            "storage",
            loc::t("StorageAppearanceLabel").to_owned(),
            active,
            options,
            |this, next| {
                if this.settings.storage_appearance != next {
                    this.settings.storage_appearance = next;
                    true
                } else {
                    false
                }
            },
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn render_resource_appearance_grid<T: Copy + PartialEq + 'static>(
        &self,
        t: &UiTheme,
        cx: &mut Context<Self>,
        widget_id: &'static str,
        title: String,
        active: T,
        options: Vec<(T, &'static str, String, String, ResourcePreviewOverride)>,
        apply: fn(&mut Self, T) -> bool,
    ) -> AnyElement {
        let count = options.len();
        let handles: Vec<_> = options
            .iter()
            .map(|(choice, key, _, _, _)| {
                self.switch_focus_handle(&(*key).into(), cx)
                    .tab_index(0)
                    .tab_stop(active == *choice)
            })
            .collect();
        let targets: Vec<_> = options.iter().map(|(choice, _, _, _, _)| *choice).collect();
        let focus_targets = handles.clone();
        let select = Rc::new(cx.listener(move |this, index: &usize, window, cx| {
            focus_targets[*index].focus(window, cx);
            if apply(this, targets[*index]) {
                this.auto_save(cx);
                cx.notify();
            }
        }));

        let build_card = |index: usize| -> AnyElement {
            let (choice, key, card_title, description, preview_override) = &options[index];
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
                        .child(card_title.clone()),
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
                .h(px(40.))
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
                        .child(self.render_resource_chip_preview(
                            widget_id,
                            key,
                            *preview_override,
                        )),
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
                    "up" => {
                        if index == 0 {
                            if count > 1 && (count - 1).is_multiple_of(2) {
                                count - 2
                            } else {
                                count.saturating_sub(1)
                            }
                        } else {
                            index.saturating_sub(2)
                        }
                    }
                    "down" => {
                        if index == 0 {
                            1.min(count.saturating_sub(1))
                        } else if index + 2 < count {
                            index + 2
                        } else {
                            0
                        }
                    }
                    "home" => 0,
                    "end" => count.saturating_sub(1),
                    _ => return,
                };
                key_select(&next, win, app);
                app.stop_propagation();
            });
            let mut info = AccessibilityInfo::for_role(SemanticRole::RadioButton);
            info.name = Some(card_title.clone().into());
            info.description = Some(description.clone().into());
            info.checked = Some(selected);
            info.selected = Some(selected);
            wrap_accessible_with_actions(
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
            )
        };

        // Row 0: Original (full-width default card); remaining options flow in pairs.
        let mut grid = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(7.))
            .child(div().w_full().flex().child(build_card(0)));
        for row_index in 0..count.saturating_sub(1).div_ceil(2) {
            let left = 1 + row_index * 2;
            let mut row = div().w_full().flex().gap(px(7.)).child(build_card(left));
            if left + 1 < count {
                row = row.child(build_card(left + 1));
            }
            grid = grid.child(row);
        }

        let mut info = AccessibilityInfo::for_role(SemanticRole::RadioGroup);
        info.name = Some(title.clone().into());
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
}
