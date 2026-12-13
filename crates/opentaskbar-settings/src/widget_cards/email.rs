use crate::*;

impl SettingsView {
    fn refresh_email_account_summary(&mut self) {
        self.email_credentials_present = widgets::telemetry::outlook_credentials_present()
            || widgets::telemetry::gmail_credentials_present();
        let client_id = self.settings.email_client_id();
        let google_client_id = self.settings.google_email_client_id();
        if client_id.is_empty() && google_client_id.is_empty() {
            self.email_accounts.clear();
            self.email_client_id_changed = false;
            self.email_status = Some(loc::t("EmailClientIdMissing"));
            return;
        }

        match widgets::telemetry::connected_email_accounts(&client_id, &google_client_id) {
            Ok(accounts) => {
                self.email_status = accounts.is_empty().then(|| loc::t("EmailNotConnected"));
                self.email_accounts = accounts;
                self.email_client_id_changed = false;
            }
            Err(state) => {
                self.email_accounts.clear();
                self.email_client_id_changed =
                    state == widgets::telemetry::EmailActivityState::ClientIdChanged;
                self.email_status = Some(loc::t(widgets::email_activity_state_key(state)));
            }
        }
    }

    fn edit_email_client_id(&mut self, cx: &mut Context<Self>) {
        if self.settings_unreadable.is_some() {
            return;
        }
        let current = self.settings.email_client_id();
        let title = loc::t("EmailClientId");
        let hint = loc::t("EmailClientIdDescription");
        let is_dark = self.is_dark();
        run_modal_then(
            cx,
            move || prompt::ask_name(0, is_dark, &title, &hint, &current),
            move |this, entered, cx| {
                let Some(entered) = entered else {
                    return;
                };
                let pre_action = this.settings.clone();
                let value = entered.trim();
                if value.is_empty() {
                    if this.settings.email_client_id().is_empty() {
                        return;
                    }
                    this.settings.clear_email_client_id();
                } else {
                    let Some(client_id) = settings::normalized_microsoft_client_id(value) else {
                        this.email_status = Some(loc::t("EmailClientIdInvalid"));
                        cx.notify();
                        return;
                    };
                    if client_id == this.settings.email_client_id() {
                        return;
                    }
                    this.settings.set_email_client_id(client_id);
                }

                this.settings.mark_email_credentials_changed();
                this.refresh_email_account_summary();
                this.save_immediately_scoped(&pre_action, cx);
                cx.notify();
            },
        );
    }

    fn edit_google_email_client_id(&mut self, cx: &mut Context<Self>) {
        if self.settings_unreadable.is_some() {
            return;
        }
        let current = self.settings.google_email_client_id();
        let title = loc::t("GoogleEmailClientId");
        let hint = loc::t("GoogleEmailClientIdDescription");
        let is_dark = self.is_dark();
        run_modal_then(
            cx,
            move || prompt::ask_name(0, is_dark, &title, &hint, &current),
            move |this, entered, cx| {
                let Some(entered) = entered else {
                    return;
                };
                let pre_action = this.settings.clone();
                let value = entered.trim();
                if value.is_empty() {
                    if this.settings.google_email_client_id().is_empty() {
                        return;
                    }
                    this.settings.clear_google_email_client_id();
                } else {
                    let Some(client_id) = settings::normalized_google_client_id(value) else {
                        this.email_status = Some(loc::t("GoogleEmailClientIdInvalid"));
                        cx.notify();
                        return;
                    };
                    if client_id == this.settings.google_email_client_id() {
                        return;
                    }
                    this.settings.set_google_email_client_id(client_id);
                }

                this.settings.mark_email_credentials_changed();
                this.refresh_email_account_summary();
                this.save_immediately_scoped(&pre_action, cx);
                cx.notify();
            },
        );
    }

