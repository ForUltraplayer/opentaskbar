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
            loc::t(loc::Key::AiAccountsHeading),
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

    /// Creates one PlainUI input entity for `field` with the given presentation.
    fn new_plain_input(
        &self,
        field: ActiveTextField,
        raw_buf: &str,
        spec: &PlainInputSpec,
        cx: &mut Context<Self>,
    ) -> gpui::Entity<plainui::components::TextInputState> {
        let view = cx.entity().downgrade();
        let placeholder = spec.placeholder.clone();
        let password = spec.password;
        let theme = spec.theme.clone();
        let paragraph_dir = spec.paragraph_direction;
        cx.new(|cx| {
            let mut input = plainui::components::TextInputState::new(cx)
                .placeholder(placeholder.clone())
                .accessible_label(placeholder)
                .paragraph_direction(paragraph_dir)
                .password(password)
                .style(
                    plainui::style::Style::new()
                        .h(32.0)
                        .px(10.0)
                        .py(5.0)
                        .rounded(7.0),
                )
                .theme(theme)
                .on_change(move |val, _, app| {
                    let _ = view.update(app, |this, cx| {
                        let (cur, _) = this.text_field_ref(field);
                        if cur != val {
                            let len = cur.encode_utf16().count();
                            this.replace_text_field_range(field, 0..len, val);
                            cx.notify();
                        }
                    });
                });
            if !raw_buf.is_empty() {
                let _ = input.set_value(raw_buf);
            }
            input
        })
    }

    /// Shared PlainUI `TextInputState` builder cached on `SettingsView` by `key`.
    /// Syncs programmatic buffer changes (e.g., Clear/Save) into the entity,
    /// mirrors user edits back into `SettingsView`'s `ActiveTextField` buffer,
    /// and re-applies masking/direction/theme (or rebuilds the entity when the
    /// placeholder changes) so a reused key or a theme/locale switch never keeps
    /// stale presentation.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn plain_text_input(
        &self,
        key: impl Into<String>,
        field: ActiveTextField,
        raw_buf: &str,
        placeholder: String,
        password: bool,
        width: f32,
        min_width: f32,
        max_width: f32,
        t: &UiTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = key.into();
        let mut theme = crate::plainui_theme::from_ui_theme(t, self.resolve_is_dark());
        theme.colors.input = crate::plainui_theme::rgba_u32_to_hsla(t.surface);
        let paragraph_dir = plainui::text::text_engine::ParagraphDirection::from_style_direction(
            crate::render::style_direction(),
        );
        let spec = PlainInputSpec::new(&placeholder, password, theme, paragraph_dir);
        let entity = {
            let mut map = self.plain_inputs.borrow_mut();
            match map.entry(key) {
                std::collections::hash_map::Entry::Occupied(mut entry) => {
                    let cached = entry.get_mut();
                    if cached.spec == spec {
                        cached.entity.clone()
                    } else if cached.spec.placeholder != spec.placeholder {
                        // The accessible name is fixed at construction and has
                        // no in-place setter; rebuild the entity so a reused key
                        // never exposes a stale label.
                        let value = cached.entity.read(cx).value().to_owned();
                        let entity = self.new_plain_input(field, &value, &spec, cx);
                        entry.insert(PlainInput {
                            entity: entity.clone(),
                            spec,
                        });
                        entity
                    } else {
                        let theme = spec.theme.clone();
                        let dir_changed =
                            cached.spec.paragraph_direction != spec.paragraph_direction;
                        let direction = spec.paragraph_direction;
                        cached.entity.update(cx, |state, cx| {
                            state.set_password(spec.password);
                            if dir_changed {
                                state.set_paragraph_direction(direction);
                                cx.notify();
                            }
                            state.set_theme(theme, cx);
                        });
                        cached.spec = spec;
                        cached.entity.clone()
                    }
                }
                std::collections::hash_map::Entry::Vacant(entry) => {
                    let entity = self.new_plain_input(field, raw_buf, &spec, cx);
                    entry.insert(PlainInput {
                        entity: entity.clone(),
                        spec,
                    });
                    entity
                }
            }
        };
        if entity.read(cx).value() != raw_buf {
            let synced = raw_buf.to_owned();
            entity.update(cx, |state, cx| {
                if state.set_value(synced) {
                    cx.notify();
                }
            });
        }
        div()
            .w(px(width))
            .min_w(px(min_width))
            .max_w(px(max_width))
            .child(entity)
            .into_any_element()
    }

    pub(crate) fn render_widget_text_field(
        &self,
        wid: &'static str,
        placeholder: String,
        masked: bool,
        t: &UiTheme,
        _window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let raw_buf = self.text_field_ref(ActiveTextField::WidgetInput(wid)).0;
        self.plain_text_input(
            format!("widget-input-{wid}"),
            ActiveTextField::WidgetInput(wid),
            raw_buf,
            placeholder,
            masked,
            190.0,
            140.0,
            220.0,
            t,
            cx,
        )
    }

    /// Masked secret input shared by the DPAPI key rows (GitHub token, stock
    /// market key, analytics and social secrets) backed by `plainui::components::TextInputState`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_secret_input(
        &self,
        id: SharedString,
        width: f32,
        min_width: f32,
        max_width: f32,
        _focus_handle: FocusHandle,
        field: ActiveTextField,
        raw_buf: &str,
        placeholder: String,
        _caret_id: Option<SharedString>,
        t: &UiTheme,
        _window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.plain_text_input(
            id.to_string(),
            field,
            raw_buf,
            placeholder,
            true,
            width,
            min_width,
            max_width,
            t,
            cx,
        )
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

    fn placeholder(self, settings: &DockSettings, isolated_preview: bool) -> String {
        match self {
            Self::Secret { key, .. } if !isolated_preview && telemetry::has_dpapi_secret(key) => {
                loc::t(loc::Key::AiUsageApiKeySaved).to_owned()
            }
            Self::ProjectRef if !settings.supabase_project_ref.is_empty() => {
                settings.supabase_project_ref.clone()
            }
            Self::Username if !settings.leetcode_username.is_empty() => {
                settings.leetcode_username.clone()
            }
            _ => loc::t(self.label()).to_owned(),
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
        let placeholder = field.placeholder(&self.settings, self.isolated_preview);
        let can_clear = has_draft
            || match field {
                DeveloperField::Secret { .. } => {
                    !self.isolated_preview && telemetry::has_dpapi_secret(key)
                }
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
                loc::t(loc::Key::AiUsageApiKeySave),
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
                loc::t(loc::Key::AiUsageApiKeyClear),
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
                if self.isolated_preview {
                    return;
                }
                let saved = if value.is_empty() {
                    telemetry::clear_dpapi_secret(key)
                } else {
                    telemetry::save_dpapi_secret(key, &value)
                };
                if !saved {
                    self.save_error = Some(loc::t(loc::Key::ErrorAiUsageApiKey).to_owned());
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
