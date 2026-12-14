use crate::*;
use opentaskbar_widgets::telemetry::{self, DeveloperWidget};

pub const DEVELOPER_ACCOUNT_FIELDS: [&str; 2] = ["supabase_project_ref", "leetcode_username"];

impl SettingsView {
    pub(crate) fn account_link_row(
        &self,
        provider: &'static str,
        label: String,
        t: &UiTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let action = button(
            SharedString::from(format!("account-link-{provider}")),
            t,
            loc::t("AiAccountsHeading"),
            ButtonVariant::Secondary,
            cx.listener(move |this, _, _, cx| {
                this.open_account_provider(provider, cx);
            }),
        );
        self.setting_row(
            None,
            t,
            Some("\u{E8D7}"),
            label,
            None,
            action,
            SettingRowLayout::Inline,
        )
        .into_any_element()
    }

    pub(crate) fn render_widget_text_field(
        &self,
        wid: &'static str,
        placeholder: String,
        masked: bool,
        t: &UiTheme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(focus_handle) = self.widget_input_focus.get(wid).cloned() else {
            return div().into_any_element();
        };
        let raw_buf = self.text_field_ref(ActiveTextField::WidgetInput(wid)).0;
        let is_focused = focus_handle.is_focused(window);
        let input_display = if !raw_buf.is_empty() {
            let display = if masked {
                "•".repeat(raw_buf.chars().count())
            } else {
                raw_buf.to_owned()
            };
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
                        .child(display),
                )
                .when(is_focused, |line| {
                    line.child(opentaskbar_ui::text_input::blinking_caret(
                        SharedString::from(format!("widget-input-caret-{wid}")),
                        t.text_primary,
                        is_focused,
                    ))
                })
        } else {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .overflow_hidden()
                .when(is_focused, |line| {
                    line.child(opentaskbar_ui::text_input::blinking_caret(
                        SharedString::from(format!("widget-input-caret-{wid}")),
                        t.text_primary,
                        is_focused,
                    ))
                })
                .child(
                    div()
                        .text_size(px(fonts::scaled_size(11.5)))
                        .text_color(rgba(t.text_secondary))
                        .child(placeholder),
                )
        };

        let focus_for_click = focus_handle.clone();
        let focus_for_keys = focus_handle.clone();
        let secret_inner = apply_focus_ring(
            div()
                .id(SharedString::from(format!("widget-input-{wid}")))
                .track_focus(&focus_handle)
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
                .border_color(rgba(if is_focused {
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
            if this.handle_text_field_key_down(ActiveTextField::WidgetInput(wid), event, cx) {
                cx.stop_propagation();
            }
        }))
        .child(input_display);

        TextInput::new(secret_inner, focus_handle, cx.entity()).into_any_element()
    }

