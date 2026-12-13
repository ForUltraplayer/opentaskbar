use super::*;

#[test]
fn all_fifteen_catalogs_are_embedded() {
    assert_eq!(LANGUAGES.len(), 15);
    for (tag, _) in LANGUAGES {
        assert!(is_supported(tag), "{tag} missing");
        assert!(!tr(tag, "Settings").is_empty(), "{tag} has no Settings key");
    }
}

#[test]
fn taiwan_uses_a_traditional_chinese_catalog_and_windows_language_id() {
    let _guard = LanguageGuard;
    assert!(is_supported("zh-TW"));
    assert_eq!(display_name("zh-TW"), "中文(台灣)");
    assert_eq!(tr("zh-TW", "Settings"), "設定");
    assert_ne!(tr("zh-TW", "Settings"), tr("zh-CN", "Settings"));
    assert!(set_language("zh-tw"));
    assert_eq!(language(), "zh-TW");
    assert_eq!(t("Settings"), "設定");
    assert_eq!(language_for_langid(0x0404), "zh-TW");
    assert_eq!(language_for_langid(0x0c04), "zh-TW");
    assert_eq!(language_for_langid(0x1404), "zh-TW");
    assert_eq!(language_for_langid(0x0804), "zh-CN");
    assert_eq!(language_for_langid(0x1004), "zh-CN");
    assert_eq!(language_for_langid(0x0004), "zh-CN");
}

#[test]
fn ukrainian_windows_language_id_picks_the_ukrainian_catalog() {
    // LANG_UKRAINIAN is 0x22 (uk-UA is 0x0422); 0x17 is LANG_ROMANSH.
    assert_eq!(language_for_langid(0x0422), "uk-UA");
    assert_eq!(language_for_langid(0x0417), DEFAULT_LANGUAGE);
}

#[test]
fn english_catalog_covers_more_than_a_thousand_keys() {
    assert!(key_count(DEFAULT_LANGUAGE) > 1000);
}

#[test]
fn fallback_goes_to_english_for_a_missing_key() {
    assert_eq!(
        tr("tr-TR", "DefinitelyMissingKey_12345"),
        "DefinitelyMissingKey_12345"
    );
    assert_eq!(tr("tr-TR", "Settings"), "Ayarlar");
}

/// Restores the default language even when an assertion fails, so a language-mutating
/// test cannot leak state into other tests running in the same process.
struct LanguageGuard;
impl Drop for LanguageGuard {
    fn drop(&mut self) {
        let _ = set_language(DEFAULT_LANGUAGE);
    }
}

#[test]
fn format_replaces_placeholders() {
    // Use an explicit culture: the global active language is mutable and other tests
    // exercise `set_language`, so `t()` here would make this test order-dependent.
    let template = tr(DEFAULT_LANGUAGE, "CountdownEditingHelp");
    let formatted = t_fmt_culture(DEFAULT_LANGUAGE, "CountdownEditingHelp", &["1", "1440"]);
    assert!(formatted.contains('1'));
    assert!(formatted.contains("1440"));
    assert!(!formatted.contains("{0}"));
    assert!(template.contains("minutes"));
}

#[test]
fn substitution_does_not_rescan_inserted_arguments() {
    assert_eq!(substitute_placeholders("{0} {1}", &["{1}", "b"]), "{1} b");
    let args: Vec<String> = (0..11).map(|i| format!("a{i}")).collect();
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    assert_eq!(substitute_placeholders("{10} {1}", &refs), "a10 a1");
    assert_eq!(
        substitute_placeholders("{0} {x} {{2}", &["A"]),
        "A {x} {{2}"
    );
}

#[test]
fn set_language_normalizes_and_rejects_unknown_tags() {
    let _guard = LanguageGuard;
    assert!(set_language("TR-tr"));
    assert_eq!(language(), "tr-TR");
    assert!(!set_language("xx-YY"));
    assert_eq!(language(), "tr-TR");
}

#[test]
fn all_catalogs_share_one_identical_key_set() {
    let reference = keys(DEFAULT_LANGUAGE);
    assert!(!reference.is_empty(), "the en-US catalog must not be empty");
    for (tag, _) in LANGUAGES {
        assert_eq!(key_count(tag), reference.len(), "{tag} key count differs");
        assert_eq!(keys(tag), reference, "{tag} key set differs");
    }
    assert_eq!(key_count("xx-YY"), 0);
}

