use super::*;

#[derive(Debug)]
pub(crate) struct QuoteRow {
    pub ticker: String,
    pub price: String,
    pub change: Option<String>,
}

impl QuoteRow {
    pub(crate) fn name(&self) -> Option<&'static str> {
        Some(match self.ticker.as_str() {
            "AAPL" => "Apple",
            "MSFT" => "Microsoft",
            "NVDA" => "NVIDIA",
            "TSLA" => "Tesla",
            "GOOG" | "GOOGL" => "Alphabet",
            "AMZN" => "Amazon",
            "META" => "Meta",
            "NFLX" => "Netflix",
            "SPOT" => "Spotify",
            "BTC" => "Bitcoin",
            "ETH" => "Ethereum",
            "SOL" => "Solana",
            "ADA" => "Cardano",
            "DOGE" => "Dogecoin",
            _ => return None,
        })
    }

    fn new(ticker: String, price: Option<String>, change: Option<String>) -> Self {
        Self {
            ticker,
            price: price.unwrap_or_else(|| "—".into()),
            change,
        }
    }
}

pub(crate) fn is_quote_page(id: &str) -> bool {
    matches!(
        canonical_widget_id(id),
        "markets" | "stockmarket" | "crypto" | "currency"
    )
}

pub(crate) fn island_quote_enabled(settings: &DockSettings, id: &str) -> bool {
    settings.dynamic_island_enable
        && settings.is_widget_enabled(id)
        && settings
            .dynamic_island_placements
            .keys()
            .any(|key| canonical_widget_id(key) == id)
        && opentaskbar_core::dynamic_island::dock_display_target(
            &settings.dynamic_island_placements,
            id,
        )
        .is_none()
}

pub(crate) fn parse_amount(text: &str) -> Option<f64> {
    let value = text.trim().replace(',', ".").parse::<f64>().ok()?;
    (value.is_finite() && value >= 0.0).then_some(value)
}

impl WidgetRuntime {
    /// The Dock's Markets card: the Markets widget's own quotes (BTC, ETH, FX, gold) with the
    /// chip's selected symbol first. The Island aliases that page to the stock list instead.
    pub(crate) fn dock_market_quotes(
        &self,
        settings: &DockSettings,
    ) -> (IslandDetailSpec, Vec<QuoteRow>) {
        let cache = self.markets_snapshot();
        let selected = self.active_market_symbol(settings);
        let rows = std::iter::once(selected)
            .chain(
                telemetry::MarketSymbol::ALL
                    .into_iter()
                    .filter(|symbol| *symbol != selected),
            )
            .map(|symbol| {
                let quote = cache.quote(symbol);
                QuoteRow::new(
                    symbol.display_ticker().to_owned(),
                    quote.map(telemetry::MarketQuote::full_price),
                    quote.map(telemetry::MarketQuote::signed_delta),
                )
            })
            .collect();
        let status = match cache.status {
            telemetry::MarketsStatus::RateLimited => "MarketsRateLimited",
            _ if cache.has_any_quote() => "CryptoPeriodDay",
            _ if cache.loading || cache.status == telemetry::MarketsStatus::Idle => {
                "MarketsLoading"
            }
            _ => "MarketsUnavailable",
        };
        let spec = IslandDetailSpec {
            widget_id: "markets".to_owned(),
            title: loc::t("WidgetMarkets"),
            headline: "—".to_owned(),
            subtitle: loc::t(status),
            rows: Vec::new(),
            actions: vec![
                Self::island_detail_action("cycle", selected.display_name(), false),
                Self::island_detail_action("refresh", loc::t("AiUsageRefresh"), true),
            ],
            has_full_flyout: true,
            stats: None,
            live: None,
            productivity: None,
            dev: None,
        };
        (spec, rows)
    }