    /// Masked secret input shared by the DPAPI key rows (GitHub token, stock
    /// market key, analytics and social secrets): bullet-masked display or
    /// placeholder, bordered focusable box, click-to-focus and key handling
    /// for the caller's `ActiveTextField`. `caret_id` selects the blinking
    /// caret (and focus ring) used by the analytics/social rows; `None`
    /// keeps the static caret of the GitHub/stock rows.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_secret_input(
        &self,
        id: SharedString,
        width: f32,
        min_width: f32,
        max_width: f32,
        focus_handle: FocusHandle,
        field: ActiveTextField,
        raw_buf: &str,
        placeholder: String,
        caret_id: Option<SharedString>,
        t: &UiTheme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_focused = focus_handle.is_focused(window);
        let input_display = if raw_buf.is_empty() {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .overflow_hidden()
                .when(is_focused, |line| {
                    line.child(match &caret_id {
                        Some(caret_id) => opentaskbar_ui::text_input::blinking_caret(
                            caret_id.clone(),
                            t.text_primary,
                            is_focused,
                        ),
                        None => div()
                            .flex_shrink_0()
                            .w(px(1.0))
                            .h(px(13.0))
                            .bg(rgba(t.text_primary))
                            .into_any_element(),
                    })
                })
                .child(
                    div()
                        .text_size(px(fonts::scaled_size(11.5)))
                        .text_color(rgba(t.text_secondary))
                        .child(placeholder),
                )
        } else {
            let masked = "\u{2022}".repeat(raw_buf.chars().count());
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
                    line.child(match &caret_id {
                        Some(caret_id) => opentaskbar_ui::text_input::blinking_caret(
                            caret_id.clone(),
                            t.text_primary,
                            is_focused,
                        ),
                        None => div()
                            .flex_shrink_0()
                            .w(px(1.0))
                            .h(px(13.0))
                            .bg(rgba(t.text_primary))
                            .into_any_element(),
                    })
                })
        };
        let focus_for_click = focus_handle.clone();
        let focus_for_keys = focus_handle.clone();
        let inner = div()
            .id(id)
            .track_focus(&focus_handle)
            .tab_index(0)
            .w(px(width))
            .min_w(px(min_width))
            .max_w(px(max_width))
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
            .cursor_text();
        let inner = if caret_id.is_some() {
            apply_focus_ring(inner, t, FocusPolicy::Always)
        } else {
            inner
        };
        let inner = inner
            .on_click(cx.listener(move |_, _, window, cx| {
                focus_for_click.focus(window, cx);
                cx.notify();
            }))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if focus_for_keys.is_focused(window)
                    && this.handle_text_field_key_down(field, event, cx)
                {
                    cx.stop_propagation();
                }
            }))
            .child(input_display);
        TextInput::new(inner, focus_handle, cx.entity()).into_any_element()
    }
}

#[derive(Clone, Copy)]
enum DeveloperField {
    Secret {
        key: &'static str,
        label: &'static str,
    },
    ProjectRef,
    Username,
}

impl DeveloperField {
    fn key(self) -> &'static str {
        match self {
            Self::Secret { key, .. } => key,
            Self::ProjectRef => DEVELOPER_ACCOUNT_FIELDS[0],
            Self::Username => DEVELOPER_ACCOUNT_FIELDS[1],
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Secret { label, .. } => label,
            Self::ProjectRef => "DeveloperProjectRef",
            Self::Username => "DeveloperUsername",
        }
    }

    fn placeholder(self, settings: &DockSettings) -> String {
        match self {
            Self::Secret { key, .. } if telemetry::has_dpapi_secret(key) => {
                loc::t("AiUsageApiKeySaved")
            }
            Self::ProjectRef if !settings.supabase_project_ref.is_empty() => {
                settings.supabase_project_ref.clone()
            }
            Self::Username if !settings.leetcode_username.is_empty() => {
                settings.leetcode_username.clone()
            }
            _ => loc::t(self.label()),
        }
    }

    fn normalized(self, value: &str) -> String {
        let value = value.trim();
        match self {
            Self::ProjectRef => value.to_ascii_lowercase(),
            _ => value.to_owned(),
        }
    }

    fn valid(self, value: &str) -> bool {
        match self {
            Self::Secret { .. } => telemetry::valid_developer_secret(value),
            Self::ProjectRef => DeveloperWidget::Supabase.valid_account(value),
            Self::Username => DeveloperWidget::LeetCode.valid_account(value),
        }
    }
}

