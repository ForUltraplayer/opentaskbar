// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
// Legacy lint debt in this module; new code must satisfy the workspace lints.
#![allow(clippy::map_unwrap_or)]
use crate::ui::settings::*;

fn ai_auth_probe_or_probe(
    cache: &HashMap<&'static str, widgets::telemetry::AiAuthProbe>,
    provider: &str,
    probe: impl FnOnce(&str) -> widgets::telemetry::AiAuthProbe,
) -> widgets::telemetry::AiAuthProbe {
    cache
        .get(provider)
        .cloned()
        .unwrap_or_else(|| probe(provider))
}

impl SettingsView {
    fn ai_provider_status_label(probe: &widgets::telemetry::AiAuthProbe) -> String {
        if probe.env_override {
            if probe.env_var_hint.is_empty() {
                loc::t("AiUsageEnvActive")
            } else {
                loc::t_fmt(
                    "AiUsageEnvActiveWithVariable",
                    &[&loc::t("AiUsageEnvActive"), probe.env_var_hint],
                )
            }
        } else if probe.has_token {
            let source_tag = match probe.source {
                AiAuthSource::Dpapi => "DPAPI",
                AiAuthSource::CliFile => "CLI",
                AiAuthSource::GhKeyring => "gh",
                AiAuthSource::CursorPkce => "PKCE",
                AiAuthSource::Env => "ENV",
                AiAuthSource::None => "",
            };
            if source_tag.is_empty() {
                loc::t("AiUsageAccountConnected")
            } else {
                loc::t_fmt(
                    "AiUsageStatusWithSource",
                    &[&loc::t("AiUsageAccountConnected"), source_tag],
                )
            }
        } else {
            loc::t("AiUsageAccountSignInRequired")
        }
    }

    /// Advisory local key-shape warning. It never includes the entered key and does not
    /// authenticate anything; the connection test is the real provider check.
    fn ai_key_format_warning(check: &widgets::telemetry::AiApiKeyCheck) -> Option<String> {
        match check.shape {
            widgets::telemetry::AiApiKeyShape::UnexpectedPrefix => Some(loc::t_fmt(
                "AiUsageKeyFormatUnexpectedPrefix",
                &[check.expected_prefix.unwrap_or("—")],
            )),
            widgets::telemetry::AiApiKeyShape::UnexpectedFormat => {
                Some(loc::t("AiUsageKeyFormatUnexpectedFormat"))
            }
            widgets::telemetry::AiApiKeyShape::InvalidCharacters => {
                Some(loc::t("AiUsageKeyFormatInvalidCharacters"))
            }
            widgets::telemetry::AiApiKeyShape::Empty
            | widgets::telemetry::AiApiKeyShape::Recognized
            | widgets::telemetry::AiApiKeyShape::Unverified => None,
        }
    }

    /// Invalidates every built-in provider's cached display identity.
    pub(crate) fn invalidate_ai_identity_cache(&mut self) {
        self.ai_identity_cache.clear();
        self.invalidate_ai_auth_probe_cache();
        self.ai_identity_dirty
            .extend(widgets::telemetry::AI_PROVIDERS.iter().map(|meta| meta.id));
    }

    pub(crate) fn invalidate_ai_auth_probe_cache(&mut self) {
        self.ai_auth_probe_cache.clear();
    }

    fn refresh_ai_auth_probe_cache(&mut self) {
        for meta in widgets::telemetry::AI_PROVIDERS {
            self.ai_auth_probe_cache
                .entry(meta.id)
                .or_insert_with(|| widgets::telemetry::ai_auth_probe(meta.id));
        }
    }

    pub(super) fn cached_ai_auth_probe(&self, provider: &str) -> widgets::telemetry::AiAuthProbe {
        ai_auth_probe_or_probe(&self.ai_auth_probe_cache, provider, |id| {
            widgets::telemetry::ai_auth_probe(id)
        })
    }

