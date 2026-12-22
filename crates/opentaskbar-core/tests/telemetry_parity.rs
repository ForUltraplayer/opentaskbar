//! reference telemetry/locale completeness parity. Complements `i18n_parity.rs` by
//! checking that every locale can actually *render* the AI-usage, speed-test,
//! focus and media labels emitted by the Rust widgets — a missing key would
//! otherwise surface as a raw key name in the flyout.
// Integration tests exercise failure paths by design: `unwrap`/`expect`/`panic!`
// keep assertions terse, and `let _ = ...` is best-effort cleanup of temp files.
#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::let_underscore_must_use,
        clippy::let_underscore_untyped
    )
)]

use opentaskbar_core::i18n::{self, StrTranslationExt as _};

const LANGS: &[&str] = &[
    "ar",
    "bg-BG",
    "de-DE",
    "en-US",
    "es-ES",
    "fr-FR",
    "hi-IN",
    "id-ID",
    "it-IT",
    "ja-JP",
    "ko-KR",
    "nl-NL",
    "pl-PL",
    "pt-BR",
    "ru-RU",
    "si-LK",
    "sr-Cyrl-RS",
    "sr-Latn-RS",
    "sv-SE",
    "ta-LK",
    "tr-TR",
    "uk-UA",
    "yue-Hant-HK",
    "zh-CN",
    "zh-TW",
];

const AI_KEYS: &[&str] = &[
    "WidgetAiUsage",
    "WidgetAiUsageClaude",
    "WidgetAiUsageCodex",
    "WidgetAiUsageCopilot",
    "WidgetAiUsageCursor",
    "WidgetAiUsageDeepSeek",
    "WidgetAiUsageOpenCode",
    "WidgetAiUsageOpenRouter",
    "WidgetAiUsageOllama",
    "WidgetAiUsageKimi",
    "AiUsageMonthly",
    "AiUsageRefresh",
];

const FEATURE_KEYS: &[&str] = &[
    "SpeedTestTitle",
    "SpeedTestDownload",
    "SpeedTestUpload",
    "FocusSession",
    "FullBackupExport",
    "FullBackupInspect",
    "SeekDuration",
    "GpuEngine",
    "OpenLocation",
    "PlacementInWidgets",
    "DropdownSearchPlaceholder",
    "DropdownNoResults",
    "WeatherDetectLocation",
    "SettingDescWeatherDetectLocation",
    // Window picker and magnification labels.
    "WindowPickerTitle",
    "WindowPickerPrevious",
    "WindowPickerNext",
    "WindowPickerPage",
    "MagnificationExpandsDock",
    "MagnificationExpandsDockDescription",
    // Search, alignment, preview, focus and widget labels.
    "SearchNoResults",
    "ContentAlignStart",
    "ContentAlignCenter",
    "ContentAlignEnd",
    "FocusMinutesLabel",
    "FocusBreakMinutesLabel",
    "FocusSessionsLabel",
    "WidgetDensityCompact",
    "WidgetDensityFull",
    "AiUsageRingLabel",
    "WidgetCrypto",
    "CryptoWatchlist",
    "CryptoWatchlistDescription",
    "CryptoWatchlistSelected",
    "CryptoQuote",
    "CryptoQuoteDescription",
    "CryptoRefresh",
    "CryptoRefreshDescription",
    "CryptoPeriod",
    "CryptoPeriodDescription",
    "CryptoPeriodHour",
    "CryptoPeriodDay",
    "CryptoPeriodWeek",
    "CryptoSource",
    "CryptoPrice",
    "CryptoChange",
    "CryptoHistory",
    "CryptoAsOf",
    "CryptoLastClosedAt",
    "CryptoFetchedAt",
    "CryptoLoading",
    "CryptoAvailable",
    "CryptoUnavailable",
    "CryptoFailed",
    "CryptoStale",
    "CryptoAssetUnavailable",
    // Developer analytics widgets (Plausible, DataFast, Dub).
    "WidgetCategoryDeveloper",
    "WidgetDevPlausible",
    "WidgetDevDataFast",
    "WidgetDevDub",
    "AnalyticsVisitors",
    "AnalyticsPageviews",
    "AnalyticsClicks",
    "AnalyticsTrend",
    "AnalyticsDailyBreakdown",
    "AnalyticsApiKeyLabel",
    "AnalyticsSiteDomainLabel",
    // Brightness widget labels rendered by the dock chip, flyout and island.
    "WidgetBrightness",
    "BrightnessLinkAll",
    "BrightnessLinked",
    "BrightnessDdcUnavailable",
    "BrightnessDetecting",
    "BrightnessNoMonitors",
    "BrightnessDisplayCount",
    "WidgetSocialYouTube",
    "WidgetSocialTwitch",
    "WidgetSocialKick",
    "WidgetSocialInstagram",
    "WidgetSocialX",
    "SocialSubscribers",
    "SocialFollowerShort",
    "SocialFollowingShort",
    "SocialSubscriberShort",
    "SocialHandleLabel",
    "SocialSetupHint",
    "SocialStatusConnected",
    "SocialStatusConfigure",
];

#[test]
fn every_ai_usage_label_exists_in_every_locale() {
    for tag in LANGS {
        for key in AI_KEYS {
            assert_ne!(i18n::t(key.locale(tag)), *key, "{tag} missing AI key {key}");
        }
    }
}

#[test]
fn every_new_feature_label_exists_in_every_locale() {
    for tag in LANGS {
        for key in FEATURE_KEYS {
            assert_ne!(
                i18n::t(key.locale(tag)),
                *key,
                "{tag} missing feature key {key}"
            );
        }
    }
}

#[test]
fn formatted_labels_keep_their_placeholders_replaceable() {
    for tag in LANGS {
        let formatted = i18n::t("PrayerRemaining".locale(tag)).replace("{0}", "15");
        // Every listed tag is valid, so the localized template must be substituted.
        assert!(formatted.contains("15"), "{tag}: {formatted}");
        assert!(!formatted.contains("{0}"), "{tag}: {formatted}");
    }
}

#[test]
fn prayer_reminder_templates_keep_their_placeholders_replaceable() {
    for tag in LANGS {
        let formatted = i18n::t("PrayerReminderTitleLead".locale(tag))
            .replace("{0}", "Asr")
            .replace("{1}", "5");
        assert!(formatted.contains("Asr"), "{tag}: {formatted}");
        assert!(formatted.contains('5'), "{tag}: {formatted}");
        assert!(
            !formatted.contains("{0}") && !formatted.contains("{1}"),
            "{tag}: {formatted}"
        );
        let remaining = i18n::t("PrayerRemaining".locale(tag)).replace("{0}", "42");
        assert!(
            remaining.contains("42") && !remaining.contains("{0}"),
            "{tag}: {remaining}"
        );
    }
}

#[test]
fn locale_key_counts_stay_at_the_contract_value() {
    let reference = i18n::key_count(i18n::DEFAULT_LANGUAGE);
    assert!(
        reference > 0,
        "{} has an empty catalog",
        i18n::DEFAULT_LANGUAGE
    );
    for tag in LANGS {
        assert_eq!(
            i18n::key_count(tag),
            reference,
            "{tag} key count drifted from {}",
            i18n::DEFAULT_LANGUAGE
        );
    }
}

#[test]
fn unsupported_cultures_fall_back_without_panicking() {
    assert_eq!(i18n::t("Settings".locale("xx-YY")), "Settings");
    assert_eq!(i18n::key_count("xx-YY"), 0);
    assert_eq!(i18n::keys("xx-YY"), [] as [std::string::String; 0]);
}
