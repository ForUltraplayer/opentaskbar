use std::collections::BTreeSet;

use opentaskbar_core::settings::{
    MAX_WIDGET_GROUP_MEMBERS, MAX_WIDGET_GROUPS, SUPPORTED_WIDGET_IDS, WidgetGroup, WidgetPreset,
    WidgetPresetPreview, custom_widget_slug, is_supported_widget_id, normalized_interval,
    personal_widget_key,
};
use opentaskbar_design::tokens::TypeRole;
use plainui::components::{
    ButtonSize as PlainButtonSize, ButtonStyleOverride, ButtonVariant as PlainButtonVariant,
    IconButton,
};
use plainui::style::Style;

use crate::plainui_theme::rgba_u32_to_hsla;
use crate::*;

const STANDARD_GROUP_INTERVALS: [u32; 7] = [0, 5, 10, 15, 30, 60, 300];
const NAME_SEPARATOR: &str = ", ";
const PREVIEW_PART_SEPARATOR: &str = " · ";

fn preset_id_slug(preset: WidgetPreset) -> &'static str {
    match preset {
        WidgetPreset::Gaming => "gaming",
        WidgetPreset::Work => "work",
        WidgetPreset::Minimal => "minimal",
        WidgetPreset::Streamer => "streamer",
        WidgetPreset::Developer => "developer",
    }
}

fn is_widget_configured_enabled(settings: &DockSettings, id: &str) -> bool {
    let key = personal_widget_key(id);
    if key.eq_ignore_ascii_case("Clock") && settings.show_clock_widget {
        return true;
    }
    if key.eq_ignore_ascii_case("SystemStats") && settings.show_system_stats_widget {
        return true;
    }
    settings
        .enabled_widgets
        .iter()
        .any(|widget| personal_widget_key(widget).eq_ignore_ascii_case(&key))
}

pub(crate) fn join_widget_names(ids: &[String], name_of: impl Fn(&str) -> String) -> String {
    ids.iter()
        .map(|id| name_of(id))
        .collect::<Vec<_>>()
        .join(NAME_SEPARATOR)
}

pub(crate) fn format_preset_preview(
    preview: &WidgetPresetPreview,
    name_of: impl Fn(&str) -> String,
) -> String {
    if preview.is_empty() {
        return loc::t(loc::Key::WidgetPresetNoChange).to_owned();
    }
    let mut parts = Vec::with_capacity(3);
    if !preview.shown.is_empty() {
        let names = join_widget_names(&preview.shown, &name_of);
        parts.push(loc::t(loc::Key::WidgetPresetShows.arg(&names)));
    }
    if !preview.hidden.is_empty() {
        let names = join_widget_names(&preview.hidden, &name_of);
        parts.push(loc::t(loc::Key::WidgetPresetHides.arg(&names)));
    }
    if !preview.restyled.is_empty() {
        let names = join_widget_names(&preview.restyled, &name_of);
        parts.push(loc::t(loc::Key::WidgetPresetRestyles.arg(&names)));
    }
    parts.join(PREVIEW_PART_SEPARATOR)
}

pub(crate) fn available_group_members(settings: &DockSettings) -> Vec<String> {
    let mut result = Vec::new();
    for &id in &SUPPORTED_WIDGET_IDS {
        if matches!(id, "Date" | "ShowDesktop") {
            continue;
        }
        if is_widget_configured_enabled(settings, id) && settings.widget_group_index(id).is_none() {
            result.push(id.to_owned());
        }
    }
    let mut custom_keys = BTreeSet::new();
    for widget in &settings.enabled_widgets {
        let key = personal_widget_key(widget).into_owned();
        if custom_widget_slug(&key).is_some() && settings.widget_group_index(&key).is_none() {
            custom_keys.insert(key);
        }
    }
    result.extend(custom_keys);
    result
}