    fn connect_gmail_account_flow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.email_connecting || self.settings_unreadable.is_some() {
            return;
        }
        let client_id = self.settings.google_email_client_id();
        let Some(client_id) = settings::normalized_google_client_id(&client_id) else {
            self.edit_google_email_client_id(cx);
            return;
        };
        self.email_connect_focus.focus(window);
        self.email_connecting = true;
        self.email_status = Some(loc::t("EmailConnecting"));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { widgets::telemetry::connect_gmail_account(&client_id) })
                .await;
            let _ = this.update(cx, move |view, cx| {
                view.email_connecting = false;
                match result {
                    Ok(account) => {
                        let pre_action = view.settings.clone();
                        view.settings.mark_email_credentials_changed();
                        view.save_immediately_scoped(&pre_action, cx);
                        view.refresh_email_account_summary();
                        view.email_status = None;
                        view.email_accounts
                            .retain(|existing| existing.id != account.id);
                        view.email_accounts.push(account);
                    }
                    Err(state) => {
                        view.refresh_email_account_summary();
                        view.email_status = Some(loc::t(widgets::email_activity_state_key(state)));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn begin_email_connection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.email_connecting || self.settings_unreadable.is_some() {
            return;
        }
        if self.email_client_id_changed {
            self.email_status = Some(loc::t("EmailClientIdChanged"));
            cx.notify();
            return;
        }
        let client_id = self.settings.email_client_id();
        if settings::normalized_microsoft_client_id(&client_id).is_none() {
            self.edit_email_client_id(cx);
            return;
        }
        self.email_consent_open = true;
        self.email_consent_cancel_focus.focus(window);
        cx.notify();
    }

    fn connect_email_account(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.email_connecting || self.settings_unreadable.is_some() {
            return;
        }
        let client_id = self.settings.email_client_id();
        let Some(client_id) = settings::normalized_microsoft_client_id(&client_id) else {
            self.email_consent_open = false;
            self.email_status = Some(loc::t("EmailClientIdMissing"));
            cx.notify();
            return;
        };

        self.email_consent_open = false;
        self.email_connect_focus.focus(window);
        self.email_connecting = true;
        self.email_status = Some(loc::t("EmailConnecting"));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { widgets::telemetry::connect_outlook_account(&client_id) })
                .await;
            let _ = this.update(cx, move |view, cx| {
                view.email_connecting = false;
                match result {
                    Ok(account) => {
                        let pre_action = view.settings.clone();
                        view.settings.mark_email_credentials_changed();
                        view.save_immediately_scoped(&pre_action, cx);
                        view.refresh_email_account_summary();
                        view.email_status = None;
                        view.email_accounts
                            .retain(|existing| existing.id != account.id);
                        view.email_accounts.push(account);
                    }
                    Err(state) => {
                        view.refresh_email_account_summary();
                        view.email_status = Some(loc::t(widgets::email_activity_state_key(state)));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn disconnect_email_accounts(&mut self, cx: &mut Context<Self>) {
        if self.email_connecting || self.settings_unreadable.is_some() {
            return;
        }
        let outlook_ok = widgets::telemetry::disconnect_outlook_accounts();
        let gmail_ok = widgets::telemetry::disconnect_gmail_accounts();
        if !outlook_ok || !gmail_ok {
            self.email_status = Some(loc::t("EmailFailed"));
            cx.notify();
            return;
        }
        self.email_accounts.clear();
        self.email_credentials_present = false;
        self.email_client_id_changed = false;
        let pre_action = self.settings.clone();
        self.settings.mark_email_credentials_changed();
        self.email_status = Some(loc::t("EmailNotConnected"));
        self.save_immediately_scoped(&pre_action, cx);
        cx.notify();
    }

    pub(crate) fn render_email_drawer(
        &self,
        t: &UiTheme,
        _window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let writable = self.settings_unreadable.is_none();
        let client_id = self.settings.email_client_id();
        let client_id_description = if client_id.is_empty() {
            loc::t("EmailClientIdDescription")
        } else {
            loc::t("EmailClientIdConfigured")
        };
        let client_id_button = button_with_state(
            "email-client-id-configure",
            t,
            loc::t("EmailConfigureClientId"),
            ButtonVariant::Secondary,
            writable,
            cx.listener(|this, _, _, cx| this.edit_email_client_id(cx)),
        );
        let google_client_id = self.settings.google_email_client_id();
        let google_client_id_description = if google_client_id.is_empty() {
            loc::t("GoogleEmailClientIdDescription")
        } else {
            loc::t("EmailClientIdConfigured")
        };
        let google_client_id_button = button_with_state(
            "google-email-client-id-configure",
            t,
            loc::t("EmailConfigureClientId"),
            ButtonVariant::Secondary,
            writable,
            cx.listener(|this, _, _, cx| this.edit_google_email_client_id(cx)),
        );
        let gmail_connect_button = button_with_state(
            "gmail-account-connect",
            t,
            if self.email_connecting {
                loc::t("EmailConnecting")
            } else {
                loc::t("EmailConnectGmail")
            },
            ButtonVariant::Secondary,
            writable && !self.email_connecting,
            cx.listener(|this, _, window, cx| this.connect_gmail_account_flow(window, cx)),
        );
        let connect_button = button_with_focus(
            "email-account-connect",
            t,
            if self.email_connecting {
                loc::t("EmailConnecting")
            } else {
                loc::t("EmailConnect")
            },
            ButtonVariant::Primary,
            writable && !self.email_connecting && !self.email_client_id_changed,
            self.email_connect_focus.clone(),
            cx.listener(|this, _, window, cx| this.begin_email_connection(window, cx)),
        );
        let disconnect_button = button_with_state(
            "email-account-disconnect",
            t,
            loc::t("EmailDisconnect"),
            ButtonVariant::Secondary,
            writable && self.email_credentials_present && !self.email_connecting,
            cx.listener(|this, _, _, cx| this.disconnect_email_accounts(cx)),
        );
        let account_controls = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(px(6.0))
            .child(connect_button)
            .child(gmail_connect_button)
            .child(disconnect_button);
        let account_description = if let Some(status) = &self.email_status {
            status.clone()
        } else if !self.email_accounts.is_empty() {
            loc::t_fmt(
                "EmailConnectedAccounts",
                &[&self.email_accounts.len().to_string()],
            )
        } else {
            loc::t("EmailNotConnected")
        };
        let mut rows = if self.page == SettingsPage::AiAccounts {
            vec![
                self.setting_row(
                    None,
                    t,
                    Some("\u{E8D7}"),
                    loc::t("EmailClientId"),
                    Some(client_id_description.into()),
                    client_id_button,
                    SettingRowLayout::Inline,
                )
                .into_any_element(),
                self.setting_row(
                    None,
                    t,
                    Some("\u{E8D7}"),
                    loc::t("GoogleEmailClientId"),
                    Some(google_client_id_description.into()),
                    google_client_id_button,
                    SettingRowLayout::Inline,
                )
                .into_any_element(),
                self.setting_row(
                    None,
                    t,
                    Some("\u{E77B}"),
                    loc::t("GitHubActivityAccount"),
                    Some(account_description.into()),
                    account_controls,
                    SettingRowLayout::Inline,
                )
                .into_any_element(),
            ]
        } else {
            vec![self.account_link_row("email", loc::t("WidgetEmail"), t, cx)]
        };
        if self.page == SettingsPage::AiAccounts {
            for account in &self.email_accounts {
                rows.push(
                    div()
                        .id(SharedString::from(format!("email-account-{}", account.id)))
                        .child(self.setting_row(
                            None,
                            t,
                            Some("\u{E715}"),
                            account.address.clone(),
                            Some(loc::t("EmailAvailable").into()),
                            div(),
                            SettingRowLayout::Inline,
                        ))
                        .into_any_element(),
                );
            }
        }

        if self.page != SettingsPage::AiAccounts {
            let refresh_options = [5_u32, 15, 30, 60]
                .into_iter()
                .map(|minutes| (loc::t_fmt("MinutesShort", &[&minutes.to_string()]), minutes))
                .collect();
            rows.push(
                self.setting_row(
                    None,
                    t,
                    Some("\u{E895}"),
                    loc::t("GitHubActivityRefresh"),
                    Some(loc::t("EmailRefreshDescription").into()),
                    self.enum_dropdown(
                        "email-refresh-interval",
                        t,
                        refresh_options,
                        self.settings.email_refresh_minutes(),
                        |this, minutes, cx| {
                            this.settings.set_email_refresh_minutes(minutes);
                            this.auto_save(cx);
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
                    Some("\u{E7F4}"),
                    loc::t("EmailUnreadOnly"),
                    Some(loc::t("EmailUnreadOnlyDescription").into()),
                    div(),
                    SettingRowLayout::Inline,
                )
                .into_any_element(),
            );
            rows.push(
                self.setting_row(
                    None,
                    t,
                    Some("\u{E8A5}"),
                    loc::t("EmailPreviewsUnavailable"),
                    Some(loc::t("EmailPreviewsUnavailableDescription").into()),
                    div(),
                    SettingRowLayout::Inline,
                )
                .into_any_element(),
            );
        }
        rows
    }

    pub(crate) fn render_email_consent_overlay(
        &self,
        t: &UiTheme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.email_consent_open {
            return None;
        }
        let modal = div()
            .id("email-consent-dialog")
            .w(px(360.0))
            .max_w_full()
            .h(px(402.0))
            .max_h_full()
            .px(px(17.0))
            .pt(px(17.0))
            .pb(px(19.0))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .rounded(px(22.0))
            .bg(rgba(t.surface))
            .border_1()
            .border_color(rgba(t.line_strong))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .flex_shrink_0()
                    .child(icon_glyph(
                        opentaskbar_design::icons::glyph_for_icon(
                            opentaskbar_design::icons::AppIcon::Bell,
                        ),
                        24.0,
                        t.text_primary,
                    ))
                    .child(
                        div()
                            .text_size(px(fonts::scaled_size(14.0)))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(rgba(t.text_primary))
                            .child("Outlook"),
                    ),
            );
        let modal = modal.child(
            div()
                .text_size(px(fonts::scaled_size(16.0)))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgba(t.text_primary))
                .flex_shrink_0()
                .mt(px(10.0))
                .child(loc::t("EmailConsentTitle")),
        );
        let modal = modal.child(
            div()
                .id("email-consent-body-scroll")
                .flex_1()
                .min_h(px(0.0))
                .overflow_y_scroll()
                .track_scroll(&self.email_consent_body_scroll)
                .track_focus(&self.email_consent_body_focus)
                .tab_index(0)
                .on_scroll_wheel(|_, _, cx| cx.refresh_windows())
                .mt(px(5.0))
                .flex()
                .flex_col()
                .gap(px(14.0))
                .child(
                    div()
                        .text_size(px(fonts::scaled_size(12.0)))
                        .text_color(rgba(t.text_primary))
                        .child(loc::t("EmailConsentBody")),
                )
                .child(
                    div()
                        .text_size(px(fonts::scaled_size(12.0)))
                        .text_color(rgba(t.text_secondary))
                        .child(loc::t("EmailPreviewsUnavailableDescription")),
                ),
        );
        let cancel_focused = self.email_consent_cancel_focus.is_focused(window);
        let continue_focused = self.email_consent_continue_focus.is_focused(window);
        let footer = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(dialog_button(
                "email-consent-cancel",
                t,
                loc::t("Cancel"),
                ButtonVariant::Secondary,
                self.email_consent_cancel_focus.clone(),
                cancel_focused,
                cx.listener(|this, _, window, cx| {
                    this.email_consent_open = false;
                    this.email_connect_focus.focus(window);
                    cx.notify();
                }),
            ))
            .child(dialog_button(
                "email-consent-continue",
                t,
                loc::t("EmailConsentContinue"),
                ButtonVariant::Secondary,
                self.email_consent_continue_focus.clone(),
                continue_focused,
                cx.listener(|this, _, window, cx| this.connect_email_account(window, cx)),
            ));
        let modal = modal
            .child(footer)
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            });
        Some(
            div()
                .id("email-consent-backdrop")
                .absolute()
                .inset_0()
                .rounded(px(settings_corner_radius(window_chrome::is_windows_11())))
                .flex()
                .items_center()
                .justify_center()
                .bg(rgba(0x9900_0000))
                .child(modal)
                .into_any_element(),
        )
    }
}
