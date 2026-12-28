//! Settings configuration drawer for opt-in Developer analytics widgets
//! (Plausible, DataFast, Dub).
//!
//! API keys are masked in the input field, encrypted exclusively through Windows DPAPI
//! (`save_dpapi_secret` / `clear_dpapi_secret`), and cleared from memory immediately on save.
//! Plausible's non-secret `plausible_site_id` (domain) is stored in `settings.json`.

use crate::components::{badge, button, button_with_state};
use crate::*;

impl SettingsView {
    pub(crate) fn render_analytics_provider_drawer(
        &self,
        wid: &'static str,
        t: &UiTheme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(meta) = widgets::telemetry::analytics_provider_meta(wid) else {
            return Vec::new();
        };
        if self.page != SettingsPage::AiAccounts {
            return vec![self.account_link_row(wid, meta.name.to_owned(), t, cx)];
        }
        let mut rows: Vec<AnyElement> = Vec::new();
        let has_dpapi =
            !self.isolated_preview && widgets::telemetry::has_dpapi_secret(meta.secret_key);
        let configured = widgets::telemetry::analytics_is_configured(wid, &self.settings);
        let is_testing = self.analytics_testing.contains(wid);

        // Connection status + test & dashboard actions row.
        let status_badge = if is_testing {
            badge(t, loc::t(loc::Key::AiUsageStatusLoading), false)
        } else if let Some((ok, msg)) = self.analytics_test_status.get(wid) {
            badge(t, msg.clone(), *ok)
        } else if configured {
            badge(t, loc::t(loc::Key::AnalyticsStatusConnected), true)
        } else if !has_dpapi {
            badge(t, loc::t(loc::Key::AnalyticsApiKeyMissing), false)
        } else {
            badge(t, loc::t(loc::Key::AnalyticsSiteMissing), false)
        };

        let status_controls = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(px(6.0))
            .child(status_badge)
            .child(button_with_state(
                SharedString::from(format!("analytics-test-{wid}")),
                t,
                loc::t(loc::Key::AnalyticsTestConnection),
                ButtonVariant::Secondary,
                configured && !is_testing,
                cx.listener(move |this, _, _, cx| {
                    this.run_analytics_connection_test(wid, cx);
                }),
            ))
            .child(button(
                SharedString::from(format!("analytics-dash-{wid}")),
                t,
                loc::t(loc::Key::AiUsageOpenDashboard),
                ButtonVariant::Secondary,
                cx.listener(move |this, _, _, _| {
                    let url = widgets::telemetry::analytics_dashboard_url(wid, &this.settings);
                    if !url.is_empty() {
                        opentaskbar_platform::pins::launch(url);
                    }
                }),
            ));

        rows.push(
            self.setting_row(
                None,
                t,
                Some("\u{E9D9}"),
                loc::t(loc::Key::WidgetDetailStatus),
                None,
                status_controls,
                SettingRowLayout::Inline,
            )
            .into_any_element(),
        );

        // Non-secret site domain row for Plausible (`plausible_site_id`).
        if meta.requires_site_id {
            let site_focus = self.plausible_site_id_focus.clone();
            let site_focused = site_focus.is_focused(window);
            let raw_site = self.plausible_site_id_buf.as_str();
            let saved_site = widgets::telemetry::plausible_site_id(&self.settings);
            let normalized_buf = DockSettings::normalize_plausible_site_id(raw_site);
            let can_save_site = normalized_buf != saved_site;

            let site_display = if !raw_site.is_empty() {
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .child(opentaskbar_ui::text_input::selected_text_line(
                        "analytics-plausible-site-caret",
                        raw_site,
                        self.plausible_site_id_selection.clone(),
                        site_focused,
                        fonts::scaled_role_size(opentaskbar_design::tokens::TypeRole::Caption),
                        t.text_primary,
                        t.accent_soft,
                    ))
            } else {
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .when(site_focused, |line| {
                        line.child(opentaskbar_ui::text_input::blinking_caret(
                            SharedString::from("analytics-plausible-site-caret"),
                            t.text_primary,
                            site_focused,
                        ))
                    })
                    .child(
                        div()
                            .text_size(px(fonts::scaled_role_size(
                                opentaskbar_design::tokens::TypeRole::Caption,
                            )))
                            .text_color(rgba(t.text_secondary))
                            .child(loc::t(loc::Key::AnalyticsSiteDomainHint)),
                    )
            };

            let focus_for_click = site_focus.clone();
            let focus_for_keys = site_focus.clone();
            let site_inner = apply_focus_ring(
                div()
                    .id(SharedString::from("analytics-plausible-site-input"))
                    .track_focus(&site_focus)
                    .tab_index(0)
                    .w(px(190.0))
                    .min_w(px(140.0))
                    .max_w(px(220.0))
                    .h(px(28.0))
                    .px(px(9.0))
                    .flex()
                    .items_center()
                    .rounded(px(7.0))
                    .bg(rgba(t.surface))
                    .border_1()
                    .border_color(rgba(if site_focused {
                        t.focus_indicator
                    } else {
                        t.border
                    }))
                    .cursor_text(),
                t,
                FocusPolicy::Always,
            )
            .on_click(cx.listener(move |_, _, window, cx| {
                focus_for_click.focus(window, cx);
                cx.notify();
            }))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if !focus_for_keys.is_focused(window) {
                    return;
                }
                if this.handle_text_field_key_down(ActiveTextField::PlausibleSiteId, event, cx) {
                    cx.stop_propagation();
                }
            }))
            .child(site_display);

            let site_input = self.accessible_text_field(
                TextInput::new(site_inner, site_focus.clone(), cx.entity()),
                ActiveTextField::PlausibleSiteId,
                loc::t(loc::Key::AnalyticsSiteDomainHint),
                site_focus,
                cx,
            );
            let site_controls = div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap(px(6.0))
                .child(site_input)
                .child(button_with_state(
                    SharedString::from("analytics-plausible-site-save"),
                    t,
                    loc::t(loc::Key::AiUsageApiKeySave),
                    ButtonVariant::Primary,
                    can_save_site,
                    cx.listener(|this, _, _, cx| {
                        let normalized =
                            DockSettings::normalize_plausible_site_id(&this.plausible_site_id_buf);
                        this.settings.plausible_site_id = normalized.clone();
                        this.plausible_site_id_buf = normalized;
                        let len = this.plausible_site_id_buf.encode_utf16().count();
                        this.plausible_site_id_selection = len..len;
                        this.analytics_test_status.remove("dev_plausible");
                        this.auto_save(cx);
                    }),
                ));

            rows.push(
                self.setting_row(
                    None,
                    t,
                    Some("\u{E774}"),
                    loc::t(loc::Key::AnalyticsSiteDomainLabel),
                    Some(loc::t(loc::Key::AnalyticsSiteDomainDesc).into()),
                    site_controls,
                    SettingRowLayout::Inline,
                )
                .into_any_element(),
            );
        }

        // DPAPI-encrypted API key row (never stored in settings.json).
        if let Some(focus_handle) = self.analytics_secret_focus.get(wid).cloned() {
            let raw_buf = self
                .analytics_secret_buffers
                .get(wid)
                .map_or("", String::as_str);
            let has_input = !raw_buf.trim().is_empty();

            let placeholder = if has_dpapi {
                loc::t(loc::Key::AnalyticsApiKeySaved)
            } else {
                loc::t(loc::Key::AnalyticsApiKeyLabel)
            };
            let secret_input = self.render_secret_input(
                SharedString::from(format!("analytics-secret-input-{wid}")),
                190.0,
                140.0,
                220.0,
                focus_handle,
                ActiveTextField::AnalyticsSecret(wid),
                raw_buf,
                placeholder.to_owned(),
                Some(SharedString::from(format!("analytics-secret-caret-{wid}"))),
                t,
                window,
                cx,
            );
            let secret_key = meta.secret_key;
            let key_controls = div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap(px(6.0))
                .child(secret_input)
                .child(button_with_state(
                    SharedString::from(format!("analytics-key-save-{wid}")),
                    t,
                    loc::t(loc::Key::AiUsageApiKeySave),
                    ButtonVariant::Primary,
                    has_input && !is_testing,
                    cx.listener(move |this, _, _, cx| {
                        if this.isolated_preview {
                            return;
                        }
                        let trimmed = this
                            .analytics_secret_buffers
                            .get(wid)
                            .map(|s| s.trim().to_owned())
                            .unwrap_or_default();
                        if trimmed.is_empty() {
                            return;
                        }
                        if widgets::telemetry::save_dpapi_secret(secret_key, &trimmed) {
                            this.analytics_secret_buffers.remove(wid);
                            this.analytics_secret_selections.remove(wid);
                            this.analytics_test_status.remove(wid);
                            notify_docks_reload();
                            if widgets::telemetry::analytics_is_configured(wid, &this.settings) {
                                this.run_analytics_connection_test(wid, cx);
                            } else {
                                cx.notify();
                            }
                        } else {
                            this.analytics_test_status.insert(
                                wid,
                                (false, loc::t(loc::Key::AnalyticsErrorSaveKey).to_owned()),
                            );
                            cx.notify();
                        }
                    }),
                ))
                .child(button_with_state(
                    SharedString::from(format!("analytics-key-clear-{wid}")),
                    t,
                    loc::t(loc::Key::AiUsageApiKeyClear),
                    ButtonVariant::DangerSubtle,
                    has_dpapi || !raw_buf.is_empty(),
                    cx.listener(move |this, _, _, cx| {
                        if this.isolated_preview {
                            return;
                        }
                        widgets::telemetry::clear_dpapi_secret(secret_key);
                        this.analytics_secret_buffers.remove(wid);
                        this.analytics_secret_selections.remove(wid);
                        this.analytics_test_status.remove(wid);
                        notify_docks_reload();
                        cx.notify();
                    }),
                ));

            rows.push(
                self.setting_row(
                    None,
                    t,
                    Some("\u{E8D7}"),
                    loc::t(loc::Key::AnalyticsApiKeyLabel),
                    Some(loc::t(loc::Key::AnalyticsConfigureHint).into()),
                    key_controls,
                    SettingRowLayout::Inline,
                )
                .into_any_element(),
            );
        }

        rows
    }

    fn run_analytics_connection_test(&mut self, wid: &'static str, cx: &mut Context<Self>) {
        if self.analytics_testing.contains(wid) {
            return;
        }
        self.analytics_testing.insert(wid);
        self.analytics_test_status.remove(wid);
        let settings = self.settings.clone();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { widgets::telemetry::test_analytics_connection(wid, &settings) })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.analytics_testing.remove(wid);
                view.analytics_test_status.insert(wid, result);
                notify_docks_reload();
                cx.notify();
            });
        })
        .detach();
    }
}
