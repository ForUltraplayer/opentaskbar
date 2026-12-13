use crate::ui::settings::*;

impl SettingsView {
    pub(crate) fn render_github_activity_token_row(
        &self,
        t: &UiTheme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let secret_key = widgets::telemetry::GITHUB_ACTIVITY_TOKEN_SECRET;
        let credential_keys = [
            secret_key,
            widgets::telemetry::LEGACY_GITHUB_ACTIVITY_TOKEN_SECRET,
        ];
        let is_saved = credential_keys
            .iter()
            .any(|key| widgets::telemetry::has_dpapi_secret(key));
        let raw_buf = self.github_activity_secret_buffer.as_str();
        let has_input = !raw_buf.trim().is_empty();
        let settings_writable = self.settings_unreadable.is_none();
        let focus_handle = self.github_activity_secret_focus.clone();
        let is_focused = focus_handle.is_focused(window);
        let input_display = if raw_buf.is_empty() {
            let placeholder = if is_saved {
                loc::t("GitHubActivityTokenStored")
            } else {
                loc::t("GitHubActivityTokenPlaceholder")
            };
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .text_size(px(fonts::scaled_size(11.5)))
                .text_color(rgba(t.text_secondary))
                .child(placeholder)
        } else {
            let masked = "•".repeat(raw_buf.chars().count());
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .overflow_hidden()
                .child(
                    div()
                        .text_size(px(fonts::scaled_size(12.0)))
                        .text_color(rgba(t.text_primary))
                        .child(masked),
                )
                .when(is_focused, |line| {
                    line.child(
                        div()
                            .flex_shrink_0()
                            .w(px(1.0))
                            .h(px(13.0))
                            .bg(rgba(t.text_primary)),
                    )
                })
        };
        let focus_for_click = focus_handle.clone();
        let focus_for_keys = focus_handle.clone();
        let secret_input = TextInput::new(
            div()
                .id("github-activity-token-input")
                .track_focus(&focus_handle)
                .tab_index(0)
                .w(px(212.0))
                .min_w(px(140.0))
                .max_w(px(260.0))
                .h(px(28.0))
                .px(px(9.0))
                .flex()
                .items_center()
                .rounded(px(7.0))
                .bg(rgba(t.surface))
                .border_1()
                .border_color(rgba(if is_focused {
                    t.focus_indicator
                } else {
                    t.border
                }))
                .cursor_text()
                .on_click(cx.listener(move |_, _, window, cx| {
                    focus_for_click.focus(window);
                    cx.notify();
                }))
                .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                    if focus_for_keys.is_focused(window)
                        && this.handle_text_field_key_down(
                            ActiveTextField::GitHubActivitySecret,
                            event,
                            cx,
                        )
                    {
                        cx.stop_propagation();
                    }
                }))
                .child(input_display),
            focus_handle,
            cx.entity(),
        );
        let key_controls = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(px(6.0))
            .child(secret_input)
            .child(button_with_state(
                "github-activity-token-save",
                t,
                loc::t("GitHubActivityConnectButton"),
                ButtonVariant::Primary,
                has_input && settings_writable,
                cx.listener(move |this, _, _, cx| {
                    if this.settings_unreadable.is_some() {
                        return;
                    }
                    let secret = this.github_activity_secret_buffer.trim().to_owned();
                    if secret.is_empty() {
                        return;
                    }
                    if secret.len() > 4096 || secret.chars().any(char::is_control) {
                        this.github_activity_key_status =
                            Some(loc::t("GitHubActivityTokenTooLong"));
                        cx.notify();
                        return;
                    }
                    let had_saved_key = widgets::telemetry::has_dpapi_secret(secret_key);
                    let previous_key = widgets::telemetry::read_dpapi_secret(secret_key);
                    if had_saved_key && previous_key.is_none() {
                        this.github_activity_key_status = Some(loc::t("ErrorAiUsageApiKey"));
                        cx.notify();
                        return;
                    }
                    if !widgets::telemetry::save_dpapi_secret(secret_key, &secret) {
                        this.github_activity_key_status = Some(loc::t("ErrorAiUsageApiKey"));
                        cx.notify();
                        return;
                    }
                    let pre_action = this.settings.clone();
                    this.settings.mark_github_activity_credentials_changed();
                    this.save_immediately_scoped(&pre_action, cx);
                    if this.save_error.is_some() {
                        match previous_key.as_deref() {
                            Some(previous) => {
                                widgets::telemetry::save_dpapi_secret(secret_key, previous);
                            }
                            None => {
                                widgets::telemetry::clear_dpapi_secret(secret_key);
                            }
                        }
                        this.github_activity_key_status = Some(loc::t("ErrorAiUsageApiKey"));
                        cx.notify();
                        return;
                    }
                    this.github_activity_secret_buffer.clear();
                    this.github_activity_secret_selection = 0..0;
                    this.github_activity_key_status = Some(loc::t("GitHubActivityTokenStored"));
                    cx.notify();
                }),
            ))
            .child(button_with_state(
                "github-activity-token-clear",
                t,
                loc::t("AiUsageApiKeyClear"),
                ButtonVariant::Secondary,
                (is_saved && settings_writable) || has_input,
                cx.listener(move |this, _, _, cx| {
                    if this.settings_unreadable.is_some()
                        && credential_keys
                            .iter()
                            .any(|key| widgets::telemetry::has_dpapi_secret(key))
                    {
                        return;
                    }
                    let mut previous_keys = Vec::new();
                    for key in credential_keys {
                        if widgets::telemetry::has_dpapi_secret(key) {
                            let Some(previous_key) = widgets::telemetry::read_dpapi_secret(key)
                            else {
                                this.github_activity_key_status =
                                    Some(loc::t("ErrorAiUsageApiKey"));
                                cx.notify();
                                return;
                            };
                            previous_keys.push((key, previous_key));
                        }
                    }
                    let mut cleared_keys: Vec<(&'static str, String)> = Vec::new();
                    for (key, previous_key) in &previous_keys {
                        if !widgets::telemetry::clear_dpapi_secret(key) {
                            for (restored_key, value) in &cleared_keys {
                                widgets::telemetry::save_dpapi_secret(restored_key, value);
                            }
                            this.github_activity_key_status = Some(loc::t("ErrorAiUsageApiKey"));
                            cx.notify();
                            return;
                        }
                        cleared_keys.push((*key, previous_key.clone()));
                    }
                    if !cleared_keys.is_empty() {
                        let pre_action = this.settings.clone();
                        this.settings.mark_github_activity_credentials_changed();
                        this.save_immediately_scoped(&pre_action, cx);
                        if this.save_error.is_some() {
                            for (key, value) in &cleared_keys {
                                widgets::telemetry::save_dpapi_secret(key, value);
                            }
                            this.github_activity_key_status = Some(loc::t("ErrorAiUsageApiKey"));
                            cx.notify();
                            return;
                        }
                    }
                    if credential_keys
                        .iter()
                        .all(|key| !widgets::telemetry::has_dpapi_secret(key))
                    {
                        this.github_activity_secret_buffer.clear();
                        this.github_activity_secret_selection = 0..0;
                        this.github_activity_key_status =
                            Some(loc::t("GitHubActivityDisconnected"));
                        cx.notify();
                    }
                }),
            ));
        let description = self
            .github_activity_key_status
            .clone()
            .unwrap_or_else(|| loc::t("GitHubActivityTokenDescription"));
        self.setting_row(
            None,
            t,
            Some("\u{E8D7}"),
            loc::t("GitHubActivityAccount"),
            Some(description.into()),
            key_controls,
            SettingRowLayout::Inline,
        )
        .into_any_element()
    }

    pub(crate) fn render_github_activity_account_rows(
        &self,
        t: &UiTheme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let repositories = self.settings.github_activity_repositories();
        let settings_writable = self.settings_unreadable.is_none();
        let mut rows = vec![self.render_github_activity_token_row(t, window, cx)];
        let add_button = button_with_state(
            "github-account-add-repository",
            t,
            loc::t("GitHubActivityChooseRepository"),
            ButtonVariant::Secondary,
            settings_writable,
            cx.listener(|this, _, _, cx| {
                let title = loc::t("GitHubActivityRepository");
                let hint = loc::t("GitHubActivityRepositoryDescription");
                let is_dark = this.is_dark();
                run_modal_then(
                    cx,
                    move || prompt::ask_name(0, is_dark, &title, &hint, ""),
                    |this, entered, cx| {
                        let Some(entered) = entered else { return };
                        let Some(repository) = settings::normalized_github_repository(&entered)
                        else {
                            this.github_activity_repository_status =
                                Some(loc::t("GitHubActivityInvalidRepository"));
                            cx.notify();
                            return;
                        };
                        let mut repositories = this.settings.github_activity_repositories();
                        if repositories
                            .iter()
                            .any(|existing| existing.eq_ignore_ascii_case(&repository))
                        {
                            this.github_activity_repository_status =
                                Some(loc::t("GitHubActivityRepositoryDuplicate"));
                            cx.notify();
                            return;
                        }
                        if repositories.len() >= settings::MAX_GITHUB_ACTIVITY_REPOSITORIES {
                            this.github_activity_repository_status =
                                Some(loc::t("GitHubActivityRepositoryLimit"));
                            cx.notify();
                            return;
                        }
                        repositories.push(repository);
                        this.settings.set_github_activity_repositories(repositories);
                        this.github_activity_repository_status = None;
                        this.auto_save(cx);
                    },
                );
            }),
        );
        let description = self
            .github_activity_repository_status
            .clone()
            .unwrap_or_else(|| loc::t("GitHubActivityRepositoryDescription"));
        rows.push(
            self.setting_row(
                None,
                t,
                Some("\u{E8B7}"),
                loc::t("GitHubActivityRepository"),
                Some(description.into()),
                add_button,
                SettingRowLayout::Inline,
            )
            .into_any_element(),
        );
        for repository in repositories {
            let remove_repository = repository.clone();
            let button = button(
                SharedString::from(format!("github-account-remove-repository-{repository}")),
                t,
                loc::t("AiUsageApiKeyClear"),
                ButtonVariant::DangerSubtle,
                cx.listener(move |this, _, _, cx| {
                    let mut repositories = this.settings.github_activity_repositories();
                    repositories.retain(|value| !value.eq_ignore_ascii_case(&remove_repository));
                    this.settings.set_github_activity_repositories(repositories);
                    this.github_activity_repository_status = None;
                    this.auto_save(cx);
                }),
            );
            rows.push(
                self.setting_row(
                    None,
                    t,
                    None,
                    loc::t("GitHubActivityRepository"),
                    Some(repository.into()),
                    button,
                    SettingRowLayout::Inline,
                )
                .into_any_element(),
            );
        }
        rows
    }

    pub(crate) fn render_github_activity_drawer(
        &self,
        t: &UiTheme,
        _window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let refresh_options = [5_u32, 15, 30, 60]
            .into_iter()
            .map(|minutes| (loc::t_fmt("MinutesShort", &[&minutes.to_string()]), minutes))
            .collect();

        let mut rows = vec![
            self.account_link_row("github", loc::t("GitHubActivityAccount"), t, cx),
            self.setting_row(
                None,
                t,
                Some("\u{E895}"),
                loc::t("GitHubActivityRefresh"),
                Some(loc::t("GitHubActivityRefreshDescription").into()),
                self.enum_dropdown(
                    "github-activity-refresh",
                    t,
                    refresh_options,
                    self.settings.github_activity_refresh_minutes(),
                    |this, minutes, cx| {
                        this.settings.set_github_activity_refresh_minutes(minutes);
                        this.auto_save(cx);
                    },
                    cx,
                ),
                SettingRowLayout::Inline,
            )
            .into_any_element(),
            self.setting_row(
                Some("GitHubActivityReviewAlerts"),
                t,
                Some("\u{E7F4}"),
                loc::t("GitHubActivityReviewAlerts"),
                Some(loc::t("GitHubActivityReviewAlertsDescription").into()),
                self.bool_switch(
                    "github-activity-review-alerts",
                    t,
                    BoolSwitchBinding::Custom {
                        checked: self.settings.github_activity_review_alerts(),
                        on_toggle: std::rc::Rc::new(|this, _win, cx| {
                            let enabled = !this.settings.github_activity_review_alerts();
                            this.settings.set_github_activity_review_alerts(enabled);
                            this.auto_save(cx);
                        }),
                    },
                    cx,
                ),
                SettingRowLayout::Inline,
            ),
        ];

        // Additional usernames, each with its own dock chip (`githubactivity:<n>`).
        // The setter validates GitHub logins, dedupes and caps the total at 4.
        let settings_writable = self.settings_unreadable.is_none();
        let add_username_button = button_with_state(
            "github-activity-add-username",
            t,
            loc::t("GitHubActivityAccount"),
            ButtonVariant::Secondary,
            settings_writable,
            cx.listener(|this, _, _, cx| {
                let title = loc::t("GitHubActivityAccount");
                let hint = loc::t("GitHubActivityExtraAccountDescription");
                let is_dark = this.is_dark();
                run_modal_then(
                    cx,
                    move || prompt::ask_name(0, is_dark, &title, &hint, ""),
                    |this, entered, cx| {
                        let Some(entered) = entered else { return };
                        let Some(username) = settings::normalized_github_username(&entered) else {
                            this.github_activity_repository_status =
                                Some(loc::t("GitHubActivityInvalidUsername"));
                            cx.notify();
                            return;
                        };
                        let mut usernames = this.settings.github_activity_extra_usernames();
                        if usernames
                            .iter()
                            .any(|existing| existing.eq_ignore_ascii_case(&username))
                        {
                            this.github_activity_repository_status =
                                Some(loc::t("GitHubActivityRepositoryDuplicate"));
                            cx.notify();
                            return;
                        }
                        if usernames.len() + 1 >= settings::MAX_GITHUB_ACTIVITY_INSTANCES {
                            this.github_activity_repository_status =
                                Some(loc::t("GitHubActivityRepositoryLimit"));
                            cx.notify();
                            return;
                        }
                        usernames.push(username);
                        this.settings.set_github_activity_extra_usernames(usernames);
                        this.github_activity_repository_status = None;
                        this.auto_save(cx);
                    },
                );
            }),
        );
        let username_description = self
            .github_activity_repository_status
            .clone()
            .unwrap_or_else(|| loc::t("GitHubActivityExtraAccountDescription"));
        rows.push(
            self.setting_row(
                None,
                t,
                Some("\u{E8D7}"),
                loc::t("GitHubActivityAccount"),
                Some(username_description.into()),
                add_username_button,
                SettingRowLayout::Inline,
            )
            .into_any_element(),
        );
        for username in self.settings.github_activity_extra_usernames() {
            let remove_username = username.clone();
            let remove_button = button(
                SharedString::from(format!("github-activity-remove-username-{username}")),
                t,
                loc::t("AiUsageApiKeyClear"),
                ButtonVariant::DangerSubtle,
                cx.listener(move |this, _, _, cx| {
                    let mut usernames = this.settings.github_activity_extra_usernames();
                    usernames.retain(|value| !value.eq_ignore_ascii_case(&remove_username));
                    this.settings.set_github_activity_extra_usernames(usernames);
                    this.github_activity_repository_status = None;
                    this.auto_save(cx);
                }),
            );
            rows.push(
                self.setting_row(
                    None,
                    t,
                    None,
                    loc::t("GitHubActivityAccount"),
                    Some(format!("@{username}").into()),
                    remove_button,
                    SettingRowLayout::Inline,
                )
                .into_any_element(),
            );
        }
        rows
    }
}
