//! Inline Settings drawer rows for Finance / Revenue widgets.
//!
//! API keys and tokens are masked in the UI and saved exclusively to OpenTaskbar's Windows DPAPI
//! secret store (never plaintext in `settings.json`). Non-secret configuration (`finance_monthly_goal_usd`
//! and `shopify_store_domain`) is validated before saving to `DockSettings`.

use opentaskbar_core::settings::{
    DEFAULT_FINANCE_MONTHLY_GOAL_USD, is_valid_shopify_store_domain, normalize_shopify_store_domain,
};

use crate::ui::settings::*;
use crate::widgets::telemetry::{self, FinanceWidget};

pub(crate) const FINANCE_CONFIG_FIELDS: [&str; 2] =
    ["finance_monthly_goal_usd", "shopify_store_domain"];

/// Every Finance setting target row ID registered in `settings_search.rs` and rendered by `setting_row`.
///
/// Pack 7 retired all `fin_*` widgets from the catalog, so no finance
/// setting rows are rendered or searchable anymore. The telemetry types
/// and DPAPI secret keys stay for backward-compatible settings loading.
pub(crate) fn finance_setting_target_ids() -> Vec<&'static str> {
    Vec::new()
}

#[derive(Clone, Copy)]
enum FinanceField {
    Secret {
        widget: FinanceWidget,
        key: &'static str,
        label: &'static str,
    },
    MonthlyGoal,
    ShopifyDomain,
}

impl FinanceField {
    const fn key(self) -> &'static str {
        match self {
            Self::Secret { key, .. } => key,
            Self::MonthlyGoal => FINANCE_CONFIG_FIELDS[0],
            Self::ShopifyDomain => FINANCE_CONFIG_FIELDS[1],
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Secret { label, .. } => label,
            Self::MonthlyGoal => "FinanceMonthlyGoal",
            Self::ShopifyDomain => "FinanceShopifyDomain",
        }
    }

    const fn icon_glyph(self) -> &'static str {
        match self {
            Self::Secret { .. } => "\u{E8D7}",
            Self::MonthlyGoal => "\u{E8C7}",
            Self::ShopifyDomain => "\u{E774}",
        }
    }

    fn placeholder(self, settings: &DockSettings) -> String {
        match self {
            Self::Secret { key, .. } if telemetry::has_dpapi_secret(key) => {
                loc::t("AiUsageApiKeySaved")
            }
            Self::MonthlyGoal => format!("${:.0}", settings.finance_monthly_goal_usd),
            Self::ShopifyDomain if !settings.shopify_store_domain.is_empty() => {
                settings.shopify_store_domain.clone()
            }
            Self::ShopifyDomain => "shop.myshopify.com".to_owned(),
            Self::Secret { .. } => loc::t(self.label()),
        }
    }

    fn normalized(self, value: &str) -> String {
        match self {
            Self::ShopifyDomain => normalize_shopify_store_domain(value),
            _ => value.trim().to_owned(),
        }
    }

    fn valid(self, value: &str) -> bool {
        match self {
            Self::Secret { .. } => telemetry::valid_finance_secret(value),
            Self::MonthlyGoal => telemetry::parse_finance_goal_usd(value).is_some(),
            Self::ShopifyDomain => is_valid_shopify_store_domain(value),
        }
    }

    fn invalid_message(self) -> String {
        match self {
            Self::Secret { .. } => loc::t("FinanceInvalidInput"),
            Self::MonthlyGoal => loc::t("FinanceInvalidGoal"),
            Self::ShopifyDomain => loc::t("FinanceInvalidShopifyDomain"),
        }
    }

    fn has_saved_value(self, settings: &DockSettings) -> bool {
        match self {
            Self::Secret { key, .. } => telemetry::has_dpapi_secret(key),
            Self::MonthlyGoal => {
                (settings.finance_monthly_goal_usd - DEFAULT_FINANCE_MONTHLY_GOAL_USD).abs() > 0.01
            }
            Self::ShopifyDomain => !settings.shopify_store_domain.is_empty(),
        }
    }
}

impl SettingsView {
    pub(crate) fn render_finance_account_rows(
        &self,
        widget: FinanceWidget,
        t: &UiTheme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(key) = widget.secret_key() else {
            return Vec::new();
        };
        let label = if widget == FinanceWidget::Shopify {
            "FinanceShopifyToken"
        } else {
            "AiUsageApiKeyLabel"
        };
        vec![
            self.render_finance_field(FinanceField::Secret { widget, key, label }, t, window, cx)
                .into_any_element(),
        ]
    }