pub(crate) fn add_widget_group(settings: &mut DockSettings) -> bool {
    if settings.personalization.groups.len() >= MAX_WIDGET_GROUPS {
        return false;
    }
    settings.personalization.groups.push(WidgetGroup::default());
    true
}

pub(crate) fn remove_widget_group(settings: &mut DockSettings, index: usize) -> bool {
    if index >= settings.personalization.groups.len() {
        return false;
    }
    settings.personalization.groups.remove(index);
    true
}

pub(crate) fn add_group_member(
    settings: &mut DockSettings,
    group_index: usize,
    widget_id: &str,
) -> bool {
    let key = personal_widget_key(widget_id).into_owned();
    if !is_supported_widget_id(&key) || settings.widget_group_index(&key).is_some() {
        return false;
    }
    let Some(group) = settings.personalization.groups.get_mut(group_index) else {
        return false;
    };
    if group.members.len() >= MAX_WIDGET_GROUP_MEMBERS {
        return false;
    }
    group.members.push(key);
    true
}

pub(crate) fn remove_group_member(
    settings: &mut DockSettings,
    group_index: usize,
    member_index: usize,
) -> bool {
    let Some(group) = settings.personalization.groups.get_mut(group_index) else {
        return false;
    };
    if member_index >= group.members.len() {
        return false;
    }
    group.members.remove(member_index);
    true
}

pub(crate) fn set_group_interval(
    settings: &mut DockSettings,
    group_index: usize,
    seconds: u32,
) -> bool {
    let Some(group) = settings.personalization.groups.get_mut(group_index) else {
        return false;
    };
    group.interval_seconds = normalized_interval(seconds);
    true
}

pub(crate) fn enabled_member_count(settings: &DockSettings, group: &WidgetGroup) -> usize {
    group
        .members
        .iter()
        .filter(|member| is_widget_configured_enabled(settings, member))
        .count()
}

pub(crate) fn group_interval_choices(current: u32) -> Vec<u32> {
    let current = normalized_interval(current);
    let mut choices = STANDARD_GROUP_INTERVALS.to_vec();
    if !choices.contains(&current) {
        let pos = choices.partition_point(|&value| value < current);
        choices.insert(pos, current);
    }
    choices
}

pub(crate) fn format_interval_label(seconds: u32) -> String {
    let seconds = normalized_interval(seconds);
    if seconds == 0 {
        return loc::t(loc::Key::WidgetGroupManual).to_owned();
    }
    if seconds.is_multiple_of(60) {
        let minutes = (seconds / 60).to_string();
        return loc::t(loc::Key::MinutesShort.arg(&minutes));
    }
    let secs = seconds.to_string();
    loc::t(loc::Key::NetSpeedPollIntervalValue.arg(&secs))
}

impl SettingsView {
    pub(crate) fn render_widget_profile_rows(
        &self,
        t: &UiTheme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        rows.extend(self.render_preset_rows(t, cx));
        rows.extend(self.render_rotating_group_rows(t, cx));
        rows
    }