    pub(crate) fn island_quotes(
        &self,
        id: &str,
        settings: &DockSettings,
    ) -> Option<(IslandDetailSpec, Vec<QuoteRow>)> {
        let mut actions = Vec::new();
        let mut rows = Vec::new();
        let mut conversion = String::new();
        let (title, subtitle) = match id {
            "markets" | "stockmarket" => {
                let cache = self
                    .stock_market
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let display = stock_market_display(&cache, settings, false);
                let list = cache
                    .snapshot
                    .as_ref()
                    .map_or_else(Vec::new, |s| s.list.clone());
                drop(cache);
                let primary = display.symbol.as_str();
                for ticker in std::iter::once(primary).chain(
                    telemetry::ISLAND_STOCKS
                        .into_iter()
                        .filter(|ticker| *ticker != primary),
                ) {
                    let quote = list.iter().find(|quote| quote.symbol == ticker);
                    let (price, change) = if ticker == primary {
                        (display.price.clone(), display.change.clone())
                    } else if let Some(quote) = quote {
                        (
                            Some(stock_market::format_price(quote.price)),
                            quote.change_percent.map(stock_market::format_stock_percent),
                        )
                    } else {
                        (None, None)
                    };
                    rows.push(QuoteRow::new(ticker.to_owned(), price, change));
                }
                (loc::t("WidgetMarkets"), loc::t(display.status_key))
            }
            "crypto" => {
                let display = crypto_display_from_shared(&self.crypto, settings);
                rows.extend(
                    display
                        .watchlist
                        .into_iter()
                        .map(|asset| QuoteRow::new(asset.symbol, asset.price, asset.day_change)),
                );
                if rows.is_empty() {
                    rows.extend(
                        settings
                            .crypto_watchlist()
                            .into_iter()
                            .map(|ticker| QuoteRow::new(ticker, None, None)),
                    );
                }
                let subtitle = if display.stale || display.price.is_none() {
                    loc::t(display.status_key)
                } else {
                    loc::t("CryptoPeriodDay")
                };
                (loc::t("WidgetCrypto"), subtitle)
            }
            "currency" => {
                let cache = self
                    .currency
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let display = currency_display(&cache, settings);
                let rates = cache.snapshot.as_ref().map(|s| {
                    (
                        s.base.clone(),
                        s.quote.clone(),
                        s.rate,
                        s.eur_to_quote,
                        s.gbp_to_quote,
                    )
                });
                drop(cache);
                if let Some((primary, quote, primary_rate, eur, gbp)) = rates {
                    let mut rates = vec![(primary.as_str(), primary_rate)];
                    for (base, rate) in [("EUR", eur), ("GBP", gbp)] {
                        if base != primary
                            && base != quote
                            && let Some(rate) = rate
                        {
                            rates.push((base, rate));
                        }
                    }
                    for &(base, rate) in &rates {
                        rows.push(QuoteRow::new(
                            format!("{base}/{quote}"),
                            Some(currency::format_decimal(rate, 4, 2)),
                            if base == primary {
                                display.change.clone()
                            } else {
                                None
                            },
                        ));
                    }
                    let (base, rate) = rates[self.converter_base % rates.len()];
                    let amount = currency::format_decimal(self.converter_amount, 4, 0);
                    let result = currency::format_decimal(self.converter_amount * rate, 2, 2);
                    actions.push(Self::island_detail_action("amount", amount, false));
                    actions.push(Self::island_detail_action("unit", base, false));
                    conversion = format!("{result} {quote}");
                } else {
                    rows.push(QuoteRow::new(display.pair, None, None));
                }
                (
                    loc::t("WidgetCurrency"),
                    if display.stale {
                        loc::t(display.status_key)
                    } else {
                        display
                            .published_on
                            .unwrap_or_else(|| loc::t(display.status_key))
                    },
                )
            }
            _ => return None,
        };
        Some((
            IslandDetailSpec {
                widget_id: id.into(),
                title,
                headline: if conversion.is_empty() {
                    // No conversion result yet (markets/crypto always, and
                    // currency before the first rates snapshot): keep the
                    // island headline non-empty like other widgets' "—" state.
                    "—".to_owned()
                } else {
                    conversion
                },
                subtitle,
                rows: Vec::new(),
                actions,
                // Currency has no flyout to open; markets, stocks and crypto keep theirs.
                has_full_flyout: widget_has_flyout(id),
                stats: None,
                live: None,
                productivity: None,
                dev: None,
            },
            rows,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stock_aliases_share_one_list_even_before_the_first_quote() {
        let runtime = WidgetRuntime::default();
        let mut settings = DockSettings::default();
        settings.set_stock_market_symbol("AAPL".into());
        for id in ["markets", "stockmarket"] {
            let (_, rows) = runtime.island_quotes(id, &settings).expect("stock page");
            assert_eq!(rows.len(), telemetry::ISLAND_STOCKS.len());
            assert_eq!(rows[0].ticker, "AAPL");
            assert!(rows.iter().all(|q| q.price == "—" && q.change.is_none()));
            assert!(
                rows.iter()
                    .all(|q| design::brand_paths::stock_brand_path(&q.ticker).is_some())
            );
        }
    }

    #[test]
    fn dock_markets_card_lists_its_own_quotes_with_the_selected_symbol_first() {
        use telemetry::MarketSymbol;
        let mut runtime = WidgetRuntime::default();
        let settings = DockSettings {
            markets_primary_symbol: MarketSymbol::Eth.display_ticker().to_owned(),
            ..DockSettings::default()
        };
        let symbol = runtime.active_market_symbol(&settings);
        runtime.markets.lock().expect("markets cache").quotes[symbol.index()] =
            Some(telemetry::MarketQuote {
                symbol,
                price: 3500.0,
                change_pct: -1.5,
                history: std::collections::VecDeque::new(),
            });
        let (spec, rows) = runtime.dock_market_quotes(&settings);
        assert_eq!(spec.widget_id, "markets");
        assert_eq!(rows.len(), MarketSymbol::ALL.len());
        assert_eq!(rows[0].ticker, symbol.display_ticker());
        assert_ne!(rows[0].price, "—");
        assert!(rows[0].change.as_deref().is_some_and(|c| c.contains("1.5")));
        assert!(rows[1..].iter().all(|row| row.price == "—"));

        // The symbol cycled on the chip wins over the saved one.
        runtime.markets_selected_symbol = Some(MarketSymbol::Btc);
        let (_, rows) = runtime.dock_market_quotes(&settings);
        assert_eq!(rows[0].ticker, MarketSymbol::Btc.display_ticker());
    }

    #[test]
    fn dock_finance_card_requests_the_day_change_once() {
        let mut runtime = WidgetRuntime::default();
        runtime.set_dock_card(Some("crypto"));
        assert_eq!(runtime.dock_card_widget, Some("crypto"));
        assert!(runtime.dock_card_day_change_pending);
        runtime.set_dock_card(Some("weather"));
        assert_eq!(runtime.dock_card_widget, None);
        assert!(!runtime.dock_card_day_change_pending);
        runtime.set_dock_card(Some("stockmarket"));
        assert_eq!(runtime.dock_card_widget, Some("stockmarket"));
        runtime.set_dock_card(None);
        assert_eq!(runtime.dock_card_widget, None);
    }

    #[test]
    fn converter_accepts_local_decimal_and_rejects_invalid_amounts() {
        assert_eq!(parse_amount(" 12,5 "), Some(12.5));
        assert_eq!(parse_amount("0"), Some(0.0));
        for input in ["NaN", "inf", "-1", "1,2.3", ""] {
            assert_eq!(parse_amount(input), None);
        }
    }
}
