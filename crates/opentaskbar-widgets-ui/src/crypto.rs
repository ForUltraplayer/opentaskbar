use opentaskbar_core::i18n as loc;
use opentaskbar_core::settings::DockSettings;
use std::sync::{Arc, Mutex};

use super::telemetry::{
    CryptoAssetSnapshot, CryptoAssetStatus, CryptoCache, CryptoMarketSnapshot, CryptoStatus,
};

/// Action ID for the Refresh button in the Crypto flyout.
pub const CRYPTO_ACTION_REFRESH: u32 = 1;
/// Base action ID for clicking a `QuoteRow` body in the Crypto flyout (`100..200`).
pub const CRYPTO_ROW_ID_BASE: u32 = 100;
/// Base action ID for clicking a `QuoteRow` pin button in the Crypto flyout (`200..`).
pub const CRYPTO_PIN_ID_BASE: u32 = 200;

/// Deterministic 12-color clean-room palette for crypto monogram disks.
/// Every swatch is saturated and dark enough for crisp white monogram text in both light and dark themes.
pub const CRYPTO_MONOGRAM_PALETTE: [u32; 12] = [
    0x00C2_590A,
    0x003B_5BDB,
    0x000F_766E,
    0x007C_3AED,
    0x00B9_1C1C,
    0x0003_69A1,
    0x0015_803D,
    0x00A2_1CAF,
    0x00B4_5309,
    0x0043_38CA,
    0x000E_7490,
    0x009F_1239,
];

/// Returns 1–2 uppercase alphanumeric initials for a clean-room coin monogram disk.
#[must_use]
pub fn crypto_monogram(ticker: &str) -> String {
    let initials: String = ticker
        .trim()
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(2)
        .map(|ch| ch.to_ascii_uppercase())
        .collect();
    if initials.is_empty() {
        "?".to_owned()
    } else {
        initials
    }
}

/// Maps a ticker to a deterministic RGB color from [`CRYPTO_MONOGRAM_PALETTE`] using FNV-1a.
#[must_use]
pub fn crypto_monogram_color_rgb(ticker: &str) -> u32 {
    let mut hash: u32 = 0x811c_9dc5;
    for byte in ticker.trim().bytes() {
        hash ^= u32::from(byte.to_ascii_uppercase());
        hash = hash.wrapping_mul(0x0100_0193);
    }
    CRYPTO_MONOGRAM_PALETTE[(hash as usize) % CRYPTO_MONOGRAM_PALETTE.len()]
}