    fn render_preset_rows(&self, t: &UiTheme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        rows.push(
            self.setting_row(
                Some("WidgetPresetsTitle"),
                t,
                Some("\u{E771}"),
                loc::t(loc::Key::WidgetPresetsTitle),
                Some(loc::t(loc::Key::SettingDescWidgetPresets).into()),
                div(),
                SettingRowLayout::Inline,
            )
            .into_any_element(),
        );

        if let Some(applied) = self.settings.applied_widget_preset() {
            let applied_name = loc::t(applied.text_keys().0);
            let status_text = loc::t(loc::Key::WidgetPresetApplied.arg(applied_name));
            let controls = div()
                .flex()
                .items_center()
                .gap(px(spacing::SM))
                .child(button(
                    "widget-preset-undo",
                    t,
                    loc::t(loc::Key::WirelessBatteryUndo),
                    ButtonVariant::Primary,
                    cx.listener(|this, _, _, cx| {
                        this.open_dropdown = None;
                        if this.settings.undo_widget_preset() {
                            this.auto_save(cx);
                        }
                    }),
                ))
                .child(button(
                    "widget-preset-keep",
                    t,
                    loc::t(loc::Key::WidgetPresetKeep),
                    ButtonVariant::Secondary,
                    cx.listener(|this, _, _, cx| {
                        this.open_dropdown = None;
                        this.settings.keep_widget_preset();
                        this.auto_save(cx);
                    }),
                ));
            rows.push(
                self.setting_row(
                    None,
                    t,
                    Some("\u{E73E}"),
                    applied_name,
                    Some(status_text.into()),
                    controls,
                    SettingRowLayout::Inline,
                )
                .into_any_element(),
            );
        }

        for preset in WidgetPreset::ALL {
            let (name_key, desc_key) = preset.text_keys();
            let preview = self.settings.preview_widget_preset(preset);
            let can_apply = !preview.is_empty();
            let summary = format_preset_preview(&preview, widgets::widget_name);
            let description = format!("{}\n{}", loc::t(desc_key), summary);
            let apply_id = format!("widget-preset-apply-{}", preset_id_slug(preset));
            let apply_btn = button_with_state(
                SharedString::from(apply_id),
                t,
                loc::t(loc::Key::Apply),
                ButtonVariant::Secondary,
                can_apply,
                cx.listener(move |this, _, _, cx| {
                    this.open_dropdown = None;
                    this.settings.apply_widget_preset(preset);
                    this.auto_save(cx);
                }),
            );
            rows.push(
                self.setting_row(
                    None,
                    t,
                    None,
                    loc::t(name_key),
                    Some(description.into()),
                    apply_btn,
                    SettingRowLayout::Inline,
                )
                .into_any_element(),
            );
        }

        rows
    }

