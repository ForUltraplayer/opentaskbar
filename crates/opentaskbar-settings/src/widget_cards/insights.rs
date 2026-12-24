use crate::*;
use opentaskbar_core::settings::{
    AlertDirection, AlertMarket, ClockAppearance, PriceAlert, WidgetInsight,
};
use plainui::components::{
    Button, ButtonSize as PlainButtonSize, ButtonVariant as PlainButtonVariant,
};

pub(crate) fn insights_for_widget(wid: &str) -> impl Iterator<Item = WidgetInsight> + '_ {
    WidgetInsight::ALL
        .into_iter()
        .filter(move |insight| insight.applies_to(wid))
}

/// Search anchor of an insight row. Price alerts appear under two widgets, so the
/// stock row needs its own id to keep search results unambiguous.
fn insight_row_id(wid: &str, insight: WidgetInsight) -> &'static str {
    match (wid, insight) {
        ("stockmarket", WidgetInsight::PriceAlerts) => "FinancePriceAlerts:Stock",
        _ => insight.key(),
    }
}

#[cfg(test)]
fn widget_has_insight_rows(wid: &str) -> bool {
    wid == "clock" || insights_for_widget(wid).next().is_some()
}

fn insight_glyph(insight: WidgetInsight) -> &'static str {
    match insight {
        WidgetInsight::ClockSecondHand => "\u{E916}",
        WidgetInsight::WeatherHourly => "\u{E753}",
        WidgetInsight::WeatherRainCountdown => "\u{E916}",
        WidgetInsight::StatsMiniGraphs => "\u{E9D2}",
        WidgetInsight::StatsTemperature => "\u{E9D9}",
        WidgetInsight::NetDailyUsage => "\u{E8AB}",
        WidgetInsight::NetLatency => "\u{EC4A}",
        WidgetInsight::WirelessParts => "\u{E850}",
        WidgetInsight::MediaCoverProgress => "\u{E790}",
        WidgetInsight::AiForecast => "\u{E9D2}",
        WidgetInsight::AiComparison => "\u{E99A}",
        WidgetInsight::CryptoCandles => "\u{E9D2}",
        WidgetInsight::PriceAlerts => "\u{EA8F}",
        WidgetInsight::GitHubContributions => "\u{E787}",
        WidgetInsight::ScreenTimeGoalRing => "\u{E916}",
        WidgetInsight::ScreenTimeTopApp => "\u{E9D9}",
        WidgetInsight::FocusStreak => "\u{E7C8}",
        WidgetInsight::FocusDailySessions => "\u{E787}",
        WidgetInsight::StorageHealth => "\u{EDA2}",
        WidgetInsight::StorageThroughput => "\u{EC4A}",
    }
}

fn clock_second_hand_enabled(settings: &DockSettings) -> bool {
    settings.clock_appearance.resolved() == ClockAppearance::AnalogDial
}

/// Ordered clock font choices: `None` (app default) first, an uninstalled stored
/// font kept visible next if present, then the installed system fonts.
fn clock_font_choices(
    installed_fonts: &[String],
    current: Option<&str>,
) -> Vec<(Option<String>, bool)> {
    let mut choices = Vec::with_capacity(installed_fonts.len() + 2);
    choices.push((None, current.is_none()));
    if let Some(stored) = current
        && !installed_fonts
            .iter()
            .any(|name| name.eq_ignore_ascii_case(stored))
    {
        choices.push((Some(stored.to_owned()), true));
    }
    for name in installed_fonts {
        let selected = current.is_some_and(|stored| stored.eq_ignore_ascii_case(name));
        choices.push((Some(name.clone()), selected));
    }
    choices
}

fn apply_latency_target_input(
    settings: &mut DockSettings,
    input: &str,
) -> Result<bool, &'static str> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        let changed = settings.latency_target().is_some();
        settings.set_latency_target(None);
        return Ok(changed);
    }
    let Some(valid) = settings::normalized_latency_target(trimmed) else {
        return Err("NetSpeedLatencyTargetInvalid");
    };
    let changed = settings.latency_target().as_deref() != Some(valid.as_str());
    settings.set_latency_target(Some(valid));
    Ok(changed)
}

