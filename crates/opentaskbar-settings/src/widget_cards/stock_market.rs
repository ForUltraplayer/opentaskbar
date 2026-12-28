use crate::*;

impl SettingsView {
    fn render_stock_market_public_mode_row(&self, t: &UiTheme) -> AnyElement {
        self.setting_row(
            None,
            t,
            Some("\u{E774}"),
            loc::t(loc::Key::StockMarketPublicModeBadge),
            Some(loc::t(loc::Key::StockMarketPublicModeDescription).into()),
            crate::components::badge_primary(t, loc::t(loc::Key::StockMarketPublicModeBadge)),
            SettingRowLayout::Inline,
        )
        .into_any_element()
    }

    pub(crate) fn render_stock_market_account_rows(
        &self,
        t: &UiTheme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        vec![
            self.render_stock_market_public_mode_row(t),
            self.render_stock_market_key_row(t, window, cx),
            self.setting_row(
                None,
                t,
                Some("\u{E774}"),
                loc::t(loc::Key::StockMarketConnectMarketData),
                Some(loc::t(loc::Key::StockMarketAccountDescription).into()),
                button(
                    "stockmarket-provider-account",
                    t,
                    loc::t(loc::Key::StockMarketOpenProvider),
                    ButtonVariant::Secondary,
                    cx.listener(|this, _, _, _| {
                        if !this.isolated_preview {
                            pins::launch("https://www.marketdata.app".to_owned());
                        }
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
        let pending = self.settings.stock_market_credential_revision()
            != self.saved_settings.stock_market_credential_revision();
        let raw_buf = self.stock_market_secret_buffer.as_str();
        let has_input = !raw_buf.trim().is_empty();
        // A staged clear hides the stored key immediately without touching DPAPI.
        let is_saved = !self.isolated_preview
            && widgets::telemetry::has_dpapi_secret(secret_key)
            && (!pending || has_input);
        let settings_writable = self.settings_unreadable.is_none() && !self.isolated_preview;
        let focus_handle = self.stock_market_secret_focus.clone();
        let placeholder = if is_saved {
            loc::t(loc::Key::AiUsageApiKeySaved)
        } else {
            loc::t(loc::Key::StockMarketApiKeyPlaceholder)
        };
        let secret_input = self.render_secret_input(
            SharedString::from("stockmarket-api-key-input"),
            212.0,
            140.0,
            260.0,
            focus_handle,
            ActiveTextField::StockMarketSecret,
            raw_buf,
            placeholder.to_owned(),
            None,
            t,
            window,
            cx,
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
                loc::t(loc::Key::StockMarketConnectButton),
                ButtonVariant::Primary,
                has_input && settings_writable,
                cx.listener(move |this, _, _, cx| {
                    if this.isolated_preview || this.settings_unreadable.is_some() {
                        return;
                    }
                    let secret = this.stock_market_secret_buffer.trim().to_owned();
                    if secret.is_empty() {
                        return;
                    }
                    if secret.len() > 4096 {
                        this.stock_market_key_status =
                            Some(loc::t(loc::Key::StockMarketApiKeyTooLong).to_owned());
                        cx.notify();
                        return;
                    }
                    // Never replace a stored credential that cannot be read.
                    if widgets::telemetry::has_dpapi_secret(secret_key)
                        && widgets::telemetry::read_dpapi_secret(secret_key).is_none()
                    {
                        this.stock_market_key_status =
                            Some(loc::t(loc::Key::ErrorAiUsageApiKey).to_owned());
                        cx.notify();
                        return;
                    }
                    // Staged only: the DPAPI file is written by the footer Save.
                    this.settings.mark_stock_market_credentials_changed();
                    let len = this.stock_market_secret_buffer.encode_utf16().count();
                    this.stock_market_secret_selection = len..len;
                    this.stock_market_key_status =
                        Some(loc::t(loc::Key::SettingsUnsavedChanges).to_owned());
                    this.auto_save(cx);
                }),
            ))
            .child(button_with_state(
                "stockmarket-api-key-clear",
                t,
                loc::t(loc::Key::AiUsageApiKeyClear),
                ButtonVariant::Secondary,
                (is_saved && settings_writable) || has_input,
                cx.listener(move |this, _, _, cx| {
                    if this.isolated_preview
                        || (this.settings_unreadable.is_some()
                            && widgets::telemetry::has_dpapi_secret(secret_key))
                    {
                        return;
                    }
                    // Staged only: the DPAPI file is removed by the footer Save.
                    this.stock_market_secret_buffer.clear();
                    this.stock_market_secret_selection = 0..0;
                    this.settings.mark_stock_market_credentials_changed();
                    this.stock_market_key_status =
                        Some(loc::t(loc::Key::SettingsUnsavedChanges).to_owned());
                    this.auto_save(cx);
                }),
            ));
        let description = self
            .stock_market_key_status
            .clone()
            .unwrap_or_else(|| loc::t(loc::Key::StockMarketOptionalKeyDescription).to_owned());
        self.setting_row(
            None,
            t,
            Some("\u{E8D7}"),
            loc::t(loc::Key::StockMarketOptionalKeyTitle),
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
        let current_exchange = self.settings.stock_market_exchange();
        if !self.isolated_preview
            && opentaskbar_core::settings::is_us_stock_exchange(&current_exchange)
        {
            widgets::telemetry::ensure_stock_symbol_catalog_loaded();
        }
        let (catalog_status, mut catalog) =
            widgets::telemetry::stock_symbol_catalog_for_exchange(&current_exchange);
        let symbol = self.settings.stock_market_symbol();
        let extra_symbols = self.settings.stock_market_extra_symbols();
        for configured in std::iter::once(&symbol).chain(extra_symbols.iter()) {
            if !configured.is_empty() && !catalog.iter().any(|entry| entry.symbol == *configured) {
                catalog.insert(
                    0,
                    widgets::telemetry::StockSymbolEntry {
                        symbol: configured.clone(),
                        name: configured.clone(),
                    },
                );
            }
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
        let symbol_description =
            self.stock_market_symbol_status
                .clone()
                .or_else(|| match catalog_status {
                    widgets::telemetry::SymbolCatalogStatus::Loading => {
                        Some(loc::t(loc::Key::CryptoLoading).to_owned())
                    }
                    widgets::telemetry::SymbolCatalogStatus::Failed => {
                        Some(loc::t(loc::Key::StockMarketFailed).to_owned())
                    }
                    _ => None,
                });
        let mut ticker_controls = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(self.enum_dropdown(
                "stockmarket-ticker",
                t,
                ticker_options.clone(),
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
                cx.listener(|this, _, window, cx| this.edit_stock_market_symbol(window, cx)),
            ));
        if catalog_status == widgets::telemetry::SymbolCatalogStatus::Failed {
            ticker_controls = ticker_controls.child(button(
                "btn-stockmarket-catalog-retry",
                t,
                loc::t(loc::Key::AiUsageRefresh),
                ButtonVariant::Secondary,
                cx.listener(|_, _, _, cx| {
                    widgets::telemetry::reload_stock_symbol_catalog();
                    cx.notify();
                }),
            ));
        }

        let can_add_stock = extra_symbols.len() + 1
            < opentaskbar_core::settings::MAX_STOCK_MARKET_SYMBOLS
            && catalog.len() > extra_symbols.len() + 1;
        let add_catalog = catalog.clone();
        let add_stock_btn = button_with_state(
            "btn-stockmarket-add-symbol",
            t,
            loc::t(loc::Key::CurrencyAddPair),
            ButtonVariant::Secondary,
            can_add_stock,
            cx.listener(move |this, _, _, cx| {
                let mut extra = this.settings.stock_market_extra_symbols();
                let configured = this.settings.stock_market_symbols();
                if let Some(next) = add_catalog
                    .iter()
                    .map(|e| &e.symbol)
                    .find(|sym| !configured.contains(sym))
                {
                    extra.push(next.clone());
                    this.settings.set_stock_market_extra_symbols(&extra);
                    this.auto_save(cx);
                }
            }),
        );

        let exchanges: Vec<&'static str> = opentaskbar_core::settings::STOCK_EXCHANGES
            .iter()
            .map(|(code, _)| *code)
            .collect();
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
            .map(|minutes| {
                (
                    loc::t(loc::Key::MinutesShort.arg(&minutes.to_string())),
                    minutes,
                )
            })
            .collect();

        let mut rows = vec![
            self.render_stock_market_public_mode_row(t),
            self.setting_row(
                None,
                t,
                Some("\u{E8C7}"),
                loc::t(loc::Key::StockMarketExchange),
                None,
                self.enum_dropdown(
                    "stockmarket-exchange",
                    t,
                    exchange_options,
                    exchange_index,
                    move |this, index, cx| {
                        if let Some(exchange) = exchanges.get(index) {
                            let current_symbol = this.settings.stock_market_symbol();
                            this.settings
                                .set_stock_market_exchange((*exchange).to_owned());
                            if let Some(default_symbol) =
                                widgets::telemetry::default_symbol_for_exchange_switch(
                                    &current_symbol,
                                    exchange,
                                )
                            {
                                this.settings
                                    .set_stock_market_symbol(default_symbol.to_owned());
                            } else if let Some(normalized) =
                                widgets::telemetry::normalize_stock_symbol_for_exchange(
                                    &current_symbol,
                                    exchange,
                                )
                                && normalized != current_symbol
                            {
                                this.settings.set_stock_market_symbol(normalized);
                            }
                            this.stock_market_symbol_status = None;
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
                Some("\u{E8D7}"),
                loc::t(loc::Key::StockMarketTicker),
                symbol_description.map(SharedString::from),
                ticker_controls,
                SettingRowLayout::Inline,
            )
            .into_any_element(),
            self.setting_row(
                None,
                t,
                Some("\u{E710}"),
                loc::t(loc::Key::CryptoWatchlist),
                None,
                add_stock_btn,
                SettingRowLayout::Inline,
            )
            .into_any_element(),
        ];
        for (row, extra_sym) in extra_symbols.iter().enumerate() {
            let row_symbols: Vec<String> = catalog.iter().map(|e| e.symbol.clone()).collect();
            let row_idx = row_symbols.iter().position(|s| s == extra_sym).unwrap_or(0);
            let row_controls = div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(self.enum_dropdown(
                    format!("stockmarket-extra-ticker-{row}"),
                    t,
                    ticker_options.clone(),
                    row_idx,
                    move |this, index, cx| {
                        if let Some(chosen) = row_symbols.get(index) {
                            let mut extra = this.settings.stock_market_extra_symbols();
                            if let Some(slot) = extra.get_mut(row) {
                                slot.clone_from(chosen);
                                this.settings.set_stock_market_extra_symbols(&extra);
                                this.auto_save(cx);
                            }
                        }
                    },
                    cx,
                ))
                .child(button(
                    SharedString::from(format!("btn-stockmarket-remove-{row}")),
                    t,
                    loc::t(loc::Key::WidgetRemove),
                    ButtonVariant::Secondary,
                    cx.listener(move |this, _, _, cx| {
                        let mut extra = this.settings.stock_market_extra_symbols();
                        if row < extra.len() {
                            extra.remove(row);
                            this.settings.set_stock_market_extra_symbols(&extra);
                            this.auto_save(cx);
                        }
                    }),
                ));
            rows.push(
                self.setting_row(
                    None,
                    t,
                    Some("\u{E8D7}"),
                    format!("{} #{}", loc::t(loc::Key::StockMarketTicker), row + 2),
                    None,
                    row_controls,
                    SettingRowLayout::Inline,
                )
                .into_any_element(),
            );
        }
        rows.extend([
            self.setting_row(
                None,
                t,
                Some("\u{E895}"),
                loc::t(loc::Key::CurrencyRefresh),
                None,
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
            self.account_link_row(
                "stockmarket",
                opentaskbar_widgets_ui::widget_name("stockmarket"),
                t,
                cx,
            ),
        ]);
        rows
    }

    fn edit_stock_market_symbol(&mut self, window: &Window, cx: &mut Context<Self>) {
        let current = self.settings.stock_market_symbol();
        let title = loc::t(loc::Key::StockMarketTicker);
        let hint = loc::t(loc::Key::StockMarketTickerDescription);
        let is_dark = self.is_dark();
        let owner = Self::window_hwnd(window);
        run_modal_then(
            cx,
            move || prompt::ask_name(owner, is_dark, title, hint, &current),
            |this, entered, cx| {
                let Some(symbol) = entered else {
                    return;
                };
                let exchange = this.settings.stock_market_exchange();
                let Some(symbol) =
                    widgets::telemetry::normalize_stock_symbol_for_exchange(&symbol, &exchange)
                else {
                    this.stock_market_symbol_status =
                        Some(loc::t(loc::Key::StockMarketInvalidSymbol).to_owned());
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