/// Human-readable asset name for common crypto tickers, falling back to the uppercase ticker.
#[must_use]
pub fn crypto_asset_name(symbol: &str) -> String {
    let upper = symbol.trim().to_ascii_uppercase();
    match upper.as_str() {
        "BTC" => "Bitcoin".to_owned(),
        "ETH" => "Ethereum".to_owned(),
        "SOL" => "Solana".to_owned(),
        "ADA" => "Cardano".to_owned(),
        "DOGE" => "Dogecoin".to_owned(),
        "XRP" => "XRP".to_owned(),
        "DOT" => "Polkadot".to_owned(),
        "AVAX" => "Avalanche".to_owned(),
        "LINK" => "Chainlink".to_owned(),
        "LTC" => "Litecoin".to_owned(),
        "UNI" => "Uniswap".to_owned(),
        "ATOM" => "Cosmos".to_owned(),
        "MATIC" | "POL" => "Polygon".to_owned(),
        "TRX" => "TRON".to_owned(),
        "XLM" => "Stellar".to_owned(),
        "BCH" => "Bitcoin Cash".to_owned(),
        "NEAR" => "NEAR Protocol".to_owned(),
        "APT" => "Aptos".to_owned(),
        "SUI" => "Sui".to_owned(),
        "ARB" => "Arbitrum".to_owned(),
        "OP" => "Optimism".to_owned(),
        "SHIB" => "Shiba Inu".to_owned(),
        "USDT" => "Tether".to_owned(),
        "USDC" => "USD Coin".to_owned(),
        "BNB" => "BNB".to_owned(),
        "TON" => "Toncoin".to_owned(),
        "AAVE" => "Aave".to_owned(),
        "ALGO" => "Algorand".to_owned(),
        "FIL" => "Filecoin".to_owned(),
        "HBAR" => "Hedera".to_owned(),
        "ICP" => "Internet Computer".to_owned(),
        "PEPE" => "Pepe".to_owned(),
        _ => upper,
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CryptoAssetDisplay {
    pub symbol: String,
    pub pair: String,
    pub price: Option<String>,
    pub change: Option<String>,
    pub change_positive: Option<bool>,
    pub day_change: Option<String>,
    pub status_key: &'static str,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CryptoDisplay {
    pub symbol: String,
    pub pinned_symbol: String,
    pub pair: String,
    pub price: Option<String>,
    pub high_price: Option<String>,
    pub low_price: Option<String>,
    pub change: Option<String>,
    /// Unrounded value behind `change`.
    pub change_percent: Option<f64>,
    pub change_positive: bool,
    pub stale: bool,
    pub status_key: &'static str,
    pub period_label: String,
    pub as_of: Option<String>,
    pub history: Vec<Option<f32>>,
    pub watchlist: Vec<CryptoAssetDisplay>,
}

pub fn crypto_display(cache: &CryptoCache, settings: &DockSettings) -> CryptoDisplay {
    build_crypto_display(cache, settings, None, false)
}

pub fn crypto_display_from_shared(
    cache: &Arc<Mutex<CryptoCache>>,
    settings: &DockSettings,
) -> CryptoDisplay {
    let guard = match cache.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    crypto_display(&guard, settings)
}

pub fn crypto_display_for_widget_from_shared(
    cache: &Arc<Mutex<CryptoCache>>,
    id: &str,
    settings: &DockSettings,
    include_history: bool,
) -> CryptoDisplay {
    let target = settings.crypto_symbol_for_widget(id);
    crypto_display_for_symbol_from_shared(cache, target.as_deref(), settings, include_history)
}

pub fn crypto_display_for_symbol_from_shared(
    cache: &Arc<Mutex<CryptoCache>>,
    symbol: Option<&str>,
    settings: &DockSettings,
    include_history: bool,
) -> CryptoDisplay {
    let guard = match cache.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    build_crypto_display(&guard, settings, symbol, include_history)
}

fn build_crypto_display(
    cache: &CryptoCache,
    settings: &DockSettings,
    target_symbol: Option<&str>,
    include_history: bool,
) -> CryptoDisplay {
    let selected_watchlist = settings.crypto_watchlist();
    let quote = settings.crypto_quote();
    let period_hours = settings.crypto_period_hours();
    let snapshot = cache.snapshot.as_ref().filter(|snapshot| {
        snapshot.watchlist == selected_watchlist
            && snapshot.quote == quote
            && snapshot.period_hours == period_hours
    });
    let pinned_symbol = settings
        .crypto_symbol_for_widget("crypto")
        .or_else(|| selected_watchlist.first().cloned())
        .unwrap_or_else(|| "BTC".to_owned());
    let symbol = target_symbol.map_or_else(|| pinned_symbol.clone(), str::to_owned);
    let pair = format!("{symbol}/{quote}");
    let primary =
        snapshot.and_then(|snapshot| snapshot.assets.iter().find(|asset| asset.symbol == symbol));
    let status_key = display_status_key(cache.status, primary);
    let mut display = CryptoDisplay {
        symbol,
        pinned_symbol,
        pair,
        status_key,
        stale: cache.status == CryptoStatus::Stale,
        period_label: period_label(period_hours),
        ..CryptoDisplay::default()
    };
    if let Some(snapshot) = snapshot {
        apply_snapshot(
            &mut display,
            snapshot,
            primary,
            quote.as_str(),
            include_history,
        );
    } else {
        display.watchlist = selected_watchlist
            .iter()
            .map(|item| CryptoAssetDisplay {
                symbol: item.clone(),
                pair: format!("{item}/{quote}"),
                price: None,
                change: None,
                change_positive: None,
                day_change: None,
                status_key,
            })
            .collect();
    }
    display
}

fn apply_snapshot(
    display: &mut CryptoDisplay,
    snapshot: &CryptoMarketSnapshot,
    primary: Option<&CryptoAssetSnapshot>,
    quote: &str,
    include_history: bool,
) {
    if let Some(primary) = primary {
        apply_asset(display, primary, quote);
        display.as_of = primary.last_closed_at_unix.map(format_utc_time);
        if include_history {
            display.history = primary
                .history
                .iter()
                .map(|price| {
                    let value = *price as f32;
                    (value.is_finite() && value > 0.0).then_some(value)
                })
                .collect();
        }
    }
    display.watchlist = snapshot
        .assets
        .iter()
        .map(|asset| asset_display(asset, quote))
        .collect();
}

fn apply_asset(display: &mut CryptoDisplay, asset: &CryptoAssetSnapshot, quote: &str) {
    display.price = asset
        .close_price
        .map(|price| format_quote_price(price, quote));
    display.high_price = asset
        .high_price
        .map(|price| format_quote_price(price, quote));
    display.low_price = asset
        .low_price
        .map(|price| format_quote_price(price, quote));
    display.change = asset.change_percent.map(format_percent);
    display.change_percent = asset.change_percent;
    display.change_positive = asset.change_percent.is_some_and(|change| change >= 0.0);
}

fn asset_display(asset: &CryptoAssetSnapshot, quote: &str) -> CryptoAssetDisplay {
    let status_key = match asset.status {
        CryptoAssetStatus::Available => "CryptoAvailable",
        CryptoAssetStatus::Unavailable => "CryptoAssetUnavailable",
    };
    CryptoAssetDisplay {
        symbol: asset.symbol.clone(),
        pair: asset.pair.clone(),
        price: asset
            .close_price
            .map(|price| format_quote_price(price, quote)),
        change: asset.change_percent.map(format_percent),
        change_positive: asset.change_percent.map(|change| change >= 0.0),
        day_change: asset.day_change_percent.map(format_percent),
        status_key,
    }
}

fn display_status_key(status: CryptoStatus, primary: Option<&CryptoAssetSnapshot>) -> &'static str {
    match status {
        CryptoStatus::Idle | CryptoStatus::Loading => "CryptoLoading",
        CryptoStatus::Available | CryptoStatus::Stale => {
            primary.map_or("CryptoAssetUnavailable", |asset| match asset.status {
                CryptoAssetStatus::Available => match status {
                    CryptoStatus::Stale => "CryptoStale",
                    _ => "CryptoAvailable",
                },
                CryptoAssetStatus::Unavailable => "CryptoAssetUnavailable",
            })
        }
        CryptoStatus::Unavailable => "CryptoUnavailable",
        CryptoStatus::Failed => "CryptoFailed",
    }
}

fn period_label(period_hours: u32) -> String {
    match period_hours {
        1 => loc::t(loc::Key::CryptoPeriodHour).to_owned(),
        168 => loc::t(loc::Key::CryptoPeriodWeek).to_owned(),
        _ => loc::t(loc::Key::CryptoPeriodDay).to_owned(),
    }
}

pub(crate) fn format_quote_price(value: f64, quote: &str) -> String {
    if !value.is_finite() || value <= 0.0 {
        return "—".to_owned();
    }
    let decimals = if value >= 1.0 && value.fract().abs() < 0.005 {
        0
    } else if value >= 1.0 {
        2
    } else {
        8
    };
    let raw = format!("{value:.decimals$}");
    let (integer, fraction) = raw.split_once('.').unwrap_or((&raw, ""));
    let grouped = group_integer(integer);
    let number = if fraction.is_empty() {
        grouped
    } else {
        format!("{grouped}{}{fraction}", decimal_separator())
    };
    let symbol = match quote {
        "USD" => "$",
        "EUR" => "€",
        "GBP" => "£",
        "USDT" => "₮",
        _ => "",
    };
    format!("{symbol}{number}")
}

fn format_percent(value: f64) -> String {
    if !value.is_finite() {
        return "—".to_owned();
    }
    let sign = if value >= 0.0 { "+" } else { "−" };
    let percent = loc::t(loc::Key::Percent.arg(&format_decimal(value.abs(), 2)));
    format!("{sign}{percent}")
}

fn format_decimal(value: f64, decimals: usize) -> String {
    let raw = format!("{value:.decimals$}");
    let (integer, fraction) = raw.split_once('.').unwrap_or((&raw, ""));
    if fraction.is_empty() {
        integer.to_owned()
    } else {
        format!("{integer}{}{fraction}", decimal_separator())
    }
}

fn group_integer(integer: &str) -> String {
    let separator = group_separator();
    let mut grouped = String::with_capacity(integer.len() + integer.len() / 3);
    for (index, digit) in integer.chars().enumerate() {
        if index > 0 && (integer.len() - index).is_multiple_of(3) {
            grouped.push(separator);
        }
        grouped.push(digit);
    }
    grouped
}

fn decimal_separator() -> char {
    if locale_uses_decimal_comma() {
        ','
    } else {
        '.'
    }
}

fn group_separator() -> char {
    let language = loc::language().to_ascii_lowercase();
    if ["fr", "pl", "ru", "uk"]
        .iter()
        .any(|prefix| language.starts_with(prefix))
    {
        '\u{202f}'
    } else if locale_uses_decimal_comma() {
        '.'
    } else {
        ','
    }
}

fn locale_uses_decimal_comma() -> bool {
    let language = loc::language().to_ascii_lowercase();
    ["de", "es", "fr", "it", "nl", "pl", "pt", "ru", "tr", "uk"]
        .iter()
        .any(|prefix| language.starts_with(prefix))
}

fn format_utc_time(unix_seconds: u64) -> String {
    let minutes = (unix_seconds % 86_400) / 60;
    format!("{:02}:{:02} UTC", minutes / 60, minutes % 60)
}