impl SettingsView {
    pub(crate) fn render_developer_drawer(
        &self,
        widget: DeveloperWidget,
        t: &UiTheme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let account_provider = match widget.group() {
            DeveloperWidget::GitHubNotifications => "github",
            DeveloperWidget::Supabase => "dev_supabase",
            DeveloperWidget::LeetCode => "dev_leetcode",
            _ => widget.id(),
        };
        if self.page != SettingsPage::AiAccounts {
            return vec![self.account_link_row(
                account_provider,
                opentaskbar_widgets_ui::widget_name(widget.id()),
                t,
                cx,
            )];
        }
        let mut rows = Vec::new();
        // The GitHub widgets accept an existing `gh` login, so say so instead of leaving the
        // token row looking unconfigured. The PAT controls below stay available either way.
        if let Some(key) = widget.secret_key() {
            let label = match widget.group() {
                DeveloperWidget::Supabase => "DeveloperAccessToken",
                DeveloperWidget::GitHubNotifications => "DeveloperGitHubToken",
                _ => "AiUsageApiKeyLabel",
            };
            rows.push(self.render_developer_field(
                DeveloperField::Secret { key, label },
                t,
                window,
                cx,
            ));
        }
        match widget {
            DeveloperWidget::Supabase => {
                rows.push(self.render_developer_field(DeveloperField::ProjectRef, t, window, cx));
            }
            DeveloperWidget::LeetCode => {
                rows.push(self.render_developer_field(DeveloperField::Username, t, window, cx));
            }
            _ => {}
        }
        rows
    }

    fn render_developer_field(
        &self,
        field: DeveloperField,
        t: &UiTheme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = field.key();
        let label = field.label();
        let masked = matches!(field, DeveloperField::Secret { .. });
        let draft = field.normalized(self.text_field_ref(ActiveTextField::WidgetInput(key)).0);
        let has_draft = !draft.is_empty();
        let valid = field.valid(&draft);
        let placeholder = field.placeholder(&self.settings);
        let can_clear = has_draft
            || match field {
                DeveloperField::Secret { .. } => telemetry::has_dpapi_secret(key),
                DeveloperField::ProjectRef => !self.settings.supabase_project_ref.is_empty(),
                DeveloperField::Username => !self.settings.leetcode_username.is_empty(),
            };
        let description = loc::t(if has_draft && !valid {
            "DeveloperInvalidInput"
        } else if label == "DeveloperGitHubToken" {
            "DeveloperGitHubTokenHelp"
        } else {
            "DeveloperPollingHelp"
        });
        let controls = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(px(6.0))
            .child(self.render_widget_text_field(key, placeholder, masked, t, window, cx))
            .child(button_with_state(
                SharedString::from(format!("developer-save-{key}")),
                t,
                loc::t("AiUsageApiKeySave"),
                ButtonVariant::Primary,
                has_draft && valid,
                cx.listener(move |this, _, _, cx| {
                    let value =
                        field.normalized(this.text_field_ref(ActiveTextField::WidgetInput(key)).0);
                    if field.valid(&value) {
                        this.save_developer_field(field, value, cx);
                    }
                }),
            ))
            .child(button_with_state(
                SharedString::from(format!("developer-clear-{key}")),
                t,
                loc::t("AiUsageApiKeyClear"),
                ButtonVariant::DangerSubtle,
                can_clear,
                cx.listener(move |this, _, _, cx| {
                    this.save_developer_field(field, String::new(), cx);
                }),
            ));
        self.setting_row(
            Some(key),
            t,
            Some(if masked { "\u{E8D7}" } else { "\u{E943}" }),
            loc::t(label),
            Some(description.into()),
            controls,
            SettingRowLayout::Inline,
        )
    }

    fn save_developer_field(
        &mut self,
        field: DeveloperField,
        value: String,
        cx: &mut Context<Self>,
    ) {
        let key = field.key();
        match field {
            DeveloperField::Secret { .. } => {
                let saved = if value.is_empty() {
                    telemetry::clear_dpapi_secret(key)
                } else {
                    telemetry::save_dpapi_secret(key, &value)
                };
                if !saved {
                    self.save_error = Some(loc::t("ErrorAiUsageApiKey"));
                    cx.notify();
                    return;
                }
                notify_docks_reload();
            }
            DeveloperField::ProjectRef => {
                self.settings.supabase_project_ref = value;
                self.auto_save(cx);
            }
            DeveloperField::Username => {
                self.settings.leetcode_username = value;
                self.auto_save(cx);
            }
        }
        self.widget_input_buffers.remove(key);
        self.widget_input_selections.remove(key);
        cx.notify();
    }
}
