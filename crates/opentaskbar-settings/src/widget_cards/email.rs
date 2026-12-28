use opentaskbar_design::tokens::{ModalScrim, TypeRole};
use plainui::components::{
    Button, ButtonSize as PlainButtonSize, ButtonStyleOverride,
    ButtonVariant as PlainButtonVariant, Typography,
};
use plainui::semantic::SemanticColor;
use plainui::style::{Style, StyleColor};
use plainui::tokens::Weight;

use crate::components::ROW_INSET;
use crate::plainui_theme::rgba_u32_to_hsla;
use crate::*;

fn email_disconnect_label_key(account_count: usize, client_id_changed: bool) -> &'static str {
    if account_count == 1 && !client_id_changed {
        "EmailDisconnectSingle"
    } else {
        "EmailDisconnect"
    }
}

fn email_advanced_toggle_label(open: bool) -> String {
    let arrow = if open { "▾" } else { "▸" };
    format!("{arrow} {}", loc::t(loc::Key::ThemeSectionAdvanced))
}

fn email_consent_button_height() -> f32 {
    fonts::control_min_height(48.0, TypeRole::Caption.spec().size_dip, 15.0)
}

fn email_consent_button_border_color(t: &UiTheme, focused: bool) -> u32 {
    if focused { t.focus_indicator } else { t.border }
}

