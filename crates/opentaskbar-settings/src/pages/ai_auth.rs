// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]

use crate::components::setting_section;
use crate::*;

pub(crate) fn provider_button(
    t: &UiTheme,
    id: &str,
    name: String,
    active: bool,
    anchor: Option<ScrollAnchor>,
    icon: impl IntoElement,
    click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    use crate::plainui_theme::rgba_u32_to_hsla as paint;
    use plainui::components::{Button, ButtonStyleOverride};
    use plainui::style::Style;

    let border = if active { t.accent } else { 0 };
    let ring = if t.focus_visible {
        t.focus_indicator
    } else {
        border
    };
    let hover = paint(if active {
        t.accent_soft
    } else {
        t.surface_hover
    });
    Button::with_id(
        SharedString::from(format!("account-provider-{id}")),
        name.clone(),
    )
    .variant(plainui::components::ButtonVariant::Ghost)
    .full_width(true)
    .content_alignment(plainui::components::ContentAlignment::Start)
    .accessibility(plainui::accessibility::AccessibilityConfig::new().selected(Some(active)))
    .style_override(ButtonStyleOverride {
        background: Some(paint(if active { t.accent_soft } else { 0 })),
        foreground: Some(paint(t.text_primary)),
        border_color: Some(paint(border)),
        hover_background: Some(hover),
        active_background: Some(hover),
    })
    .style(
        Style::new()
            .h_auto()
            .px(9.0)
            .py(6.0)
            .rounded(8.0)
            .border_width(1.0),
    )
    .focus_style(
        Style::new()
            .border_width(1.0)
            .border_color(paint(ring).into()),
    )
    .customize(move |row| {
        row.flex_col()
            .items_stretch()
            .min_w_0()
            .flex_shrink_0()
            .min_h(px(42.0))
            .anchor_scroll(anchor.clone())
    })
    .content(
        div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(9.0))
            .child(div().flex_shrink_0().child(icon))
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
                    .child(name),
            ),
    )
    .on_click(click)
    .into_any_element()
}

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
            loc::t(loc::Key::SearchLabelGitHub).to_owned(),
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
            "social_youtube",
            "social_instagram",
            "social_x",
            "stockmarket",
        ] {
            let category = match provider {
                "email" => "WidgetCategoryProductivity",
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
            .cloned()
            .unwrap_or_else(|| providers[1].clone());
        let is_dark = self.resolve_is_dark();
        let choices = div().w_full().flex().flex_col().gap(px(4.0)).children(
            providers
                .iter()
                .enumerate()
                .map(|(index, (category, id, name))| {
                    let header = (index == 0 || providers[index - 1].0 != *category).then(|| {
                        let rtl = opentaskbar_ui::direction::direction().is_rtl();
                        div()
                            .when(!rtl, |d| d.pl(px(9.0)))
                            .when(rtl, |d| d.pr(px(9.0)))
                            .pt(px(if index == 0 { 0.0 } else { 16.0 }))
                            .pb(px(6.0))
                            .text_size(px(fonts::scaled_role_size(
                                opentaskbar_design::tokens::TypeRole::Compact,
                            )))
                            .text_color(rgba(t.text_secondary))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(loc::t(*category))
                    });
                    let provider_id = *id;
                    let active = selected.1 == provider_id;
                    let icon_id = if provider_id == "github" {
                        "githubactivity"
                    } else {
                        provider_id
                    };
                    let row = provider_button(
                        t,
                        provider_id,
                        name.clone(),
                        active,
                        self.scroll_anchor
                            .clone()
                            .filter(|_| active && self.highlight_row.is_none()),
                        widget_card_icon(icon_id, &self.settings, t, is_dark),
                        cx.listener(move |this, _, _, cx| {
                            this.open_account_provider(provider_id, cx);
                        }),
                    );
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