    fn render_rotating_group_rows(&self, t: &UiTheme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        let can_add_group = self.settings.personalization.groups.len() < MAX_WIDGET_GROUPS;
        let add_group_btn = button_with_state(
            "widget-group-add",
            t,
            loc::t(loc::Key::WidgetGroupAdd),
            ButtonVariant::Secondary,
            can_add_group,
            cx.listener(|this, _, _, cx| {
                this.open_dropdown = None;
                if add_widget_group(&mut this.settings) {
                    this.auto_save(cx);
                }
            }),
        );
        rows.push(
            self.setting_row(
                Some("WidgetGroupsTitle"),
                t,
                Some("\u{E8AB}"),
                loc::t(loc::Key::WidgetGroupsTitle),
                Some(loc::t(loc::Key::SettingDescWidgetGroups).into()),
                add_group_btn,
                SettingRowLayout::Inline,
            )
            .into_any_element(),
        );

        let available = available_group_members(&self.settings);

        for (group_index, group) in self.settings.personalization.groups.iter().enumerate() {
            let group_number = (group_index + 1).to_string();
            let title = loc::t(loc::Key::WidgetGroupName.arg(&group_number));
            let remove_group_btn = IconButton::new(
                SharedString::from(format!("widget-group-remove-{group_index}")),
                icon_glyph("\u{E711}", 12.0, t.text_secondary),
            )
            .variant(PlainButtonVariant::Ghost)
            .size(PlainButtonSize::Sm)
            .style_override(ButtonStyleOverride {
                hover_background: Some(rgba_u32_to_hsla(t.surface_hover)),
                ..ButtonStyleOverride::default()
            })
            .style(Style::new().rounded(6.0))
            .accessible_label(loc::t(loc::Key::WidgetGroupRemove))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open_dropdown = None;
                if remove_widget_group(&mut this.settings, group_index) {
                    this.auto_save(cx);
                }
            }));

            let mut member_chips = div().flex().flex_wrap().items_center().gap(px(spacing::SM));
            for (member_index, member_id) in group.members.iter().enumerate() {
                let member_name = widgets::widget_name(member_id);
                let remove_label = loc::t(loc::Key::WidgetGroupRemoveMember.arg(&member_name));
                let remove_member_btn = IconButton::new(
                    SharedString::from(format!(
                        "widget-group-remove-member-{group_index}-{member_index}"
                    )),
                    icon_glyph("\u{E711}", 10.0, t.text_secondary),
                )
                .variant(PlainButtonVariant::Ghost)
                .size(PlainButtonSize::Sm)
                .style_override(ButtonStyleOverride {
                    hover_background: Some(rgba_u32_to_hsla(t.surface_hover)),
                    ..ButtonStyleOverride::default()
                })
                .style(Style::new().rounded(4.0))
                .accessible_label(remove_label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.open_dropdown = None;
                    if remove_group_member(&mut this.settings, group_index, member_index) {
                        this.auto_save(cx);
                    }
                }));

                member_chips = member_chips.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(spacing::XS))
                        .px(px(spacing::SM))
                        .py(px(spacing::XS))
                        .rounded(px(6.0))
                        .bg(rgba(t.surface_muted))
                        .border_1()
                        .border_color(rgba(t.border))
                        .child(
                            div()
                                .text_size(px(fonts::scaled_role_size(TypeRole::Metadata)))
                                .text_color(rgba(t.text_primary))
                                .child(member_name),
                        )
                        .child(remove_member_btn),
                );
            }

            let can_add_member =
                group.members.len() < MAX_WIDGET_GROUP_MEMBERS && !available.is_empty();
            let member_options: Vec<DropdownOption> = available
                .iter()
                .map(|widget_id| {
                    let entity = cx.entity().downgrade();
                    let id_to_add = widget_id.clone();
                    DropdownOption {
                        label: SharedString::from(widgets::widget_name(widget_id)),
                        flag_path: None,
                        glyph: None,
                        selected: false,
                        on_select: std::rc::Rc::new(move |_win, app| {
                            let id_to_add = id_to_add.clone();
                            let _ = entity.update(app, |this, cx| {
                                this.open_dropdown = None;
                                if add_group_member(&mut this.settings, group_index, &id_to_add) {
                                    this.auto_save(cx);
                                }
                            });
                        }),
                    }
                })
                .collect();
            let add_member_dropdown = self.make_dropdown_labeled_with_state(
                format!("widget-group-add-member-{group_index}"),
                loc::t(loc::Key::WidgetGroupAddMember),
                t,
                can_add_member,
                member_options,
                cx,
            );

            let current_interval = normalized_interval(group.interval_seconds);
            let interval_options: Vec<DropdownOption> = group_interval_choices(current_interval)
                .into_iter()
                .map(|seconds| {
                    let entity = cx.entity().downgrade();
                    DropdownOption {
                        label: SharedString::from(format_interval_label(seconds)),
                        flag_path: None,
                        glyph: None,
                        selected: current_interval == seconds,
                        on_select: std::rc::Rc::new(move |_win, app| {
                            let _ = entity.update(app, |this, cx| {
                                this.open_dropdown = None;
                                if set_group_interval(&mut this.settings, group_index, seconds) {
                                    this.auto_save(cx);
                                }
                            });
                        }),
                    }
                })
                .collect();
            let interval_dropdown = self.make_dropdown(
                format!("widget-group-interval-{group_index}"),
                t,
                interval_options,
                cx,
            );

            let mut controls = div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(spacing::SM))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(spacing::SM))
                        .child(member_chips)
                        .child(remove_group_btn),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(spacing::SM))
                        .child(add_member_dropdown)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(spacing::XS))
                                .child(
                                    div()
                                        .text_size(px(fonts::scaled_role_size(TypeRole::Metadata)))
                                        .text_color(rgba(t.text_secondary))
                                        .child(loc::t(loc::Key::WidgetGroupInterval)),
                                )
                                .child(interval_dropdown),
                        ),
                );

            if enabled_member_count(&self.settings, group) < 2 {
                controls = controls.child(
                    div()
                        .text_size(px(fonts::scaled_role_size(TypeRole::Metadata)))
                        .text_color(rgba(t.text_secondary))
                        .child(loc::t(loc::Key::WidgetGroupNeedsTwo)),
                );
            }

            rows.push(
                self.setting_row(
                    None,
                    t,
                    None,
                    title,
                    None,
                    controls,
                    SettingRowLayout::Stack,
                )
                .into_any_element(),
            );
        }

        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_crud_respects_limits_and_survives_empty_in_memory() {
        let mut settings = DockSettings::default();
        for _ in 0..MAX_WIDGET_GROUPS {
            assert!(add_widget_group(&mut settings));
        }
        assert!(!add_widget_group(&mut settings));
        assert_eq!(settings.personalization.groups.len(), MAX_WIDGET_GROUPS);
        assert_eq!(
            settings.personalization.groups[0].members,
            Vec::<String>::new()
        );

        assert!(remove_widget_group(&mut settings, 0));
        assert_eq!(settings.personalization.groups.len(), MAX_WIDGET_GROUPS - 1);
        assert!(!remove_widget_group(&mut settings, MAX_WIDGET_GROUPS));
    }

    #[test]
    fn group_members_deduplicate_and_filter_available_widgets() {
        let mut settings = DockSettings::default();
        settings.set_widget_enabled("Clock", true);
        settings.set_widget_enabled("Weather", true);
        settings.set_widget_enabled("Todo", true);
        settings.set_widget_enabled("custom:my_chip", true);

        assert!(add_widget_group(&mut settings));
        assert!(add_group_member(&mut settings, 0, "Clock"));
        assert!(!add_group_member(&mut settings, 0, "Clock"));
        assert!(!add_group_member(&mut settings, 0, "NotARealWidget"));

        let available = available_group_members(&settings);
        assert!(!available.contains(&"Clock".to_owned()));
        assert!(available.contains(&"Weather".to_owned()));
        assert!(available.contains(&"Todo".to_owned()));
        assert!(available.contains(&"custom:my_chip".to_owned()));

        assert_eq!(
            enabled_member_count(&settings, &settings.personalization.groups[0]),
            1
        );
        assert!(add_group_member(&mut settings, 0, "Weather"));
        assert_eq!(
            enabled_member_count(&settings, &settings.personalization.groups[0]),
            2
        );
        assert!(remove_group_member(&mut settings, 0, 0));
        assert_eq!(
            settings.personalization.groups[0].members,
            vec!["Weather".to_owned()]
        );
        assert!(!remove_group_member(&mut settings, 0, 5));
    }

    #[test]
    fn group_interval_choices_and_updates_handle_custom_values() {
        assert_eq!(group_interval_choices(15), vec![0, 5, 10, 15, 30, 60, 300]);
        assert_eq!(
            group_interval_choices(45),
            vec![0, 5, 10, 15, 30, 45, 60, 300]
        );
        assert_eq!(group_interval_choices(2), vec![0, 5, 10, 15, 30, 60, 300]);

        let mut settings = DockSettings::default();
        assert!(add_widget_group(&mut settings));
        assert!(set_group_interval(&mut settings, 0, 0));
        assert_eq!(settings.personalization.groups[0].interval_seconds, 0);
        assert!(set_group_interval(&mut settings, 0, 2));
        assert_eq!(settings.personalization.groups[0].interval_seconds, 5);
        assert!(!set_group_interval(&mut settings, 9, 15));
    }

    #[test]
    fn join_widget_names_uses_separator() {
        let ids = vec!["Clock".to_owned(), "Battery".to_owned()];
        assert_eq!(
            join_widget_names(&ids, |id| format!("[{id}]")),
            "[Clock], [Battery]"
        );
    }
}