    /// Invalidates one built-in provider. Unknown ids are ignored so the cache stays
    /// bounded to the provider catalog and can never hold another provider's identity.
    pub(crate) fn invalidate_ai_identity(&mut self, provider: &'static str) {
        if widgets::telemetry::ai_provider_meta(provider).is_none() {
            return;
        }
        self.ai_identity_cache.remove(provider);
        self.ai_auth_probe_cache.remove(provider);
        self.ai_identity_dirty.insert(provider);
    }

    /// Loads dirty display identities once per UI event, not once per render. Only
    /// session-backed sources are read; API-key/env sources cache an empty identity.
    pub(crate) fn refresh_ai_identity_cache(&mut self) {
        if self.ai_identity_dirty.is_empty() {
            return;
        }
        let dirty = std::mem::take(&mut self.ai_identity_dirty);
        for meta in widgets::telemetry::AI_PROVIDERS {
            if !dirty.contains(meta.id) {
                continue;
            }
            let probe = self.cached_ai_auth_probe(meta.id);
            let identity = if matches!(
                probe.source,
                AiAuthSource::CliFile | AiAuthSource::GhKeyring | AiAuthSource::CursorPkce
            ) {
                widgets::telemetry::ai_account_identity(meta.id)
            } else {
                widgets::telemetry::AiAccountIdentity::default()
            };
            self.ai_identity_cache.insert(meta.id, identity);
        }
        self.ai_identity_cache
            .retain(|id, _| widgets::telemetry::ai_provider_meta(id).is_some());
    }

    /// Refreshes the cache only when entering the AI Accounts page; normal renders read
    /// the cached display values without touching provider session files.
    pub(crate) fn sync_ai_identity_cache_for_page(&mut self) {
        if self.page == SettingsPage::AiAccounts {
            if !self.ai_identity_page_visible {
                self.ai_identity_page_visible = true;
                self.invalidate_ai_identity_cache();
            }
            self.refresh_ai_auth_probe_cache();
            self.refresh_ai_identity_cache();
        } else {
            self.ai_identity_page_visible = false;
            self.refresh_ai_auth_probe_cache();
        }
    }