fn format_price_alert(alert: &PriceAlert) -> String {
    let key = match alert.direction {
        AlertDirection::Above => "FinancePriceAlertAbove",
        AlertDirection::Below => "FinancePriceAlertBelow",
    };
    let price = alert.price.to_string();
    loc::t_fmt(key, &[&alert.symbol, &price])
}

fn add_price_alert(
    settings: &mut DockSettings,
    market: AlertMarket,
    input: &str,
) -> Result<bool, String> {
    let Some(alert) = PriceAlert::parse_input(market, input) else {
        return Err(loc::t("FinancePriceAlertInvalid").to_owned());
    };
    let mut alerts = settings.price_alerts();
    if alerts.iter().any(|existing| existing == &alert) {
        return Ok(false);
    }
    if alerts.len() >= DockSettings::PRICE_ALERTS_MAX {
        return Err(loc::t_fmt(
            "FinancePriceAlertLimit",
            &[&DockSettings::PRICE_ALERTS_MAX.to_string()],
        ));
    }
    alerts.push(alert);
    settings.set_price_alerts(&alerts);
    Ok(true)
}

pub(crate) fn remove_price_alert(settings: &mut DockSettings, target: &PriceAlert) -> bool {
    let mut alerts = settings.price_alerts();
    let before = alerts.len();
    alerts.retain(|existing| existing != target);
    if alerts.len() == before {
        return false;
    }
    settings.set_price_alerts(&alerts);
    true
}

impl SettingsView {
    pub(crate) fn render_insight_rows(
        &self,
        wid: &str,
        t: &UiTheme,
        _window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        for insight in insights_for_widget(wid) {
            let enabled = insight != WidgetInsight::ClockSecondHand
                || clock_second_hand_enabled(&self.settings);
            let switch_id = SharedString::from(format!("sw-insight-{wid}-{}", insight.key()));
            rows.push(self.setting_row(
                Some(insight_row_id(wid, insight)),
                t,
                Some(insight_glyph(insight)),
                loc::t(insight.key()),
                None,
                self.bool_switch_with_state(
                    switch_id,
                    t,
                    enabled,
                    BoolSwitchBinding::Extra {
                        key: insight.key().to_owned(),
                        default: false,
                    },
                    cx,
                ),
                SettingRowLayout::Inline,
            ));
        }

        if wid == "clock" {
            rows.push(self.render_clock_font_row(t, cx));
        }
        if wid == "netspeed" && self.settings.insight_enabled(WidgetInsight::NetLatency) {
            rows.push(self.render_latency_target_row(t, cx));
        }
        if let Some(market) = AlertMarket::from_widget_id(wid)
            && self.settings.insight_enabled(WidgetInsight::PriceAlerts)
        {
            rows.extend(self.render_price_alert_rows(wid, market, t, cx));
        }

        rows
    }

    fn render_clock_font_row(&self, t: &UiTheme, cx: &mut Context<Self>) -> AnyElement {
        let current = self.settings.clock_font_family();
        let choices = clock_font_choices(&self.installed_fonts, current.as_deref());
        let entity = cx.entity().downgrade();
        let options = choices
            .into_iter()
            .map(|(family, selected)| {
                let label = match &family {
                    Some(name) => SharedString::from(name.clone()),
                    None => SharedString::from(loc::t("ClockFontDefault")),
                };
                let entity = entity.clone();
                DropdownOption {
                    label,
                    flag_path: None,
                    glyph: None,
                    selected,
                    on_select: std::rc::Rc::new(move |_win, app| {
                        let family = family.clone();
                        let _ = entity.update(app, |this, cx| {
                            this.open_dropdown = None;
                            this.settings.set_clock_font_family(family);
                            this.auto_save(cx);
                        });
                    }),
                }
            })
            .collect();

        self.setting_row(
            Some("ClockFontFamily"),
            t,
            Some("\u{E8D2}"),
            loc::t("ClockFontFamily"),
            None,
            self.make_dropdown("clock-font-family", t, options, cx),
            SettingRowLayout::Inline,
        )
    }