fn email_consent_action_button(
    id: impl Into<gpui::ElementId>,
    t: &UiTheme,
    label: impl Into<SharedString>,
    focus_handle: FocusHandle,
    focused: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> Button {
    let height = email_consent_button_height();
    let border_color = email_consent_button_border_color(t, focused);
    let focus_indicator = t.focus_indicator;
    Button::with_id(id, label)
        .variant(PlainButtonVariant::Secondary)
        .size(PlainButtonSize::Md)
        .full_width(true)
        .focus_handle(focus_handle)
        .style_override(ButtonStyleOverride {
            border_color: Some(rgba_u32_to_hsla(border_color)),
            hover_background: Some(rgba_u32_to_hsla(t.surface_hover)),
            ..ButtonStyleOverride::default()
        })
        .style(
            Style::new()
                .h(height)
                .min_h(height)
                .px(12.0)
                .py(14.0)
                .rounded(10.0)
                .font_size(fonts::scaled_role_size(TypeRole::Caption))
                .border_width(if focused { 2.0 } else { t.border_width }),
        )
        .focus(move |s| {
            s.border_width(2.0)
                .border_color(StyleColor::Custom(rgba_u32_to_hsla(focus_indicator)))
        })
        .on_click(on_click)
}

impl SettingsView {
    fn refresh_email_account_summary(&mut self) {
        if self.isolated_preview {
            self.email_credentials_present = false;
            self.email_accounts.clear();
            self.email_client_id_changed = false;
            self.email_status = Some(loc::t(loc::Key::EmailNotConnected).to_owned());
            return;
        }
        self.email_credentials_present = widgets::telemetry::outlook_credentials_present()
            || widgets::telemetry::gmail_credentials_present();
        let client_id = self.settings.email_client_id();
        let google_client_id = self.settings.google_email_client_id();
        if client_id.is_empty() && google_client_id.is_empty() {
            self.email_accounts.clear();
            self.email_client_id_changed = false;
            self.email_status = Some(loc::t(loc::Key::EmailClientIdMissing).to_owned());
            return;
        }

        match widgets::telemetry::connected_email_accounts(&client_id, &google_client_id) {
            Ok(accounts) => {
                self.email_status = accounts
                    .is_empty()
                    .then(|| loc::t(loc::Key::EmailNotConnected).to_owned());
                self.email_accounts = accounts;
                self.email_client_id_changed = false;
            }
            Err(state) => {
                self.email_accounts.clear();
                self.email_client_id_changed =
                    state == widgets::telemetry::EmailActivityState::ClientIdChanged;
                self.email_status =
                    Some(loc::t(widgets::email_activity_state_key(state)).to_owned());
            }
        }
    }

    fn edit_email_client_id(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.email_connecting || self.settings_unreadable.is_some() {
            return;
        }
        let current = self.settings.custom_email_client_id().unwrap_or_default();
        let title = loc::t(loc::Key::EmailClientId);
        let hint = loc::t(loc::Key::EmailClientIdDescription);
        let is_dark = self.is_dark();
        let owner = Self::window_hwnd(window);
        run_modal_then(
            cx,
            move || prompt::ask_name(owner, is_dark, title, hint, &current),
            move |this, entered, cx| {
                let Some(entered) = entered else {
                    return;
                };
                let value = entered.trim();
                if value.is_empty() {
                    if this.settings.custom_email_client_id().is_none() {
                        return;
                    }
                    this.settings.clear_email_client_id();
                } else {
                    let Some(client_id) = settings::normalized_microsoft_client_id(value) else {
                        this.email_status = Some(loc::t(loc::Key::EmailClientIdInvalid).to_owned());
                        cx.notify();
                        return;
                    };
                    if this.settings.custom_email_client_id().as_ref() == Some(&client_id) {
                        return;
                    }
                    this.settings.set_email_client_id(client_id);
                }

                this.settings.mark_email_credentials_changed();
                this.refresh_email_account_summary();
                this.auto_save(cx);
                cx.notify();
            },
        );
    }

    fn edit_google_email_client_id(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.email_connecting || self.settings_unreadable.is_some() {
            return;
        }
        let current = self
            .settings
            .custom_google_email_client_id()
            .unwrap_or_default();
        let title = loc::t(loc::Key::GoogleEmailClientId);
        let hint = loc::t(loc::Key::GoogleEmailClientIdDescription);
        let is_dark = self.is_dark();
        let owner = Self::window_hwnd(window);
        run_modal_then(
            cx,
            move || prompt::ask_name(owner, is_dark, title, hint, &current),
            move |this, entered, cx| {
                let Some(entered) = entered else {
                    return;
                };
                let value = entered.trim();
                if value.is_empty() {
                    if this.settings.custom_google_email_client_id().is_none() {
                        return;
                    }
                    this.settings.clear_google_email_client_id();
                } else {
                    let Some(client_id) = settings::normalized_google_client_id(value) else {
                        this.email_status =
                            Some(loc::t(loc::Key::GoogleEmailClientIdInvalid).to_owned());
                        cx.notify();
                        return;
                    };
                    if this.settings.custom_google_email_client_id().as_ref() == Some(&client_id) {
                        return;
                    }
                    this.settings.set_google_email_client_id(client_id);
                }

                this.settings.mark_email_credentials_changed();
                this.refresh_email_account_summary();
                this.auto_save(cx);
                cx.notify();
            },
        );
    }

    fn connect_gmail_account_flow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.isolated_preview || self.email_connecting || self.settings_unreadable.is_some() {
            return;
        }
        let client_id = self.settings.google_email_client_id();
        let Some(client_id) = settings::normalized_google_client_id(&client_id) else {
            self.edit_google_email_client_id(window, cx);
            return;
        };
        self.email_connect_focus.focus(window, cx);
        self.email_connecting = true;
        self.email_status = Some(loc::t(loc::Key::EmailConnecting).to_owned());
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
                        view.settings.mark_email_credentials_changed();
                        view.auto_save(cx);
                        view.refresh_email_account_summary();
                        view.email_status = None;
                        view.email_accounts
                            .retain(|existing| existing.id != account.id);
                        view.email_accounts.push(account);
                    }
                    Err(state) => {
                        view.refresh_email_account_summary();
                        view.email_status =
                            Some(loc::t(widgets::email_activity_state_key(state)).to_owned());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn begin_email_connection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.isolated_preview || self.email_connecting || self.settings_unreadable.is_some() {
            return;
        }
        if self.email_client_id_changed {
            self.email_status = Some(loc::t(loc::Key::EmailClientIdChanged).to_owned());
            cx.notify();
            return;
        }
        let client_id = self.settings.email_client_id();
        if settings::normalized_microsoft_client_id(&client_id).is_none() {
            self.edit_email_client_id(window, cx);
            return;
        }
        self.email_consent_open = true;
        self.email_consent_cancel_focus.focus(window, cx);
        cx.notify();
    }

    fn connect_email_account(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.isolated_preview || self.email_connecting || self.settings_unreadable.is_some() {
            return;
        }
        let client_id = self.settings.email_client_id();
        let Some(client_id) = settings::normalized_microsoft_client_id(&client_id) else {
            self.email_consent_open = false;
            self.email_status = Some(loc::t(loc::Key::EmailClientIdMissing).to_owned());
            cx.notify();
            return;
        };

        self.email_consent_open = false;
        self.email_connect_focus.focus(window, cx);
        self.email_connecting = true;
        self.email_status = Some(loc::t(loc::Key::EmailConnecting).to_owned());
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
                        view.settings.mark_email_credentials_changed();
                        view.auto_save(cx);
                        view.refresh_email_account_summary();
                        view.email_status = None;
                        view.email_accounts
                            .retain(|existing| existing.id != account.id);
                        view.email_accounts.push(account);
                    }
                    Err(state) => {
                        view.refresh_email_account_summary();
                        view.email_status =
                            Some(loc::t(widgets::email_activity_state_key(state)).to_owned());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn disconnect_email_accounts(&mut self, cx: &mut Context<Self>) {
        if self.isolated_preview || self.email_connecting || self.settings_unreadable.is_some() {
            return;
        }
        let outlook_ok = widgets::telemetry::disconnect_outlook_accounts();
        let gmail_ok = widgets::telemetry::disconnect_gmail_accounts();
        if !outlook_ok || !gmail_ok {
            self.email_status = Some(loc::t(loc::Key::EmailFailed).to_owned());
            cx.notify();
            return;
        }
        self.email_accounts.clear();
        self.email_credentials_present = false;
        self.email_client_id_changed = false;
        self.settings.set_hidden_email_accounts(Vec::new());
        self.settings.mark_email_credentials_changed();
        self.email_status = Some(loc::t(loc::Key::EmailNotConnected).to_owned());
        self.auto_save(cx);
        cx.notify();
    }

    pub(crate) fn render_email_drawer(
        &self,
        t: &UiTheme,
        _window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let writable = self.settings_unreadable.is_none() && !self.isolated_preview;
        let gmail_connect_button =
            Button::with_id("gmail-account-connect", loc::t(loc::Key::EmailConnectGmail))
                .variant(PlainButtonVariant::Secondary)
                .size(PlainButtonSize::Md)
                .disabled(!writable || self.email_connecting)
                .style_override(crate::plainui_theme::secondary_button_override(t))
                .on_click(
                    cx.listener(|this, _, window, cx| this.connect_gmail_account_flow(window, cx)),
                );
        let connect_enabled = writable && !self.email_connecting && !self.email_client_id_changed;
        let connect_button =
            Button::with_id("email-account-connect", loc::t(loc::Key::EmailConnect))
                .variant(PlainButtonVariant::Solid)
                .size(PlainButtonSize::Md)
                .disabled(!connect_enabled)
                .focus_handle(self.email_connect_focus.clone())
                // PlainUI keeps a disabled button with an explicit focus handle in the
                // tab order; drop it so Tab skips the inactive Connect button.
                .customize(move |element| {
                    if connect_enabled {
                        element
                    } else {
                        element.tab_stop(false)
                    }
                })
                .on_click(
                    cx.listener(|this, _, window, cx| this.begin_email_connection(window, cx)),
                );
        let disconnect_button = Button::with_id(
            "email-account-disconnect",
            loc::t(email_disconnect_label_key(
                self.email_accounts.len(),
                self.email_client_id_changed,
            )),
        )
        .variant(PlainButtonVariant::Secondary)
        .size(PlainButtonSize::Md)
        .disabled(!(writable && self.email_credentials_present && !self.email_connecting))
        .style_override(crate::plainui_theme::secondary_button_override(t))
        .on_click(cx.listener(|this, _, _, cx| this.disconnect_email_accounts(cx)));
        let account_controls = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(px(6.0))
            .child(gmail_connect_button)
            .child(connect_button)
            .when(self.email_credentials_present, |row| {
                row.child(disconnect_button)
            });
        let account_description = if let Some(status) = &self.email_status {
            status.clone()
        } else if !self.email_accounts.is_empty() {
            loc::t(loc::Key::EmailConnectedAccounts.arg(&self.email_accounts.len().to_string()))
        } else {
            loc::t(loc::Key::EmailNotConnected).to_owned()
        };
        let mut rows = if self.page == SettingsPage::AiAccounts {
            vec![
                self.setting_row(
                    None,
                    t,
                    Some("\u{E77B}"),
                    loc::t(loc::Key::GitHubActivityAccount),
                    Some(account_description.into()),
                    account_controls,
                    SettingRowLayout::Inline,
                )
                .into_any_element(),
            ]
        } else {
            vec![self.account_link_row("email", loc::t(loc::Key::WidgetEmail).to_owned(), t, cx)]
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
                            None,
                            div(),
                            SettingRowLayout::Inline,
                        ))
                        .into_any_element(),
                );
            }
            let advanced_toggle = Button::with_id(
                "email-advanced",
                email_advanced_toggle_label(self.email_advanced_open),
            )
            .variant(PlainButtonVariant::Secondary)
            .size(PlainButtonSize::Md)
            .style_override(crate::plainui_theme::secondary_button_override(t))
            .on_click(cx.listener(|this, _, _, cx| {
                this.email_advanced_open = !this.email_advanced_open;
                cx.notify();
            }));
            rows.push(
                div()
                    .w_full()
                    .px(px(ROW_INSET))
                    .py(px(10.0))
                    .flex()
                    .items_center()
                    .child(advanced_toggle)
                    .into_any_element(),
            );
            if self.email_advanced_open {
                let client_id = self.settings.custom_email_client_id();
                let client_id_description = if client_id.is_none() {
                    loc::t(loc::Key::EmailClientIdDescription)
                } else {
                    loc::t(loc::Key::EmailClientIdConfigured)
                };
                let client_id_button = Button::with_id(
                    "email-client-id-configure",
                    loc::t(loc::Key::EmailConfigureClientId),
                )
                .variant(PlainButtonVariant::Secondary)
                .size(PlainButtonSize::Md)
                .disabled(!writable || self.email_connecting)
                .style_override(crate::plainui_theme::secondary_button_override(t))
                .on_click(cx.listener(|this, _, window, cx| this.edit_email_client_id(window, cx)));
                let google_client_id = self.settings.custom_google_email_client_id();
                let google_client_id_description = if google_client_id.is_none() {
                    loc::t(loc::Key::GoogleEmailClientIdDescription)
                } else {
                    loc::t(loc::Key::EmailClientIdConfigured)
                };
                let google_client_id_button = Button::with_id(
                    "google-email-client-id-configure",
                    loc::t(loc::Key::EmailConfigureClientId),
                )
                .variant(PlainButtonVariant::Secondary)
                .size(PlainButtonSize::Md)
                .disabled(!writable || self.email_connecting)
                .style_override(crate::plainui_theme::secondary_button_override(t))
                .on_click(
                    cx.listener(|this, _, window, cx| this.edit_google_email_client_id(window, cx)),
                );

                rows.extend([
                    self.setting_row(
                        None,
                        t,
                        Some("\u{E8D7}"),
                        loc::t(loc::Key::EmailClientId),
                        Some(client_id_description.into()),
                        client_id_button,
                        SettingRowLayout::Inline,
                    )
                    .into_any_element(),
                    self.setting_row(
                        None,
                        t,
                        Some("\u{E8D7}"),
                        loc::t(loc::Key::GoogleEmailClientId),
                        Some(google_client_id_description.into()),
                        google_client_id_button,
                        SettingRowLayout::Inline,
                    )
                    .into_any_element(),
                ]);
            }
        }

        if self.page != SettingsPage::AiAccounts {
            let refresh_options = [5_u32, 15, 30, 60]
                .into_iter()
                .map(|minutes| {
                    (
                        loc::t(loc::Key::MinutesShort.arg(&minutes.to_string())),
                        minutes,
                    )
                })
                .collect();
            rows.push(
                self.setting_row(
                    None,
                    t,
                    Some("\u{E895}"),
                    loc::t(loc::Key::GitHubActivityRefresh),
                    Some(loc::t(loc::Key::EmailRefreshDescription).into()),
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
                    loc::t(loc::Key::EmailUnreadOnly),
                    Some(loc::t(loc::Key::EmailUnreadOnlyDescription).into()),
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
                    loc::t(loc::Key::EmailPreviewsUnavailable),
                    Some(loc::t(loc::Key::EmailPreviewsUnavailableDescription).into()),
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
        // Keep the modal shell owned by SettingsView rather than PlainUI's
        // `AlertDialog` (`AnchoredLayer`): PlainUI 33bd15b captures Escape/Tab on the
        // window with a 150 ms exit fade and does not expose per-button `FocusHandle`s
        // for `email_consent_cancel_focus` / `email_consent_continue_focus`.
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
                        Typography::new("Outlook")
                            .weight(Weight::Medium)
                            .color(SemanticColor::Foreground)
                            .style(
                                Style::new()
                                    .font_size(fonts::scaled_role_size(TypeRole::Body))
                                    .line_height(fonts::scaled_role_line_height(TypeRole::Body)),
                            ),
                    ),
            );
        let modal = modal.child(
            div().flex_shrink_0().mt(px(10.0)).child(
                Typography::title(loc::t(loc::Key::EmailConsentTitle))
                    .weight(Weight::SemiBold)
                    .color(SemanticColor::Foreground)
                    .style(
                        Style::new()
                            .font_size(fonts::scaled_role_size(TypeRole::SectionTitle))
                            .line_height(fonts::scaled_role_line_height(TypeRole::SectionTitle)),
                    ),
            ),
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
                .on_scroll(|_, _, cx| cx.refresh_windows())
                .mt(px(5.0))
                .flex()
                .flex_col()
                .gap(px(14.0))
                .child(
                    Typography::new(loc::t(loc::Key::EmailConsentBody))
                        .color(SemanticColor::Foreground)
                        .style(
                            Style::new()
                                .font_size(fonts::scaled_role_size(TypeRole::Caption))
                                .line_height(fonts::scaled_role_line_height(TypeRole::Caption)),
                        ),
                )
                .child(
                    Typography::caption(loc::t(loc::Key::EmailPreviewsUnavailableDescription))
                        .style(
                            Style::new()
                                .font_size(fonts::scaled_role_size(TypeRole::Caption))
                                .line_height(fonts::scaled_role_line_height(TypeRole::Caption)),
                        ),
                ),
        );
        let cancel_focused = self.email_consent_cancel_focus.is_focused(window);
        let continue_focused = self.email_consent_continue_focus.is_focused(window);
        let footer = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(email_consent_action_button(
                "email-consent-cancel",
                t,
                loc::t(loc::Key::Cancel),
                self.email_consent_cancel_focus.clone(),
                cancel_focused,
                cx.listener(|this, _, window, cx| {
                    this.email_consent_open = false;
                    this.email_connect_focus.focus(window, cx);
                    cx.notify();
                }),
            ))
            .child(email_consent_action_button(
                "email-consent-continue",
                t,
                loc::t(loc::Key::EmailConsentContinue),
                self.email_consent_continue_focus.clone(),
                continue_focused,
                cx.listener(|this, _, window, cx| this.connect_email_account(window, cx)),
            ));
        let modal = modal
            .child(footer)
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            });
        // Kept as a custom shell rather than PlainUI's `Dialog`: the PlainUI 33bd15b
        // backdrop is a square full-window scrim, while this one follows the
        // settings window's rounded corners; its modal Tab capture would replace
        // the cancel -> continue -> body cycle the root view drives; and its fixed
        // surface padding, title row and 150 ms exit fade would change the layout.
        Some(
            div()
                .id("email-consent-backdrop")
                .absolute()
                .inset_0()
                // Without a hitbox the scrim is paint-only and clicks fall through to
                // the Settings controls behind the modal.
                .occlude()
                .rounded(px(settings_corner_radius(window_chrome::is_windows_11())))
                .flex()
                .items_center()
                .justify_center()
                .bg(rgba(crate::components::modal_scrim(
                    t,
                    ModalScrim::Panel.alpha(),
                )))
                .child(modal)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn email_consent_button_tracks_focus_border_and_dialog_min_height() {
        let theme = UiTheme::new(true);
        assert_eq!(
            email_consent_button_border_color(&theme, true),
            theme.focus_indicator
        );
        assert_eq!(
            email_consent_button_border_color(&theme, false),
            theme.border
        );
        assert!(email_consent_button_height() >= 48.0);
    }

    #[test]
    fn email_disconnect_label_uses_singular_for_one_valid_account() {
        assert_eq!(
            email_disconnect_label_key(1, false),
            "EmailDisconnectSingle"
        );
        assert_eq!(email_disconnect_label_key(0, false), "EmailDisconnect");
        assert_eq!(email_disconnect_label_key(2, false), "EmailDisconnect");
        assert_eq!(email_disconnect_label_key(1, true), "EmailDisconnect");
    }

    #[test]
    fn email_advanced_toggle_label_reflects_collapsed_and_expanded_state() {
        let collapsed = email_advanced_toggle_label(false);
        let expanded = email_advanced_toggle_label(true);
        assert!(collapsed.starts_with('▸'));
        assert!(expanded.starts_with('▾'));
    }
}
