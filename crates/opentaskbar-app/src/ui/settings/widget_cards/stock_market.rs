use crate::ui::settings::*;

impl SettingsView {
    pub(crate) fn render_stock_market_account_rows(
        &self,
        t: &UiTheme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        vec![
            self.render_stock_market_key_row(t, window, cx),
            self.setting_row(
                None,
                t,
                Some("\u{E774}"),
                loc::t("StockMarketConnectMarketData"),
                Some(loc::t("StockMarketAccountDescription").into()),
                button(
                    "stockmarket-provider-account",
                    t,
                    loc::t("StockMarketOpenProvider"),
                    ButtonVariant::Secondary,
                    cx.listener(|_, _, _, _| {
                        pins::launch("https://www.marketdata.app".to_owned());
                    }),
                ),
                SettingRowLayout::Inline,
            )
            .into_any_element(),
        ]
    }

    pub(crate) fn render_stock_market_key_row(
        &self,
        t: &UiTheme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let secret_key = widgets::telemetry::STOCK_MARKET_API_KEY_SECRET;
        let is_saved = widgets::telemetry::has_dpapi_secret(secret_key);
        let raw_buf = self.stock_market_secret_buffer.as_str();
        let has_input = !raw_buf.trim().is_empty();
        let settings_writable = self.settings_unreadable.is_none();
        let focus_handle = self.stock_market_secret_focus.clone();
        let is_focused = focus_handle.is_focused(window);
        let input_display = if raw_buf.is_empty() {
            let placeholder = if is_saved {
                loc::t("AiUsageApiKeySaved")
            } else {
                loc::t("StockMarketApiKeyPlaceholder")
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
                .id("stockmarket-api-key-input")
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
                            ActiveTextField::StockMarketSecret,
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
                "stockmarket-api-key-save",
                t,
                loc::t("StockMarketConnectButton"),
                ButtonVariant::Primary,
                has_input && settings_writable,
                cx.listener(move |this, _, _, cx| {
                    if this.settings_unreadable.is_some() {
                        return;
                    }
                    let secret = this.stock_market_secret_buffer.trim().to_owned();
                    if secret.is_empty() {
                        return;
                    }
                    if secret.len() > 4096 {
                        this.stock_market_key_status = Some(loc::t("StockMarketApiKeyTooLong"));
                        cx.notify();
                        return;
                    }
                    let had_saved_key = widgets::telemetry::has_dpapi_secret(secret_key);
                    let previous_key = widgets::telemetry::read_dpapi_secret(secret_key);
                    if had_saved_key && previous_key.is_none() {
                        this.stock_market_key_status = Some(loc::t("ErrorAiUsageApiKey"));
                        cx.notify();
                        return;
                    }
                    if !widgets::telemetry::save_dpapi_secret(secret_key, &secret) {
                        this.stock_market_key_status = Some(loc::t("ErrorAiUsageApiKey"));
                        cx.notify();
                        return;
                    }
                    let pre_action = this.settings.clone();
                    this.settings.mark_stock_market_credentials_changed();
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
                        this.stock_market_key_status = Some(loc::t("ErrorAiUsageApiKey"));
                        cx.notify();
                        return;
                    }
                    this.stock_market_secret_buffer.clear();
                    this.stock_market_secret_selection = 0..0;
                    this.stock_market_key_status = Some(loc::t("StockMarketApiKeyStored"));
                    cx.notify();
                }),
            ))
            .child(button_with_state(
                "stockmarket-api-key-clear",
                t,
                loc::t("AiUsageApiKeyClear"),
                ButtonVariant::Secondary,
                (is_saved && settings_writable) || has_input,
                cx.listener(move |this, _, _, cx| {
                    if this.settings_unreadable.is_some()
                        && widgets::telemetry::has_dpapi_secret(secret_key)
                    {
                        return;
                    }
                    if widgets::telemetry::has_dpapi_secret(secret_key) {
                        let Some(previous_key) = widgets::telemetry::read_dpapi_secret(secret_key)
                        else {
                            this.stock_market_key_status = Some(loc::t("ErrorAiUsageApiKey"));
                            cx.notify();
                            return;
                        };
                        if !widgets::telemetry::clear_dpapi_secret(secret_key) {
                            this.stock_market_key_status = Some(loc::t("ErrorAiUsageApiKey"));
                            cx.notify();
                            return;
                        }
                        let pre_action = this.settings.clone();
                        this.settings.mark_stock_market_credentials_changed();
                        this.save_immediately_scoped(&pre_action, cx);
                        if this.save_error.is_some() {
                            widgets::telemetry::save_dpapi_secret(secret_key, &previous_key);
                            this.stock_market_key_status = Some(loc::t("ErrorAiUsageApiKey"));
                            cx.notify();
                            return;
                        }
                    }
                    if !widgets::telemetry::has_dpapi_secret(secret_key) {
                        this.stock_market_secret_buffer.clear();
                        this.stock_market_secret_selection = 0..0;
                        this.stock_market_key_status = Some(loc::t("StockMarketDisconnected"));
                        cx.notify();
                    }
                }),
            ));
        let description = self
            .stock_market_key_status
            .clone()
            .unwrap_or_else(|| loc::t("StockMarketApiKeyDescription"));
        self.setting_row(
            None,
            t,
            Some("\u{E8D7}"),
            loc::t("AiUsageApiKeyLabel"),
            Some(description.into()),
            key_controls,
            SettingRowLayout::Inline,
        )
        .into_any_element()
    }

    pub(crate) fn render_stock_market_drawer(
        &self,
        t: &UiTheme,
        _window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        widgets::telemetry::ensure_stock_symbol_catalog_loaded();
        let symbol = self.settings.stock_market_symbol();
        let mut catalog = widgets::telemetry::stock_symbol_catalog_snapshot();
        if !symbol.is_empty() && !catalog.iter().any(|entry| entry.symbol == symbol) {
            catalog.insert(
                0,
                widgets::telemetry::StockSymbolEntry {
                    symbol: symbol.clone(),
                    name: symbol.clone(),
                },
            );
        }
        let selected_index = catalog
            .iter()
            .position(|entry| entry.symbol == symbol)
            .unwrap_or(0);
        let ticker_symbols: Vec<String> =
            catalog.iter().map(|entry| entry.symbol.clone()).collect();
        let ticker_options: Vec<(String, usize)> = catalog
            .iter()
            .enumerate()
            .map(|(index, entry)| {
                let label = if entry.name == entry.symbol {
                    entry.symbol.clone()
                } else {
                    format!("{} · {}", entry.symbol, entry.name)
                };
                (label, index)
            })
            .collect();
        let symbol_description = self
            .stock_market_symbol_status
            .clone()
            .unwrap_or_else(|| loc::t("StockMarketTickerDescription"));
        let ticker_controls = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(self.enum_dropdown(
                "stockmarket-ticker",
                t,
                ticker_options,
                selected_index,
                move |this, index, cx| {
                    if let Some(chosen) = ticker_symbols.get(index) {
                        this.settings.set_stock_market_symbol(chosen.clone());
                        this.stock_market_symbol_status = None;
                        this.auto_save(cx);
                    }
                },
                cx,
            ))
            .child(button(
                "stockmarket-ticker-custom",
                t,
                "...",
                ButtonVariant::Secondary,
                cx.listener(|this, _, _, cx| this.edit_stock_market_symbol(cx)),
            ));

        let exchanges = ["NASDAQ", "NYSE", "NYSE ARCA", "NYSE AMERICAN"];
        let current_exchange = self.settings.stock_market_exchange();
        let exchange_index = exchanges
            .iter()
            .position(|exchange| *exchange == current_exchange)
            .unwrap_or(0);
        let exchange_options = exchanges
            .iter()
            .enumerate()
            .map(|(index, exchange)| ((*exchange).to_owned(), index))
            .collect();

        let refresh_options = [15_u32, 30, 60]
            .into_iter()
            .map(|minutes| (loc::t_fmt("MinutesShort", &[&minutes.to_string()]), minutes))
            .collect();

        vec![
            self.setting_row(
                None,
                t,
                Some("\u{E8D7}"),
                loc::t("StockMarketTicker"),
                Some(symbol_description.into()),
                ticker_controls,
                SettingRowLayout::Inline,
            )
            .into_any_element(),
            self.setting_row(
                None,
                t,
                Some("\u{E8C7}"),
                loc::t("StockMarketExchange"),
                Some(loc::t("StockMarketExchangeDescription").into()),
                self.enum_dropdown(
                    "stockmarket-exchange",
                    t,
                    exchange_options,
                    exchange_index,
                    move |this, index, cx| {
                        if let Some(exchange) = exchanges.get(index) {
                            this.settings
                                .set_stock_market_exchange((*exchange).to_owned());
                            this.auto_save(cx);
                        }
                    },
                    cx,
                ),
                SettingRowLayout::Inline,
            )
            .into_any_element(),
            self.setting_row(
                None,
                t,
                Some("\u{E895}"),
                loc::t("CurrencyRefresh"),
                Some(loc::t("StockMarketRefreshDescription").into()),
                self.enum_dropdown(
                    "stockmarket-refresh",
                    t,
                    refresh_options,
                    self.settings.stock_market_refresh_minutes(),
                    |this, minutes, cx| {
                        this.settings.set_stock_market_refresh_minutes(minutes);
                        this.auto_save(cx);
                    },
                    cx,
                ),
                SettingRowLayout::Inline,
            )
            .into_any_element(),
            self.setting_row(
                None,
                t,
                Some("\u{E787}"),
                loc::t("StockMarketTimezone"),
                Some(loc::t("StockMarketTimezoneDescription").into()),
                div()
                    .px(px(10.0))
                    .h(px(30.0))
                    .flex()
                    .items_center()
                    .rounded(px(7.0))
                    .bg(rgba(t.surface))
                    .text_size(px(fonts::scaled_size(11.5)))
                    .text_color(rgba(t.text_secondary))
                    .child(loc::t("StockMarketTimezoneAuto")),
                SettingRowLayout::Inline,
            )
            .into_any_element(),
            self.account_link_row(
                "stockmarket",
                crate::widgets::widget_name("stockmarket"),
                t,
                cx,
            ),
        ]
    }

    fn edit_stock_market_symbol(&mut self, cx: &mut Context<Self>) {
        let current = self.settings.stock_market_symbol();
        let title = loc::t("StockMarketTicker");
        let hint = loc::t("StockMarketTickerDescription");
        let is_dark = self.is_dark();
        run_modal_then(
            cx,
            move || prompt::ask_name(0, is_dark, &title, &hint, &current),
            |this, entered, cx| {
                let Some(symbol) = entered else {
                    return;
                };
                let Some(symbol) = settings::normalized_stock_symbol(&symbol) else {
                    this.stock_market_symbol_status = Some(loc::t("StockMarketInvalidSymbol"));
                    cx.notify();
                    return;
                };
                this.settings.set_stock_market_symbol(symbol);
                this.stock_market_symbol_status = None;
                this.auto_save(cx);
            },
        );
    }
}