#[test]
fn contract_keys_resolve_in_every_catalog() {
    const NEW_KEYS: &[&str] = &[
        "ErrorPinAppUnavailable",
        "ErrorPinBackgroundTargetEmpty",
        "ErrorSaveDockPin",
        "AppGroupDefaultName",
        "HudNumLockOn",
        "HudNumLockOff",
        "OpenMicrosoftStore",
        "StoreUpdates",
        "PrivacyPolicy",
        // Window picker and magnification labels.
        "WindowPickerTitle",
        "WindowPickerPrevious",
        "WindowPickerNext",
        "WindowPickerPage",
        "MagnificationExpandsDock",
        "MagnificationExpandsDockDescription",
        // Settings, focus and widget labels.
        "SearchNoResults",
        "ContentAlignStart",
        "ContentAlignCenter",
        "ContentAlignEnd",
        "PreviewDisabledHint",
        "QuickNoNetworks",
        "QuickWifiLocationRequired",
        "QuickOpenLocationSettings",
        "FocusMinutesLabel",
        "FocusBreakMinutesLabel",
        "FocusSessionsLabel",
        "WidgetDensityCompact",
        "WidgetDensityFull",
        "AiUsageRingLabel",
        // Rust workspace feature keys (C3 prefixes).
        "SpeedTestDownload",
        "SpeedTestUpload",
        "SpeedTestJitter",
        "SpeedTestResult",
        "SpeedTestRunning",
        "FocusBreakTitle",
        "FocusBreakStart",
        "FocusBreakSkip",
        "FocusBreakCountdown",
        "FocusBreakComplete",
        "FocusSession",
        "RadioWifi",
        "RadioBluetooth",
        "RadioOn",
        "RadioOff",
        "FullBackupInspect",
        "FullBackupContents",
        "ThemeEditorTitle",
        "ThemeEditorSave",
        "ThemeEditorReset",
        "ThemeEditorToken",
        "ThemeEditorAdvanced",
        "ThemeEditorAutosave",
        "SeekTo",
        "SeekLabel",
        "SeekDuration",
        "SeekUnavailable",
        "HardwareUnavailable",
        "StartMenuOpen",
        "StartMenuClose",
        "StartMenuToggle",
        "ProfileHiddenApps",
        // Keys replacing the last user-visible English literals.
        "PlacementInWidgets",
        "WidgetPrayer",
        "PrayerFajr",
        "PrayerSunrise",
        "PrayerDhuhr",
        "PrayerAsr",
        "PrayerMaghrib",
        "PrayerIsha",
        "PrayerNext",
        "PrayerCurrent",
        "PrayerRemaining",
        "PrayerUnavailable",
        "PrayerChooseCity",
        "PrayerMethodLabel",
        "PrayerMethodAuto",
        "PrayerReminders",
        "PrayerRemindersDesc",
        "PrayerReminderAtTime",
        "PrayerReminderLead5",
        "PrayerReminderLead10",
        "PrayerReminderLead15",
        "PrayerReminderTitleLead",
        "PrayerCityLabel",
        "PrayerCountryLabel",
        "PrayerStatusFetching",
        "PrayerStatusCooldown",
        "PrayerStatusCached",
        "PrayerA11yNext",
        "PrayerA11yCurrent",
        "PrayerDismiss",
        "OpenLocation",
        "GpuEngine",
        // Searchable location pickers and opt-in geolocation.
        "DropdownSearchPlaceholder",
        "DropdownNoResults",
        "WeatherLocationUsed",
        "WeatherDetectLocation",
        "SettingDescWeatherDetectLocation",
        // Theme gallery / shell-style slice T1.
        "QuickThemeSwitcher",
        "ShellStyleLabel",
        "IslandGapLabel",
        "ClipboardCollection",
        "ClipboardConsentQuestion",
        "ClipboardConsentBody",
        "ClipboardProtectedFormatsNotice",
        "ClipboardKeepOff",
        "ClipboardEnableHistory",
        "ClipboardClearConfirm",
        "ClipboardUnknownSource",
        "ClipboardPinned",
        "ClipboardRetention",
        "ClipboardRetentionDescription",
        "ClipboardMaxItemsDescription",
        "ClipboardExcludedApps",
        "ClipboardExcludedAppsDescription",
        "ClipboardSelectExcludedApp",
        "ClipboardCleared",
        "ClipboardText",
        "ClipboardImage",
        "ClipboardLink",
        "ClipboardLastCopied",
        "ClipboardDaysSuffix",
        "ClipboardManageExcludedApps",
        "WidgetCategoryFinance",
        "WidgetCurrency",
        "WidgetCurrencyDescription",
        "CurrencyBase",
        "CurrencyQuote",
        "CurrencyPairDescription",
        "CurrencyRefresh",
        "CurrencyRefreshDescription",
        "CurrencyRefreshEvery",
        "CurrencyShowChange",
        "CurrencyShowChangeDescription",
        "CurrencyExtraPairs",
        "CurrencyExtraPairsDescription",
        "CurrencyAddPair",
        "CurrencyPairNumber",
        "CurrencyPair",
        "CurrencyRate",
        "CurrencyChange",
        "CurrencyPairInvalid",
        "CurrencyLoading",
        "CurrencyAvailable",
        "CurrencyUnavailable",
        "CurrencyFailed",
        "CurrencyStale",
        "WidgetCrypto",
        "WidgetCryptoDescription",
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
        // Social widget (YouTube).
        "WidgetSocialYouTube",
        "WidgetSocialYouTubeDescription",
        "SocialSubscribers",
        "SocialTotalViews",
        "SocialVideos",
        "SocialStatusConnected",
        "SocialStatusConfigure",
        "SocialStatusAuthError",
        "SocialStatusNotFound",
        "SocialStatusRateLimited",
        "SocialStatusUnavailable",
        "SettingDescSocialYoutubeChannel",
        "SettingDescSocialYoutubeApiKey",
    ];
    for (tag, _) in LANGUAGES {
        for key in NEW_KEYS {
            assert_ne!(tr(tag, key), *key, "{tag} missing {key}");
        }
    }
}

#[test]
fn catalogs_have_no_cp437_mojibake() {
    for (tag, source) in CATALOG_SOURCES {
        assert!(
            !source
                .chars()
                .any(|c| ('\u{2500}'..='\u{257F}').contains(&c)),
            "{tag} contains CP437 box-drawing mojibake"
        );
    }
    assert_eq!(
        tr("tr-TR", "UpdateAvailableTitle"),
        "OpenTaskbar Güncellemesi"
    );
    assert!(tr("tr-TR", "WidgetMediaDescription").starts_with("Çalan medya için"));
}