    pub(super) fn render_finance_drawer(
        &self,
        widget: FinanceWidget,
        t: &UiTheme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        if widget == FinanceWidget::TotalRevenue {
            rows.push(self.render_finance_field(FinanceField::MonthlyGoal, t, window, cx));
        }
        if widget == FinanceWidget::Shopify {
            rows.push(self.render_finance_field(FinanceField::ShopifyDomain, t, window, cx));
        }
        if widget.secret_key().is_some() {
            rows.push(self.account_link_row(
                widget.id(),
                crate::widgets::widget_name(widget.id()),
                t,
                cx,
            ));
        }
        rows
    }

    fn render_finance_field(
        &self,
        field: FinanceField,
        t: &UiTheme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = field.key();
        let label = field.label();
        let masked = matches!(field, FinanceField::Secret { .. });
        let raw_buf = self.text_field_ref(ActiveTextField::WidgetInput(key)).0;
        let normalized = field.normalized(raw_buf);
        let has_draft = !raw_buf.trim().is_empty();
        let draft_valid = has_draft && field.valid(&normalized);
        let has_saved = field.has_saved_value(&self.settings);

        let desc = if has_draft && !draft_valid {
            field.invalid_message()
        } else {
            loc::t("FinancePollingHelp")
        };

        let controls = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(px(6.0))
            .child(self.render_widget_text_field(
                key,
                field.placeholder(&self.settings),
                masked,
                t,
                window,
                cx,
            ))
            .child(button_with_state(
                SharedString::from(format!("fin-save-{key}")),
                t,
                loc::t("AiUsageApiKeySave"),
                ButtonVariant::Primary,
                draft_valid,
                cx.listener(move |this, _, _, cx| {
                    let current = this
                        .widget_input_buffers
                        .get(key)
                        .map(|s| field.normalized(s))
                        .unwrap_or_default();
                    if !field.valid(&current) {
                        cx.notify();
                        return;
                    }
                    match field {
                        FinanceField::Secret {
                            widget,
                            key: secret_key,
                            ..
                        } => {
                            if telemetry::save_dpapi_secret(secret_key, &current) {
                                this.widget_input_buffers.remove(key);
                                this.widget_input_selections.remove(key);
                                telemetry::invalidate_finance_cache(widget);
                                notify_docks_reload();
                            }
                        }
                        FinanceField::MonthlyGoal => {
                            if let Some(goal) = telemetry::parse_finance_goal_usd(&current) {
                                this.settings.finance_monthly_goal_usd = goal;
                                this.widget_input_buffers.remove(key);
                                this.widget_input_selections.remove(key);
                                this.auto_save(cx);
                            }
                        }
                        FinanceField::ShopifyDomain => {
                            this.settings.shopify_store_domain = current;
                            this.widget_input_buffers.remove(key);
                            this.widget_input_selections.remove(key);
                            telemetry::invalidate_finance_cache(FinanceWidget::Shopify);
                            this.auto_save(cx);
                        }
                    }
                    cx.notify();
                }),
            ))
            .child(button_with_state(
                SharedString::from(format!("fin-clear-{key}")),
                t,
                loc::t("AiUsageApiKeyClear"),
                ButtonVariant::DangerSubtle,
                has_saved || has_draft,
                cx.listener(move |this, _, _, cx| {
                    this.widget_input_buffers.remove(key);
                    this.widget_input_selections.remove(key);
                    match field {
                        FinanceField::Secret {
                            widget,
                            key: secret_key,
                            ..
                        } => {
                            telemetry::clear_dpapi_secret(secret_key);
                            telemetry::invalidate_finance_cache(widget);
                            notify_docks_reload();
                        }
                        FinanceField::MonthlyGoal => {
                            this.settings.finance_monthly_goal_usd =
                                DEFAULT_FINANCE_MONTHLY_GOAL_USD;
                            this.auto_save(cx);
                        }
                        FinanceField::ShopifyDomain => {
                            this.settings.shopify_store_domain.clear();
                            telemetry::invalidate_finance_cache(FinanceWidget::Shopify);
                            this.auto_save(cx);
                        }
                    }
                    cx.notify();
                }),
            ));

        self.setting_row(
            Some(key),
            t,
            Some(field.icon_glyph()),
            loc::t(label),
            Some(desc.into()),
            controls,
            SettingRowLayout::Inline,
        )
    }
}