    fn render_latency_target_row(&self, t: &UiTheme, cx: &mut Context<Self>) -> AnyElement {
        let current = self.settings.latency_target();
        let display = current
            .clone()
            .unwrap_or_else(|| loc::t("NetSpeedLatencyTargetRouter").to_owned());
        let writable = self.settings_unreadable.is_none();
        let mut controls = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .text_size(px(fonts::scaled_role_size(
                        opentaskbar_design::tokens::TypeRole::Caption,
                    )))
                    .text_color(rgba(t.text_secondary))
                    .child(display),
            )
            .child(button_with_state(
                "btn-netspeed-latency-target",
                t,
                loc::t("Edit"),
                ButtonVariant::Secondary,
                writable,
                cx.listener(move |this, _, window, cx| {
                    let title = loc::t("NetSpeedLatencyTarget");
                    let hint = loc::t("NetSpeedLatencyTargetHint");
                    let initial = this.settings.latency_target().unwrap_or_default();
                    let is_dark = this.is_dark();
                    let owner = Self::window_hwnd(window);
                    run_modal_then(
                        cx,
                        move || prompt::ask_name(owner, is_dark, title, hint, &initial),
                        |this, entered, cx| {
                            let Some(entered) = entered else {
                                return;
                            };
                            match apply_latency_target_input(&mut this.settings, &entered) {
                                Ok(changed) => {
                                    this.insight_status = None;
                                    if changed {
                                        this.auto_save(cx);
                                    } else {
                                        cx.notify();
                                    }
                                }
                                Err(err_key) => {
                                    this.insight_status =
                                        Some(("netspeed", loc::t(err_key).to_owned()));
                                    cx.notify();
                                }
                            }
                        },
                    );
                }),
            ));
        if current.is_some() {
            controls = controls.child(button_with_state(
                "btn-netspeed-latency-target-reset",
                t,
                loc::t(loc::Key::Reset),
                ButtonVariant::Secondary,
                writable,
                cx.listener(|this, _, _, cx| {
                    this.settings.set_latency_target(None);
                    this.insight_status = None;
                    this.auto_save(cx);
                }),
            ));
        }

        let description = self
            .insight_status
            .as_ref()
            .filter(|(scope, _)| *scope == "netspeed")
            .map(|(_, msg)| SharedString::from(msg.clone()));