    /// Account, sign-in (Cursor PKCE / CLI), DPAPI API key, and connection-test rows
    /// rendered on the dedicated `SettingsPage::AiAccounts` page.
    pub(crate) fn render_ai_provider_account_rows(
        &self,
        wid: &'static str,
        t: &UiTheme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows: Vec<AnyElement> = Vec::new();
        let meta = widgets::telemetry::ai_provider_meta(wid);
        let probe = self.cached_ai_auth_probe(wid);
        let is_testing = self.ai_testing.contains(wid);

        // Only a CLI/OAuth session can carry trustworthy local account identity. Env and
        // DPAPI API-key sources deliberately show no identity. The display value comes from
        // the per-provider cache filled on page entry or an explicit account action.
        let identity = if matches!(
            probe.source,
            AiAuthSource::CliFile | AiAuthSource::GhKeyring | AiAuthSource::CursorPkce
        ) {
            self.ai_identity_cache.get(wid).cloned().unwrap_or_default()
        } else {
            widgets::telemetry::AiAccountIdentity::default()
        };
        let email_revealed = self.ai_revealed_emails.contains(wid);
        let has_identity_email = identity.email.is_some();
        let identity_text = {
            let mut parts = Vec::new();
            if let Some(email) = identity.email.as_deref() {
                parts.push(if email_revealed {
                    email.to_owned()
                } else {
                    widgets::telemetry::mask_email(email)
                });
            } else if let Some(account) = identity.account.as_deref() {
                parts.push(account.to_owned());
            }
            if let Some(plan) = identity.plan.as_deref().filter(|plan| !plan.is_empty()) {
                parts.push(plan.to_owned());
            }
            parts.join(" · ")
        };

        let status_label = Self::ai_provider_status_label(&probe);

        let mut status_controls = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(px(6.0));
        if probe.has_token || probe.env_override {
            status_controls = status_controls.child(badge(t, status_label, true));
        }
        if has_identity_email {
            status_controls = status_controls.child(button(
                SharedString::from(format!("ai-reveal-email-{wid}")),
                t,
                loc::t(if email_revealed {
                    "AiUsageAccountHideEmail"
                } else {
                    "AiUsageAccountShowEmail"
                }),
                ButtonVariant::Secondary,
                cx.listener(move |this, _, _, cx| {
                    if !this.ai_revealed_emails.remove(wid) {
                        this.ai_revealed_emails.insert(wid);
                    }
                    cx.notify();
                }),
            ));
        }
        status_controls = status_controls.child(button_with_state(
            SharedString::from(format!("ai-test-{wid}")),
            t,
            loc::t("AiUsageTestConnection"),
            ButtonVariant::Secondary,
            !is_testing,
            cx.listener(move |this, _, _, cx| {
                if this.ai_testing.contains(wid) {
                    return;
                }
                this.ai_testing.insert(wid);
                this.ai_test_status.remove(wid);
                cx.notify();
                cx.spawn(async move |this, cx| {
                    let result = cx
                        .background_executor()
                        .spawn(async move { widgets::telemetry::test_ai_connection(wid) })
                        .await;
                    let _ = this.update(cx, |view, cx| {
                        view.ai_testing.remove(wid);
                        view.ai_test_status.insert(wid, result);
                        cx.notify();
                    });
                })
                .detach();
            }),
        ));
        if let Some(meta) = meta {
            let dashboard_url = meta.dashboard_url.to_owned();
            status_controls = status_controls.child(button(
                SharedString::from(format!("ai-dash-{wid}")),
                t,
                loc::t("AiUsageOpenDashboard"),
                ButtonVariant::Secondary,
                move |_, _, _| {
                    pins::launch(dashboard_url.clone());
                },
            ));
        }
        let is_first_provider = widgets::telemetry::AI_PROVIDERS
            .first()
            .is_some_and(|first| first.id == wid);
        let account_row_id = is_first_provider.then_some("SettingDescAiUsageAccount");
        let account_row = if identity_text.is_empty() {
            self.setting_row(
                account_row_id,
                t,
                Some("\u{E99A}"),
                loc::t("AiUsageAccountLabel"),
                None,
                status_controls,
                SettingRowLayout::Inline,
            )
        } else {
            self.setting_row(
                account_row_id,
                t,
                Some("\u{E99A}"),
                loc::t("AiUsageAccountLabel"),
                Some(identity_text.into()),
                status_controls,
                SettingRowLayout::Inline,
            )
        };
        rows.push(account_row);

        if let Some((ok, msg)) = self.ai_test_status.get(wid) {
            rows.push(
                div()
                    .w_full()
                    .px(px(14.0))
                    .py(px(6.0))
                    .child(
                        div()
                            .w_full()
                            .px(px(10.0))
                            .py(px(6.0))
                            .rounded(px(7.0))
                            .bg(rgba(if *ok {
                                t.accent_soft
                            } else {
                                t.destructive_soft
                            }))
                            .text_size(px(fonts::scaled_size(11.5)))
                            .text_color(rgba(if *ok { t.accent } else { t.destructive }))
                            .child(msg.clone()),
                    )
                    .into_any_element(),
            );
        }

        if wid == "aiusage_cursor" {
            let signed_in = cursor_auth::has_session();
            let cursor_button = button(
                "btn-drawer-cursor-auth",
                t,
                if signed_in {
                    loc::t("AiUsageCursorSignOut")
                } else {
                    loc::t("AiUsageCursorSignIn")
                },
                if signed_in {
                    ButtonVariant::DangerSubtle
                } else {
                    ButtonVariant::Primary
                },
                cx.listener(move |this, _, _, cx| {
                    if cursor_auth::has_session() {
                        let pre_action = this.settings.clone();
                        let _ = cursor_auth::sign_out();
                        this.ai_status = loc::t("AiCursorNotSignedIn");
                        this.ai_test_status.remove(wid);
                        this.ai_revealed_emails.remove(wid);
                        this.invalidate_ai_identity(wid);
                        this.save_immediately_scoped(&pre_action, cx);
                        return;
                    }
                    let start = cursor_auth::sign_in_start();
                    pins::launch(start.login_url);
                    this.ai_status = loc::t("AiUsageCursorWaiting");
                    cx.notify();
                    cx.spawn(async move |this, cx| {
                        let ok = cx
                            .background_executor()
                            .spawn(async { cursor_auth::sign_in_finish() })
                            .await;
                        let _ = this.update(cx, |view, cx| {
                            if ok && cursor_auth::has_session() {
                                let pre_action = view.settings.clone();
                                view.ai_status = loc::t("AiCursorSignedIn");
                                view.ai_test_status.remove(wid);
                                view.ai_revealed_emails.remove(wid);
                                view.invalidate_ai_identity(wid);
                                view.save_immediately_scoped(&pre_action, cx);
                            } else {
                                view.ai_status = loc::t("AiUsageCursorSignInTimedOut");
                                cx.notify();
                            }
                        });
                    })
                    .detach();
                }),
            );
            let show_transient_status = self.ai_status == loc::t("AiUsageCursorWaiting")
                || self.ai_status == loc::t("AiUsageCursorSignInTimedOut");
            let cursor_row = if show_transient_status {
                self.setting_row(
                    Some("SettingDescAiUsageCursorAccount"),
                    t,
                    Some("\u{E77B}"),
                    loc::t("AiUsageCursorAccountLabel"),
                    Some(self.ai_status.clone().into()),
                    cursor_button,
                    SettingRowLayout::Inline,
                )
            } else {
                self.setting_row(
                    Some("SettingDescAiUsageCursorAccount"),
                    t,
                    Some("\u{E77B}"),
                    loc::t("AiUsageCursorAccountLabel"),
                    None,
                    cursor_button,
                    SettingRowLayout::Inline,
                )
            };
            rows.push(cursor_row);
        } else if matches!(
            wid,
            "aiusage_claude" | "aiusage_codex" | "aiusage_copilot" | "aiusage_opencode"
        ) {
            let cli_control: AnyElement = if probe.cli_installed {
                button(
                    SharedString::from(format!("ai-cli-signin-{wid}")),
                    t,
                    loc::t("AiUsageCliSignInLabel"),
                    ButtonVariant::Secondary,
                    cx.listener(move |this, _, _, cx| {
                        let launched = launch_ai_cli_sign_in(wid);
                        this.ai_test_status.insert(
                            wid,
                            (
                                launched,
                                if launched {
                                    loc::t("AiCliSignInLaunched")
                                } else {
                                    loc::t("AiUsageCliMissing")
                                },
                            ),
                        );
                        if launched {
                            this.invalidate_ai_identity(wid);
                        }
                        cx.notify();
                    }),
                )
                .into_any_element()
            } else {
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_end()
                    .gap(px(6.0))
                    .child(badge(t, loc::t("AiUsageCliMissing"), false))
                    .when_some(meta, |row, m| {
                        row.child(
                            div()
                                .px(px(7.0))
                                .py(px(3.0))
                                .rounded(px(5.0))
                                .bg(rgba(t.surface_muted))
                                .text_size(px(fonts::scaled_size(11.0)))
                                .text_color(rgba(t.text_secondary))
                                .child(m.signin_hint),
                        )
                    })
                    .into_any_element()
            };
            rows.push(
                self.setting_row(
                    None,
                    t,
                    Some("\u{E756}"),
                    loc::t("AiUsageCliSignInLabel"),
                    None,
                    cli_control,
                    SettingRowLayout::Inline,
                )
                .into_any_element(),
            );
        }

        if let Some(secret_key) = widgets::telemetry::ai_secret_key_for_provider(wid) {
            let has_dpapi = widgets::telemetry::has_dpapi_secret(secret_key);
            let raw_buf = self
                .widget_input_buffers
                .get(wid)
                .map(String::as_str)
                .unwrap_or("");
            let has_input = !raw_buf.trim().is_empty();
            let format_warning = if has_input && !probe.env_override {
                Self::ai_key_format_warning(&widgets::telemetry::ai_api_key_check(wid, raw_buf))
            } else {
                None
            };

            let placeholder = if has_dpapi {
                loc::t("AiUsageApiKeySaved")
            } else if !probe.env_var_hint.is_empty() {
                probe.env_var_hint.to_owned()
            } else {
                loc::t("AiUsageApiKeyLabel")
            };
            let secret_input = self.render_widget_text_field(wid, placeholder, true, t, window, cx);
            let key_controls = div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap(px(6.0))
                .child(secret_input)
                .child(button_with_state(
                    SharedString::from(format!("ai-key-save-{wid}")),
                    t,
                    loc::t("AiUsageApiKeySave"),
                    ButtonVariant::Primary,
                    has_input && !is_testing,
                    cx.listener(move |this, _, _, cx| {
                        let trimmed = this
                            .widget_input_buffers
                            .get(wid)
                            .map(|s| s.trim().to_owned())
                            .unwrap_or_default();
                        if trimmed.is_empty() {
                            return;
                        }
                        if widgets::telemetry::save_dpapi_secret(secret_key, &trimmed) {
                            this.widget_input_buffers.remove(wid);
                            this.widget_input_selections.remove(wid);
                            this.ai_testing.insert(wid);
                            this.ai_test_status.remove(wid);
                            this.invalidate_ai_identity(wid);
                            notify_docks_reload();
                            cx.notify();
                            cx.spawn(async move |this, cx| {
                                let result = cx
                                    .background_executor()
                                    .spawn(
                                        async move { widgets::telemetry::test_ai_connection(wid) },
                                    )
                                    .await;
                                let _ = this.update(cx, |view, cx| {
                                    view.ai_testing.remove(wid);
                                    view.ai_test_status.insert(wid, result);
                                    notify_docks_reload();
                                    cx.notify();
                                });
                            })
                            .detach();
                        } else {
                            this.ai_test_status
                                .insert(wid, (false, loc::t("ErrorAiUsageApiKey")));
                            cx.notify();
                        }
                    }),
                ))
                .child(button_with_state(
                    SharedString::from(format!("ai-key-clear-{wid}")),
                    t,
                    loc::t("AiUsageApiKeyClear"),
                    ButtonVariant::DangerSubtle,
                    has_dpapi || !raw_buf.is_empty(),
                    cx.listener(move |this, _, _, cx| {
                        widgets::telemetry::clear_dpapi_secret(secret_key);
                        this.widget_input_buffers.remove(wid);
                        this.widget_input_selections.remove(wid);
                        this.ai_test_status.remove(wid);
                        this.invalidate_ai_identity(wid);
                        notify_docks_reload();
                        cx.notify();
                    }),
                ));

            let api_key_row_id = is_first_provider.then_some("AiUsageApiKeyPlaceholder");
            let api_key_row = if let Some(warning) = format_warning {
                self.setting_row(
                    api_key_row_id,
                    t,
                    Some("\u{E8D7}"),
                    loc::t("AiUsageApiKeyLabel"),
                    Some(warning.into()),
                    key_controls,
                    SettingRowLayout::Inline,
                )
            } else if probe.env_override && !probe.env_var_hint.is_empty() {
                self.setting_row(
                    api_key_row_id,
                    t,
                    Some("\u{E8D7}"),
                    loc::t("AiUsageApiKeyLabel"),
                    Some(
                        loc::t_fmt(
                            "AiUsageEnvActiveWithVariable",
                            &[&loc::t("AiUsageEnvActive"), probe.env_var_hint],
                        )
                        .into(),
                    ),
                    key_controls,
                    SettingRowLayout::Inline,
                )
            } else {
                self.setting_row(
                    api_key_row_id,
                    t,
                    Some("\u{E8D7}"),
                    loc::t("AiUsageApiKeyLabel"),
                    None,
                    key_controls,
                    SettingRowLayout::Inline,
                )
            };
            rows.push(api_key_row);
        }

        rows
    }

