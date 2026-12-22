use super::*;

#[derive(Debug)]
pub struct QuoteRow {
    pub ticker: String,
    pub price: String,
    pub change: Option<String>,
}

impl QuoteRow {
    pub fn name(&self) -> Option<&'static str> {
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

pub fn is_quote_page(id: &str) -> bool {
    matches!(
        canonical_widget_id(id),
        "markets" | "stockmarket" | "crypto" | "currency"
    )
}

pub fn island_quote_enabled(settings: &DockSettings, id: &str) -> bool {
    settings.dynamic_island_enable
        && settings.is_widget_enabled(id)
        && settings
            .dynamic_island_placements
            .keys()
            .any(|key| canonical_widget_id(key) == id)
        && !opentaskbar_core::dynamic_island::dock_target_is_restricted(
            &settings.dynamic_island_placements,
            id,
        )
}

pub fn parse_amount(text: &str) -> Option<f64> {
    let value = text.trim().replace(',', ".").parse::<f64>().ok()?;
    (value.is_finite() && value >= 0.0).then_some(value)
}

impl WidgetRuntime {
    /// The Dock's Markets card: lists the user's configured Markets quotes (no hardcoded list).
    pub fn dock_market_quotes(&self, settings: &DockSettings) -> (IslandDetailSpec, Vec<QuoteRow>) {
        let cache = self.markets_snapshot();
        let symbols = settings.markets_symbols();
        let rows = symbols
            .iter()
            .map(|symbol| {
                let quote = cache.quote(symbol);
                QuoteRow::new(
                    telemetry::market_display_ticker(symbol),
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
            title: loc::t(loc::Key::WidgetMarkets).to_owned(),
            headline: "—".to_owned(),
            subtitle: loc::t(status).to_owned(),
            rows: Vec::new(),
            actions: vec![Self::island_detail_action(
                "refresh",
                loc::t(loc::Key::AiUsageRefresh),
                true,
            )],
            has_full_flyout: true,
            stats: None,
            live: None,
            productivity: None,
            dev: None,
            empty: None,
        };
        (spec, rows)
    }

    pub fn island_quotes(
        &self,
        id: &str,
        settings: &DockSettings,
    ) -> Option<(IslandDetailSpec, Vec<QuoteRow>)> {
        let mut actions = Vec::new();
        let mut rows = Vec::new();
        let mut conversion = String::new();
        let (title, subtitle) = match id {
            "markets" | "stockmarket" => {
                let primary_display =
                    self.stock_market_widget_display("stockmarket", settings, false);
                for widget_id in settings.stock_market_instance_ids() {
                    let display = self.stock_market_widget_display(&widget_id, settings, false);
                    rows.push(QuoteRow::new(display.symbol, display.price, display.change));
                }
                (
                    loc::t(loc::Key::WidgetMarkets),
                    std::borrow::Cow::Borrowed(loc::t(primary_display.status_key)),
                )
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
                    loc::t(loc::Key::CryptoPeriodDay)
                };
                (
                    loc::t(loc::Key::WidgetCrypto),
                    std::borrow::Cow::Borrowed(subtitle),
                )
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
                    actions.push(Self::island_detail_action("unit", base.to_owned(), false));
                    conversion = format!("{result} {quote}");
                } else {
                    rows.push(QuoteRow::new(display.pair, None, None));
                }
                (
                    loc::t(loc::Key::WidgetCurrency),
                    if display.stale {
                        std::borrow::Cow::Borrowed(loc::t(display.status_key))
                    } else {
                        display.published_on.map_or_else(
                            || std::borrow::Cow::Borrowed(loc::t(display.status_key)),
                            std::borrow::Cow::Owned,
                        )
                    },
                )
            }
            _ => return None,
        };
        Some((
            IslandDetailSpec {
                widget_id: id.into(),
                title: title.to_owned(),
                headline: if conversion.is_empty() {
                    // No conversion result yet (markets/crypto always, and
                    // currency before the first rates snapshot): keep the
                    // island headline non-empty like other widgets' "—" state.
                    "—".to_owned()
                } else {
                    conversion
                },
                subtitle: subtitle.into_owned(),
                rows: Vec::new(),
                actions,
                // Currency has no flyout to open; markets, stocks and crypto keep theirs.
                has_full_flyout: widget_has_flyout(id),
                stats: None,
                live: None,
                productivity: None,
                dev: None,
                empty: None,
            },
            rows,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stock_aliases_share_configured_symbols_without_hardcoded_list() {
        let runtime = WidgetRuntime::default();
        let mut settings = DockSettings::default();
        settings.set_stock_market_symbol("AAPL".into());
        settings.set_stock_market_extra_symbols(&["NVDA".to_owned()]);
        for id in ["markets", "stockmarket"] {
            let (_, rows) = runtime.island_quotes(id, &settings).expect("stock page");
            assert_eq!(rows.len(), 2);
            assert_eq!(rows[0].ticker, "AAPL");
            assert_eq!(rows[1].ticker, "NVDA");
            assert!(rows.iter().all(|q| q.price == "—" && q.change.is_none()));
        }
    }

    #[test]
    fn dock_markets_card_lists_only_configured_symbols() {
        let runtime = WidgetRuntime::default();
        let mut settings = DockSettings::default();
        settings.set_markets_symbols(&["ETH".to_owned(), "SOL".to_owned()]);
        runtime.markets.lock().expect("markets cache").record_quote(
            "ETH",
            3500.0,
            Some(-1.5),
            telemetry::MarketQuoteStats::default(),
        );
        let (spec, rows) = runtime.dock_market_quotes(&settings);
        assert_eq!(spec.widget_id, "markets");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].ticker, "ETH");
        assert_ne!(rows[0].price, "—");
        assert!(rows[0].change.as_deref().is_some_and(|c| c.contains("1.5")));
        assert_eq!(rows[1].ticker, "SOL");
        assert_eq!(rows[1].price, "—");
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