        self.setting_row(
            Some("NetSpeedLatencyTarget"),
            t,
            Some("\u{E774}"),
            loc::t("NetSpeedLatencyTarget"),
            description,
            controls,
            SettingRowLayout::Inline,
        )
    }

    fn render_price_alert_rows(
        &self,
        wid: &str,
        market: AlertMarket,
        t: &UiTheme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let status_scope = match market {
            AlertMarket::Crypto => "crypto",
            AlertMarket::Stock => "stockmarket",
        };
        let example_symbol = match market {
            AlertMarket::Crypto => "BTCUSDT",
            AlertMarket::Stock => "AAPL",
        };
        let market_alerts: Vec<PriceAlert> = self
            .settings
            .price_alerts()
            .into_iter()
            .filter(|alert| alert.market == market)
            .collect();
        let writable = self.settings_unreadable.is_none();

        let add_button = button_with_state(
            SharedString::from(format!("btn-price-alert-add-{wid}")),
            t,
            loc::t("FinancePriceAlertAdd"),
            ButtonVariant::Secondary,
            writable,
            cx.listener(move |this, _, window, cx| {
                let title = loc::t("FinancePriceAlertAddTitle");
                let hint = loc::t_fmt("FinancePriceAlertHint", &[example_symbol]);
                let is_dark = this.is_dark();
                let owner = Self::window_hwnd(window);
                run_modal_then(
                    cx,
                    move || prompt::ask_name(owner, is_dark, title, &hint, ""),
                    move |this, entered, cx| {
                        let Some(entered) = entered else {
                            return;
                        };
                        match add_price_alert(&mut this.settings, market, &entered) {
                            Ok(true) => {
                                this.insight_status = None;
                                this.auto_save(cx);
                            }
                            Ok(false) => {
                                this.insight_status = None;
                                cx.notify();
                            }
                            Err(msg) => {
                                this.insight_status = Some((status_scope, msg));
                                cx.notify();
                            }
                        }
                    },
                );
            }),
        )
        .into_any_element();

        let description = self
            .insight_status
            .as_ref()
            .filter(|(scope, _)| *scope == status_scope)
            .map(|(_, msg)| SharedString::from(msg.clone()));

        self.list_editor_rows(
            t,
            cx,
            None,
            Some("\u{E710}"),
            loc::t("FinancePriceAlertAdd").to_owned(),
            description,
            add_button,
            SettingRowLayout::Inline,
            &market_alerts,
            Some("\u{EA8F}"),
            |alert, _| (format_price_alert(alert), None),
            |cx, alert, idx| {
                let target = alert.clone();
                Button::with_id(
                    SharedString::from(format!("btn-price-alert-remove-{wid}-{idx}")),
                    loc::t(loc::Key::WidgetRemove),
                )
                .variant(PlainButtonVariant::Secondary)
                .size(PlainButtonSize::Md)
                .disabled(!writable)
                .style_override(crate::plainui_theme::secondary_button_override(t))
                .accessible_label(loc::t("FinancePriceAlertRemove"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if remove_price_alert(&mut this.settings, &target) {
                        this.insight_status = None;
                        this.auto_save(cx);
                    }
                }))
                .into_any_element()
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_insight_has_search_entry_and_en_us_keys() {
        let entries = settings_search::catalog(&DockSettings::default(), true, &[], true);
        // Catalog keys are listed as `Category.Key`.
        let en_keys: HashSet<String> = loc::keys("en-US")
            .iter()
            .filter_map(|key| Some(key.split_once('.')?.1.to_owned()))
            .collect();

        for insight in WidgetInsight::ALL {
            assert!(
                entries.iter().any(|entry| entry.row_id == insight.key()),
                "missing search entry for {}",
                insight.key()
            );
            assert!(
                en_keys.contains(insight.key()),
                "missing en-US title key {}",
                insight.key()
            );
            assert!(
                en_keys.contains(insight.description_key()),
                "missing en-US description key {}",
                insight.description_key()
            );
            assert_eq!(
                setting_description_key(insight.key()),
                Some(insight.description_key()),
                "setting_description_key mismatch for {}",
                insight.key()
            );
        }

        // Price alerts exist on two widgets; each result must open its own drawer.
        for wid in ["crypto", "stockmarket"] {
            let row_id = insight_row_id(wid, WidgetInsight::PriceAlerts);
            let hits: Vec<_> = entries
                .iter()
                .filter(|entry| entry.row_id == row_id)
                .collect();
            assert_eq!(hits.len(), 1, "expected one search entry for {row_id}");
            assert_eq!(hits[0].expand_widget.as_deref(), Some(wid));
            assert_eq!(
                setting_description_key(row_id),
                Some(WidgetInsight::PriceAlerts.description_key())
            );
        }

        for (row_id, desc_key) in [
            ("ClockFontFamily", "SettingDescClockFontFamily"),
            ("NetSpeedLatencyTarget", "SettingDescNetSpeedLatencyTarget"),
        ] {
            assert!(
                entries.iter().any(|entry| entry.row_id == row_id),
                "missing search entry for {row_id}"
            );
            assert!(en_keys.contains(row_id), "missing en-US key {row_id}");
            assert!(en_keys.contains(desc_key), "missing en-US key {desc_key}");
            assert_eq!(setting_description_key(row_id), Some(desc_key));
        }
    }

    #[test]
    fn removing_price_alert_keeps_other_market_and_matches_by_value() {
        let mut settings = DockSettings::default();
        let crypto_btc = PriceAlert {
            market: AlertMarket::Crypto,
            symbol: "BTCUSDT".into(),
            direction: AlertDirection::Above,
            price: 100_000.0,
        };
        let crypto_eth = PriceAlert {
            market: AlertMarket::Crypto,
            symbol: "ETHUSDT".into(),
            direction: AlertDirection::Below,
            price: 2_000.0,
        };
        let stock_same_values = PriceAlert {
            market: AlertMarket::Stock,
            symbol: "BTCUSDT".into(),
            direction: AlertDirection::Above,
            price: 100_000.0,
        };
        let stock_aapl = PriceAlert {
            market: AlertMarket::Stock,
            symbol: "AAPL".into(),
            direction: AlertDirection::Below,
            price: 150.5,
        };
        settings.set_price_alerts(&[
            crypto_btc.clone(),
            crypto_eth.clone(),
            stock_same_values.clone(),
            stock_aapl.clone(),
        ]);

        assert!(remove_price_alert(&mut settings, &crypto_btc));
        assert_eq!(
            settings.price_alerts(),
            vec![crypto_eth.clone(), stock_same_values, stock_aapl]
        );
        // Removing the same alert again is a no-op.
        assert!(!remove_price_alert(&mut settings, &crypto_btc));
    }

    #[test]
    fn adding_price_alert_validates_dedupes_and_enforces_limit() {
        let mut settings = DockSettings::default();
        assert!(add_price_alert(&mut settings, AlertMarket::Crypto, "bad input").is_err());
        assert_eq!(settings.price_alerts(), Vec::<PriceAlert>::new());

        assert_eq!(
            add_price_alert(&mut settings, AlertMarket::Crypto, "btc/usdt > 100000"),
            Ok(true)
        );
        // Identical alert does nothing.
        assert_eq!(
            add_price_alert(&mut settings, AlertMarket::Crypto, "BTCUSDT > 100000"),
            Ok(false)
        );
        assert_eq!(settings.price_alerts().len(), 1);

        for i in 2..=DockSettings::PRICE_ALERTS_MAX {
            assert_eq!(
                add_price_alert(&mut settings, AlertMarket::Stock, &format!("SYM{i} < {i}")),
                Ok(true)
            );
        }
        assert_eq!(
            settings.price_alerts().len(),
            DockSettings::PRICE_ALERTS_MAX
        );
        assert!(add_price_alert(&mut settings, AlertMarket::Stock, "OVER > 10").is_err());
        assert_eq!(
            settings.price_alerts().len(),
            DockSettings::PRICE_ALERTS_MAX
        );
    }

    #[test]
    fn latency_target_input_normalizes_clears_and_rejects_invalid() {
        let mut settings = DockSettings::default();
        assert_eq!(
            apply_latency_target_input(&mut settings, " 1.1.1.1 "),
            Ok(true)
        );
        assert_eq!(settings.latency_target().as_deref(), Some("1.1.1.1"));

        // Invalid input keeps the old value.
        assert_eq!(
            apply_latency_target_input(&mut settings, "http://bad host"),
            Err("NetSpeedLatencyTargetInvalid")
        );
        assert_eq!(settings.latency_target().as_deref(), Some("1.1.1.1"));

        // Empty input returns to router.
        assert_eq!(apply_latency_target_input(&mut settings, "   "), Ok(true));
        assert_eq!(settings.latency_target(), None);
    }

    #[test]
    fn clock_font_choices_keeps_uninstalled_stored_font() {
        let installed = vec!["Segoe UI".to_owned(), "Consolas".to_owned()];

        let default_choices = clock_font_choices(&installed, None);
        assert_eq!(default_choices[0], (None, true));
        assert_eq!(default_choices.len(), 3);

        let missing_choices = clock_font_choices(&installed, Some("RemovedFont"));
        assert_eq!(missing_choices[0], (None, false));
        assert_eq!(missing_choices[1], (Some("RemovedFont".to_owned()), true));
        assert_eq!(missing_choices.len(), 4);

        let installed_choices = clock_font_choices(&installed, Some("consolas"));
        assert_eq!(installed_choices.len(), 3);
        assert_eq!(installed_choices[2], (Some("Consolas".to_owned()), true));
    }

    #[test]
    fn widget_without_extras_yields_none() {
        for wid in [
            "audio",
            "brightness",
            "battery",
            "stopwatch",
            "quicksettings",
        ] {
            assert!(
                insights_for_widget(wid).next().is_none(),
                "{wid} should have no insights"
            );
            assert!(!widget_has_insight_rows(wid));
        }

        let mut settings = DockSettings::default();
        assert!(!clock_second_hand_enabled(&settings));
        settings.clock_appearance = ClockAppearance::AnalogDial;
        assert!(clock_second_hand_enabled(&settings));
    }
}
