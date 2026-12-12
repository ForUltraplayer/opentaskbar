use crate::ui::settings::*;
use crate::widgets::telemetry::{self, CALENDAR_ICS_URL_SECRET_KEY, CalendarSourceKind};

/// Focus/input map key for the Calendar `.ics` URL or local file path text field.
pub(crate) const CALENDAR_SOURCE_INPUT_KEY: &str = "calendar_ics_source";

impl SettingsView {
    pub(crate) fn render_calendar_drawer(
        &self,
        t: &UiTheme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        if self.page != SettingsPage::AiAccounts {
            let mut rows =
                vec![self.account_link_row("calendar", loc::t("CalendarSourceLabel"), t, cx)];
            rows.push(self.render_calendar_all_day_row(t, cx));
            return rows;
        }
        let key = CALENDAR_SOURCE_INPUT_KEY;
        let draft = self
            .text_field_ref(ActiveTextField::WidgetInput(key))
            .0
            .trim()
            .to_owned();
        let has_draft = !draft.is_empty();
        let valid = telemetry::is_valid_calendar_source(&draft);
        let has_url_secret = telemetry::has_dpapi_secret(CALENDAR_ICS_URL_SECRET_KEY);
        let has_local_path = !self.settings.calendar_ics_path.trim().is_empty();
        let can_clear = has_draft || has_url_secret || has_local_path;

        let placeholder = if has_url_secret {
            loc::t("CalendarUrlSaved")
        } else if has_local_path {
            self.settings.calendar_ics_path.clone()
        } else {
            loc::t("CalendarSourcePlaceholder")
        };

        let description = loc::t(if has_draft && !valid {
            "CalendarInvalidSourceHelp"
        } else {
            "CalendarSourceHelp"
        });

        let controls = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(px(6.0))
            .child(self.render_widget_text_field(key, placeholder, false, t, window, cx))
            .child(button_with_state(
                SharedString::from("calendar-source-save"),
                t,
                loc::t("AiUsageApiKeySave"),
                ButtonVariant::Primary,
                has_draft && valid,
                cx.listener(|this, _, _, cx| {
                    let raw = this
                        .text_field_ref(ActiveTextField::WidgetInput(CALENDAR_SOURCE_INPUT_KEY))
                        .0
                        .trim()
                        .to_owned();
                    this.save_calendar_source(&raw, cx);
                }),
            ))
            .child(button_with_state(
                SharedString::from("calendar-source-clear"),
                t,
                loc::t("AiUsageApiKeyClear"),
                ButtonVariant::DangerSubtle,
                can_clear,
                cx.listener(|this, _, _, cx| {
                    this.save_calendar_source("", cx);
                }),
            ));

        let source_row = self.setting_row(
            Some("calendar_ics_source"),
            t,
            Some("\u{E787}"),
            loc::t("CalendarSourceLabel"),
            Some(description.into()),
            controls,
            SettingRowLayout::Inline,
        );

        vec![source_row]
    }

    fn render_calendar_all_day_row(&self, t: &UiTheme, cx: &mut Context<Self>) -> AnyElement {
        self.setting_row(
            Some("CalendarShowAllDay"),
            t,
            Some("\u{E8BF}"),
            loc::t("CalendarShowAllDay"),
            None,
            self.bool_switch(
                "sw-cal-allday",
                t,
                BoolSwitchBinding::Field {
                    checked: self.settings.calendar_show_all_day,
                    field: |s| &mut s.calendar_show_all_day,
                },
                cx,
            ),
            SettingRowLayout::Inline,
        )
        .into_any_element()
    }

    fn save_calendar_source(&mut self, value: &str, cx: &mut Context<Self>) {
        if value.is_empty() {
            let _ = telemetry::clear_dpapi_secret(CALENDAR_ICS_URL_SECRET_KEY);
            self.settings.calendar_ics_path.clear();
            self.widget_input_buffers.remove(CALENDAR_SOURCE_INPUT_KEY);
            self.widget_input_selections
                .remove(CALENDAR_SOURCE_INPUT_KEY);
            self.auto_save(cx);
            notify_docks_reload();
            return;
        }
        match telemetry::classify_calendar_source(value) {
            Some(CalendarSourceKind::HttpsUrl(url)) => {
                if !telemetry::save_dpapi_secret(CALENDAR_ICS_URL_SECRET_KEY, &url) {
                    self.save_error = Some(loc::t("ErrorAiUsageApiKey"));
                    cx.notify();
                    return;
                }
                self.settings.calendar_ics_path.clear();
                self.widget_input_buffers.remove(CALENDAR_SOURCE_INPUT_KEY);
                self.widget_input_selections
                    .remove(CALENDAR_SOURCE_INPUT_KEY);
                self.auto_save(cx);
                notify_docks_reload();
            }
            Some(CalendarSourceKind::LocalFile(path)) => {
                let _ = telemetry::clear_dpapi_secret(CALENDAR_ICS_URL_SECRET_KEY);
                self.settings.calendar_ics_path = path.to_string_lossy().into_owned();
                self.widget_input_buffers.remove(CALENDAR_SOURCE_INPUT_KEY);
                self.widget_input_selections
                    .remove(CALENDAR_SOURCE_INPUT_KEY);
                self.auto_save(cx);
                notify_docks_reload();
            }
            None => {
                cx.notify();
            }
        }
    }
}