    /// Widget drawer for AI usage cards: keeps account/API key management on the
    /// dedicated `SettingsPage::AiAccounts` page and shows only a status shortcut
    /// plus the per-widget ring display preference.
    pub(crate) fn render_ai_provider_drawer(
        &self,
        wid: &'static str,
        t: &UiTheme,
        _window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows: Vec<AnyElement> = Vec::new();
        let probe = self.cached_ai_auth_probe(wid);
        let status_label = Self::ai_provider_status_label(&probe);

        let mut drawer_controls = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(px(6.0));
        if probe.has_token || probe.env_override {
            drawer_controls = drawer_controls.child(badge(t, status_label, true));
        }
        drawer_controls = drawer_controls.child(button(
            SharedString::from(format!("ai-open-accounts-{wid}")),
            t,
            loc::t("AiAccountsHeading"),
            ButtonVariant::Secondary,
            cx.listener(move |this, _, _, cx| {
                this.open_account_provider(wid, cx);
            }),
        ));
        rows.push(
            self.setting_row(
                None,
                t,
                Some("\u{E99A}"),
                loc::t("AiUsageAccountLabel"),
                None,
                drawer_controls,
                SettingRowLayout::Inline,
            )
            .into_any_element(),
        );

        let current_ring = widgets::resolved_ai_usage_ring(&self.settings, wid);
        let ring_dropdown = self.enum_dropdown(
            format!("ai-ring-{wid}"),
            t,
            vec![
                (loc::t("AiUsageRingHighest"), AiUsageRing::Highest),
                (loc::t("AiUsageRingSession"), AiUsageRing::Session),
                (loc::t("AiUsageRingWeekly"), AiUsageRing::Weekly),
            ],
            current_ring,
            move |this, value, cx| {
                // Per-widget drawer writes only this provider's entry in the
                // `AiUsageRingOverrides` map, which stays authoritative for the
                // provider when present. The global typed `ai_usage_ring` is
                // never written here — the global UI owns that field — so a
                // per-provider pick cannot silently move every provider.
                // Picking the global value again clears the override, returning
                // the provider to the global; the dropdown above already shows
                // the effective value (`resolved_ai_usage_ring`).
                let mut overrides = widgets::setting_value(&this.settings, "AiUsageRingOverrides")
                    .and_then(|v| v.as_object().cloned())
                    .unwrap_or_default();
                overrides.retain(|k, _| !dynamic_island::same_widget_id(k, wid));
                if value != this.settings.ai_usage_ring {
                    let ring_str = match value {
                        AiUsageRing::Highest | AiUsageRing::Unknown => "Highest",
                        AiUsageRing::Session => "Session",
                        AiUsageRing::Weekly => "Weekly",
                    };
                    overrides.insert(
                        widgets::canonical_widget_id(wid).to_owned(),
                        serde_json::Value::String(ring_str.to_owned()),
                    );
                }
                if overrides.is_empty() {
                    this.settings.extra.remove("AiUsageRingOverrides");
                } else {
                    widgets::set_setting(
                        &mut this.settings,
                        "AiUsageRingOverrides",
                        serde_json::Value::Object(overrides),
                    );
                }
                this.auto_save(cx);
            },
            cx,
        );
        rows.push(if wid == "aiusage_claude" {
            self.setting_row(
                Some("AiUsageRingLabel"),
                t,
                Some("\u{E99A}"),
                loc::t("AiUsageRingLabel"),
                None,
                ring_dropdown,
                SettingRowLayout::Inline,
            )
        } else {
            self.setting_row(
                None,
                t,
                Some("\u{E99A}"),
                loc::t("AiUsageRingLabel"),
                Some(loc::t("SettingDescAiUsageRing").into()),
                ring_dropdown,
                SettingRowLayout::Inline,
            )
            .into_any_element()
        });
        if widgets::telemetry::AI_SESSION_PROVIDERS.contains(&wid) {
            let claude = wid == "aiusage_claude";
            use widgets::telemetry::AiPercentMode;
            let percent_key = widgets::telemetry::provider_setting_key(
                widgets::telemetry::AI_SHOW_PERCENT_SETTING,
                wid,
            );
            let percent_dropdown = self.enum_dropdown(
                format!("ai-percent-{wid}"),
                t,
                vec![
                    (loc::t("WidgetDetailOff"), AiPercentMode::Off),
                    (loc::t("AiUsagePercentRemaining"), AiPercentMode::Remaining),
                    (loc::t("AiUsagePercentUsed"), AiPercentMode::Used),
                ],
                AiPercentMode::for_provider(&self.settings, wid),
                move |this, mode: AiPercentMode, cx| {
                    widgets::set_setting(
                        &mut this.settings,
                        &percent_key,
                        serde_json::Value::String(mode.setting_value().to_owned()),
                    );
                    this.auto_save(cx);
                },
                cx,
            );
            rows.push(
                self.setting_row(
                    None,
                    t,
                    Some("\u{E9D9}"),
                    loc::t("AiUsageShowPercent"),
                    Some(loc::t("SettingDescAiUsageShowPercent").into()),
                    percent_dropdown,
                    SettingRowLayout::Inline,
                )
                .into_any_element(),
            );
            let toggles = [
                (
                    if claude {
                        "sw-ai-reset-notify-claude"
                    } else {
                        "sw-ai-reset-notify-codex"
                    },
                    "\u{EA8F}",
                    widgets::telemetry::AI_RESET_NOTIFY_SETTING,
                    "AiUsageResetNotify",
                    "SettingDescAiUsageResetNotify",
                ),
                (
                    if claude {
                        "sw-ai-reset-blink-claude"
                    } else {
                        "sw-ai-reset-blink-codex"
                    },
                    "\u{E7E7}",
                    widgets::telemetry::AI_RESET_BLINK_SETTING,
                    "AiUsageResetBlink",
                    "SettingDescAiUsageResetBlink",
                ),
            ];
            for (id, glyph, key, label, desc) in toggles {
                let checked = if key == widgets::telemetry::AI_RESET_NOTIFY_SETTING {
                    widgets::telemetry::ai_reset_notify_enabled(&self.settings, wid)
                } else {
                    widgets::telemetry::ai_reset_blink_enabled(&self.settings, wid)
                };
                let key = widgets::telemetry::provider_setting_key(key, wid);
                rows.push(
                    self.setting_row(
                        None,
                        t,
                        Some(glyph),
                        loc::t(label),
                        Some(loc::t(desc).into()),
                        self.bool_switch(
                            id,
                            t,
                            BoolSwitchBinding::ExtraChecked { key, checked },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    )
                    .into_any_element(),
                );
            }
        }
        if wid == "aiusage_claude" {
            rows.push(
                self.setting_row(
                    None,
                    t,
                    Some("\u{E8A7}"),
                    loc::t("AiUsageOpenClaude"),
                    Some(loc::t("SettingDescAiUsageOpenClaude").into()),
                    self.bool_switch(
                        "sw-ai-open-claude",
                        t,
                        BoolSwitchBinding::Extra {
                            key: widgets::telemetry::AI_CLAUDE_OPEN_APP_SETTING.into(),
                            default: false,
                        },
                        cx,
                    ),
                    SettingRowLayout::Inline,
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
    fn cached_ai_auth_probe_does_not_repeat_credential_discovery() {
        let expected = widgets::telemetry::AiAuthProbe {
            source: AiAuthSource::CliFile,
            cli_installed: true,
            has_token: true,
            env_override: false,
            secret_key: "",
            env_var_hint: "",
        };
        let cache = HashMap::from([("aiusage_codex", expected.clone())]);
        let mut discovery_called = false;

        let actual = ai_auth_probe_or_probe(&cache, "aiusage_codex", |_| {
            discovery_called = true;
            expected.clone()
        });

        assert_eq!(actual, expected);
        assert!(!discovery_called);
    }

    #[test]
    fn uncached_ai_auth_probe_uses_one_explicit_discovery_call() {
        let cache = HashMap::new();
        let expected = widgets::telemetry::AiAuthProbe {
            source: AiAuthSource::None,
            cli_installed: false,
            has_token: false,
            env_override: false,
            secret_key: "",
            env_var_hint: "",
        };
        let mut discovery_count = 0;

        let actual = ai_auth_probe_or_probe(&cache, "aiusage_codex", |_| {
            discovery_count += 1;
            expected.clone()
        });

        assert_eq!(actual, expected);
        assert_eq!(discovery_count, 1);
    }
}
