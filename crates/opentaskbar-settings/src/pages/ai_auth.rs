// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]

use crate::components::setting_section;
use crate::*;

impl SettingsView {
    pub(crate) fn open_account_provider(&mut self, provider: &'static str, cx: &mut Context<Self>) {
        self.finish_stepper_edit(cx);
        self.clear_search();
        self.open_dropdown = None;
        self.highlight_row = None;
        // Widget links can target an offscreen account. Direct clicks in the list
        // already have a visible target and must preserve the list's position.
        self.scroll_anchor = (self.page != SettingsPage::AiAccounts)
            .then(|| ScrollAnchor::for_handle(self.account_list_scroll.clone()));
        self.page = SettingsPage::AiAccounts;
        self.selected_account_provider = provider;
        self.scroll_handle.set_offset(gpui::point(px(0.0), px(0.0)));
        cx.notify();
    }

    /// Account settings use one provider selector so only the selected credential controls
    /// are shown at a time.
    pub(crate) fn render_ai_accounts(
        &self,
        t: &UiTheme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> (AnyElement, Vec<AnyElement>) {
        let mut providers: Vec<(&'static str, &'static str, String)> =
            widgets::telemetry::AI_PROVIDERS
                .iter()
                .map(|meta| ("WidgetCategoryAi", meta.id, meta.name.to_owned()))
                .collect();
        providers.push((
            "WidgetCategoryDeveloper",
            "github",
            loc::t("SearchLabelGitHub"),
        ));
        for widget in widgets::telemetry::DeveloperWidget::ALL {
            if matches!(
                widget,
                widgets::telemetry::DeveloperWidget::GitHubNotifications
                    | widgets::telemetry::DeveloperWidget::GitHubActivity
                    | widgets::telemetry::DeveloperWidget::GitHubOverview
            ) {
                continue;
            }
            providers.push((
                "WidgetCategoryDeveloper",
                widget.id(),
                opentaskbar_widgets_ui::widget_name(widget.id()),
            ));
        }
        for meta in widgets::telemetry::ANALYTICS_PROVIDERS {
            providers.push(("AccountAnalytics", meta.id, meta.name.to_owned()));
        }
        for provider in [
            "email",
            "calendar",
            "social_youtube",
            "social_instagram",
            "social_x",
            "stockmarket",
        ] {
            let category = match provider {
                "calendar" | "email" => "WidgetCategoryProductivity",
                "stockmarket" => "WidgetCategoryFinance",
                _ => "AccountSocial",
            };
            providers.push((
                category,
                provider,
                opentaskbar_widgets_ui::widget_name(provider),
            ));
        }
        let selected = providers
            .iter()
            .find(|(_, id, _)| *id == self.selected_account_provider)
            .unwrap_or(&providers[1]);
        let is_dark = self.resolve_is_dark();
        let hover = t.surface_hover;
        let choices = div().w_full().flex().flex_col().gap(px(4.0)).children(
            providers
                .iter()
                .enumerate()
                .map(|(index, (category, id, name))| {
                    let header = (index == 0 || providers[index - 1].0 != *category).then(|| {
                        div()
                            .pl(px(9.0))
                            .pt(px(if index == 0 { 0.0 } else { 16.0 }))
                            .pb(px(6.0))
                            .text_size(px(fonts::scaled_role_size(
                                opentaskbar_design::tokens::TypeRole::Compact,
                            )))
                            .text_color(rgba(t.text_secondary))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(loc::t(category))
                    });
                    let provider_id = *id;
                    let active = selected.1 == provider_id;
                    let icon_id = if provider_id == "github" {
                        "githubactivity"
                    } else {
                        provider_id
                    };
                    let row = apply_focus_ring(
                        div()
                            .id(SharedString::from(format!("account-provider-{id}")))
                            .tab_index(0)
                            .cursor_pointer()
                            .w_full()
                            .flex_shrink_0()
                            .min_h(px(42.0))
                            .flex()
                            .items_center()
                            .gap(px(9.0))
                            .px(px(9.0))
                            .py(px(6.0))
                            .rounded(px(8.0))
                            .border_1()
                            .border_color(rgba(if active { t.accent } else { 0 }))
                            .bg(rgba(if active { t.accent_soft } else { 0 }))
                            .when(!active, |row| row.hover(move |style| style.bg(rgba(hover)))),
                        t,
                        FocusPolicy::FocusVisible,
                    )
                    .when(active && self.highlight_row.is_none(), |row| {
                        row.anchor_scroll(self.scroll_anchor.clone())
                    })
                    .child(widget_card_icon(icon_id, &self.settings, t, is_dark))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(fonts::scaled_role_size(
                                opentaskbar_design::tokens::TypeRole::Control,
                            )))
                            .font_weight(if active {
                                gpui::FontWeight::SEMIBOLD
                            } else {
                                gpui::FontWeight::MEDIUM
                            })
                            .child(name.clone()),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_account_provider(provider_id, cx);
                    }));
                    div().w_full().flex_shrink_0().children(header).child(row)
                }),
        );
        let rows = if selected.1 == "github" {
            self.render_github_activity_account_rows(t, window, cx)
        } else if let Some(widget) = widgets::telemetry::DeveloperWidget::from_id(selected.1) {
            self.render_developer_drawer(widget, t, window, cx)
        } else if widgets::telemetry::analytics_provider_meta(selected.1).is_some() {
            self.render_analytics_provider_drawer(selected.1, t, window, cx)
        } else if selected.1 == "email" {
            self.render_email_drawer(t, window, cx)
        } else if selected.1 == "calendar" {
            self.render_calendar_drawer(t, window, cx)
        } else if selected.1 == "social_youtube" {
            self.render_social_widget_drawer(selected.1, t, window, cx)
        } else if matches!(selected.1, "social_instagram" | "social_x") {
            let mut rows = self.render_social_follower_drawer(selected.1, t, window, cx);
            rows.extend(self.render_social_widget_drawer(selected.1, t, window, cx));
            rows
        } else if selected.1 == "stockmarket" {
            self.render_stock_market_account_rows(t, window, cx)
        } else {
            self.render_ai_provider_account_rows(selected.1, t, window, cx)
        };
        let content = setting_section(selected.2.clone(), rows);

        (choices.into_any_element(), vec![content])
    }
}
