// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
use crate::ui::settings::*;

impl SettingsView {
    /// Account settings use one provider selector so only the selected credential controls
    /// are shown at a time.
    pub(crate) fn render_ai_accounts(
        &self,
        t: &UiTheme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut providers: Vec<(&'static str, String)> = widgets::telemetry::AI_PROVIDERS
            .iter()
            .map(|meta| (meta.id, meta.name.to_owned()))
            .collect();
        providers.push(("github", loc::t("GitHubActivityAccount")));
        for widget in widgets::telemetry::DeveloperWidget::ALL {
            if matches!(
                widget,
                widgets::telemetry::DeveloperWidget::GitHubNotifications
                    | widgets::telemetry::DeveloperWidget::GitHubActivity
                    | widgets::telemetry::DeveloperWidget::GitHubOverview
            ) {
                continue;
            }
            providers.push((widget.id(), crate::widgets::widget_name(widget.id())));
        }
        for widget in widgets::telemetry::FinanceWidget::PROVIDERS {
            providers.push((widget.id(), crate::widgets::widget_name(widget.id())));
        }
        for meta in widgets::telemetry::ANALYTICS_PROVIDERS {
            providers.push((meta.id, meta.name.to_owned()));
        }
        for provider in [
            "email",
            "calendar",
            "social_youtube",
            "social_instagram",
            "social_x",
            "stockmarket",
        ] {
            providers.push((provider, crate::widgets::widget_name(provider)));
        }
        let selected = providers
            .iter()
            .find(|(id, _)| *id == self.selected_account_provider)
            .unwrap_or(&providers[1]);
        let choices =
            providers
                .iter()
                .fold(div().flex().flex_col().gap(px(4.0)), |list, (id, name)| {
                    let selected = self.selected_account_provider == *id;
                    let provider_id = *id;
                    list.child(button(
                        SharedString::from(format!("account-provider-{id}")),
                        t,
                        name.clone(),
                        if selected {
                            ButtonVariant::Primary
                        } else {
                            ButtonVariant::Secondary
                        },
                        cx.listener(move |this, _, _, cx| {
                            this.selected_account_provider = provider_id;
                            cx.notify();
                        }),
                    ))
                });
        let rows = if selected.0 == "github" {
            self.render_github_activity_account_rows(t, window, cx)
        } else if let Some(widget) = widgets::telemetry::DeveloperWidget::from_id(selected.0) {
            self.render_developer_drawer(widget, t, window, cx)
        } else if widgets::telemetry::analytics_provider_meta(selected.0).is_some() {
            self.render_analytics_provider_drawer(selected.0, t, window, cx)
        } else if let Some(widget) = widgets::telemetry::FinanceWidget::from_id(selected.0) {
            self.render_finance_account_rows(widget, t, window, cx)
        } else if selected.0 == "email" {
            self.render_email_drawer(t, window, cx)
        } else if selected.0 == "calendar" {
            self.render_calendar_drawer(t, window, cx)
        } else if selected.0 == "social_youtube" {
            self.render_social_widget_drawer(selected.0, t, window, cx)
        } else if matches!(selected.0, "social_instagram" | "social_x") {
            let mut rows = self.render_social_follower_drawer(selected.0, t, window, cx);
            rows.extend(self.render_social_widget_drawer(selected.0, t, window, cx));
            rows
        } else if selected.0 == "stockmarket" {
            self.render_stock_market_account_rows(t, window, cx)
        } else {
            self.render_ai_provider_account_rows(selected.0, t, window, cx)
        };
        let content = section_card(t, selected.1.clone(), rows);

        vec![
            div()
                .w_full()
                .flex()
                .items_start()
                .gap(px(14.0))
                .child(div().w(px(200.0)).flex_shrink_0().child(choices))
                .child(div().flex_1().min_w_0().child(content))
                .into_any_element(),
        ]
    }
}
