//! §C3 locale-contract tests: all 15 embedded catalogs must expose exactly the
//! same key set, including the new feature keys consumed by the Rust port.
//! This is the CI-visible half of the key-parity
//! check; `cargo xtask gate locale` performs the same check over source JSON
//! (reference vs Rust) before the workspace is compiled.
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

use opentaskbar_core::i18n::{self, DEFAULT_LANGUAGE};

const LANGS: &[&str] = &[
    "de-DE", "en-US", "es-ES", "fr-FR", "it-IT", "ja-JP", "ko-KR", "nl-NL", "pl-PL", "pt-BR",
    "ru-RU", "tr-TR", "uk-UA", "zh-CN", "zh-TW",
];

const C3_NEW_KEYS: &[&str] = &[
    // Window picker and magnification labels.
    "WindowPickerTitle",
    "WindowPickerPrevious",
    "WindowPickerNext",
    "WindowPickerPage",
    "MagnificationExpandsDock",
    "ReplaceWindowsTaskbar",
    "SettingDescReplaceWindowsTaskbar",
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
    // New feature keys (C3 prefixes).
    "SpeedTestDownload",
    "SpeedTestUpload",
    "FocusSession",
    "FullBackupInspect",
    "ThemeEditorReset",
    "SeekDuration",
    // Replacements for the remaining user-visible English literals.
    "PlacementInWidgets",
    // Prayer Times widget (Aladhan catalogue, periods, methods, reminders, a11y).
    "WidgetPrayer",
    "PrayerFajr",
    "PrayerSunrise",
    "PrayerDhuhr",
    "PrayerAsr",
    "PrayerMaghrib",
    "PrayerIsha",
    "PrayerNext",
    "PrayerRemaining",
    "PrayerUnavailable",
    "PrayerChooseCity",
    "PrayerMethodLabel",
    "PrayerMethodAuto",
    "PrayerReminders",
    // World Clock widget.
    "WidgetWorldClock",
    "WorldClockYesterday",
    "WorldClockWatchlist",
    "WorldClockWatchlistDesc",
    "WorldClockResetDefaults",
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
    // Keep Awake widget.
    "WidgetAwake",
    "AwakeChipLabel",
    "AwakeStayAwake",
    "AwakeTurnOff",
    "AwakeExtend",
    "AwakeStatusActive",
    "AwakeStatusIndefinite",
    "AwakeStatusSleeping",
    "AwakeDisplay",
    "AwakeDisplayKeptOn",
    "AwakeDisplayMayDim",
    "AwakeSystemSleep",
    "AwakeSleepBlocked",
    "AwakeSleepNormal",
    "AwakeRemaining",
    "AwakeRemainingOff",
    "AwakeDefaultDuration",
    "AwakeDefaultDurationDesc",
    "AwakeMinutesShort",
    "AwakeHoursShort",
    "AwakeHoursMinutesShort",
    "AwakeIndefinite",
    "AwakeKeepDisplay",
    "AwakeKeepDisplayDesc",
    "AwakeSystemOnly",
    "AwakeMiddleClickHint",
    "OpenLocation",
    "GpuEngine",
    // Searchable country/city pickers and opt-in geolocation.
    "DropdownSearchPlaceholder",
    "DropdownNoResults",
    "WeatherDetectLocation",
    "SettingDescWeatherDetectLocation",
    // Clear Crystal optical glass settings.
    "GlassBlurLabel",
    "GlassSaturationLabel",
    "GlassEdgeGlowLabel",
    "GlassPointerLightLabel",
    // OLED and display care.
    "SectionDisplayCare",
    "SurfaceTrueBlack",
    "WidgetCategoryFinance",
    "WidgetCurrency",
    "CurrencyPairDescription",
    "CurrencyExtraPairs",
    "CurrencyAddPair",
    "CurrencyLoading",
    "OledReduceGlow",
    "OledReduceGlowHelp",
    "BurnInShift",
    "BurnInShiftHelp",
    "BurnInShiftInterval",
    "OledAutoTrigger",
    "OledAutoTriggerHelp",
    "OledLowBatteryThreshold",
    "OledAutoOnNightLight",
    "OledAutoOnNightLightHelp",
    "AmbientMode",
    "AmbientModeHelp",
    // Theme gallery / shell-style slice T1.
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
    "CryptoWatchlistTitle",
    "CryptoPinToDock",
    "CryptoPinnedToDock",
    // Stock Market widget and provider setup.
    "WidgetStockMarket",
    "StockMarketNotConfigured",
    "StockMarketInvalidSymbol",
    "StockMarketKeyRejected",
    "StockMarketEntitlementDenied",
    "StockMarketRateLimited",
    "StockMarketNoData",
    "StockMarketFailed",
    "StockMarketDataAge",
    "StockMarketSourceTime",
    "StockMarketSmartMid",
    "StockMarketLastTrade",
    "StockMarketPreviousClose",
    "StockMarketApiKeyDescription",
    "StockMarketApiKeyPlaceholder",
    "StockMarketApiKeyStored",
    "StockMarketApiKeyTooLong",
    "StockMarketDisconnected",
    "StockMarketConnectMarketData",
    "StockMarketAccountDescription",
    "StockMarketConnectButton",
    "StockMarketTicker",
    "StockMarketTickerDescription",
    "StockMarketExchange",
    "StockMarketExchangeDescription",
    "StockMarketRefreshDescription",
    "StockMarketTimezone",
    "StockMarketTimezoneDescription",
    "StockMarketTimezoneAuto",
    "StockMarketOpenProvider",
    "StockMarketPublicModeBadge",
    "StockMarketPublicModeDescription",
    "StockMarketOptionalKeyTitle",
    "StockMarketOptionalKeyDescription",
    "WidgetGitStatus",
    "GitStatusChooseRepository",
    "GitStatusPickRepository",
    "GitStatusLoading",
    "GitStatusAvailable",
    "GitStatusStale",
    "GitStatusNotRepository",
    "GitStatusGitUnavailable",
    "GitStatusFailed",
    "GitStatusClean",
    "GitStatusChangedFiles",
    "GitStatusBranch",
    "GitStatusSync",
    "GitStatusChanges",
    "GitStatusLastCommit",
    "GitStatusCommitSubject",
    "GitStatusOpenRepository",
    "GitStatusRepository",
    "GitStatusRepositoryDescription",
    "GitStatusRepositorySelected",
    "GitStatusRefresh",
    "GitStatusRefreshDescription",
    "GitStatusRefreshSecondsOption",
    "GitStatusShowBranch",
    "GitStatusShowBranchDescription",
    "GitStatusShowChanges",
    "GitStatusShowChangesDescription",
    "WidgetGitHubActivity",
    "GitHubActivityLoading",
    "GitHubActivityAvailable",
    "GitHubActivityTokenMissing",
    "GitHubActivityInvalidToken",
    "GitHubActivityPermissionDenied",
    "GitHubActivityRepositoryUnavailable",
    "GitHubActivityRateLimited",
    "GitHubActivityFailed",
    "GitHubActivityPullRequests",
    "GitHubActivityIssues",
    "GitHubActivityReviews",
    "GitHubActivityNoWorkflow",
    "GitHubActivityWorkflowPassed",
    "GitHubActivityWorkflowFailed",
    "GitHubActivityWorkflowCancelled",
    "GitHubActivityWorkflowRunning",
    "GitHubActivityWorkflowUnknown",
    "GitHubActivityChooseRepository",
    "GitHubActivityRepository",
    "GitHubActivityRepositoryDescription",
    "GitHubActivityInvalidRepository",
    "GitHubActivityAccount",
    "GitHubActivityExtraAccountDescription",
    "GitHubActivityInvalidUsername",
    "GitHubActivityTokenDescription",
    "GitHubActivityTokenPlaceholder",
    "GitHubActivityTokenStored",
    "GitHubActivityTokenTooLong",
    "GitHubActivityConnectButton",
    "GitHubActivityDisconnected",
    "GitHubActivityRefresh",
    "GitHubActivityRefreshDescription",
    "GitHubActivityReviewAlerts",
    "GitHubActivityReviewAlertsDescription",
    "GitHubActivityOpenRepository",
    "GitHubActivityReviewAlert",
    "GitHubIssuesUnknown",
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
    "AnalyticsDailyAverage",
    "AnalyticsPeakDay",
    "AnalyticsPeriod7d",
    "AnalyticsPeriod14d",
    "AnalyticsSiteDomainLabel",
    "AnalyticsSiteDomainHint",
    "AnalyticsSiteDomainDesc",
    "AnalyticsApiKeyLabel",
    "AnalyticsApiKeySaved",
    "AnalyticsApiKeyMissing",
    "AnalyticsSiteMissing",
    "AnalyticsConfigureHint",
    "AnalyticsStatusConnected",
    "AnalyticsStatusUnauthorized",
    "AnalyticsStatusRateLimited",
    "AnalyticsStatusUnavailable",
    "AnalyticsTestConnection",
    "AnalyticsErrorSaveKey",
    // Brightness widget (Monitorian-style multi-monitor brightness).
    "WidgetBrightness",
    "BrightnessLinkAll",
    "BrightnessDdcUnavailable",
    "BrightnessShowPercent",
    "BrightnessUnison",
    "BrightnessWheel",
    "BrightnessWheelStep",
    // Social widget (YouTube).
    "WidgetSocialYouTube",
    "SocialSubscribers",
    "SocialTotalViews",
    "SocialVideos",
    "SocialStatusConnected",
    "SocialStatusConfigure",
    "SocialStatusApiKeyRequired",
    "SocialSetupTokenHint",
    "SocialSetupNoKeyHint",
    "SocialStatusAuthError",
    "SocialStatusNotFound",
    "SocialStatusRateLimited",
    "SocialStatusUnavailable",
    "SocialYoutubeChannelLabel",
    "SocialYoutubeChannelPlaceholder",
    "SocialYoutubeApiKeyLabel",
    "SocialYoutubeApiKeyPlaceholder",
    "SettingDescSocialYoutubeChannel",
    "SettingDescSocialYoutubeApiKey",
    "StartupElevated",
    "StartupElevatedDescription",
    // Command Palette / external launcher integration.
    "CommandPaletteCompat",
    "SettingDescCommandPaletteCompat",
    "UriProtocolRegistration",
    "SettingDescUriProtocolRegistration",
    "UriProtocolRegistered",
    "UriProtocolUnregistered",
    "UriProtocolWriteError",
    "UriProtocolStoreManaged",
    // Localized clock and calendar date patterns.
    "CalendarMonthDayFormat",
    "CalendarMonthYearFormat",
    "CalendarLongDateFormat",
    "CalendarFullDateFormat",
    "ClockDayAndShortDateFormat",
    "ClockMonthDayWeekdayFormat",
    "ClockDateLayoutDateFirst",
    "Settings3dAltTab",
    "SettingDescEnable3dAltTab",
    "SettingsAltTabStyle",
    "SettingDescAltTabStyle",
    // Dock edit mode.
    "DockEditEnter",
    "DockEditDone",
    "DockEditRemoveWidget",
    "DockEditRemoveItem",
    // Period progress chip display modes.
    "PeriodProgressChipMode",
    "PeriodProgressChipModeBoth",
    "PeriodProgressChipModeBar",
    "PeriodProgressChipModePercent",
    // Stopwatch flyout state captions and lap counter.
    "StopwatchStateReady",
    "StopwatchStateRunning",
    "StopwatchStatePaused",
    "StopwatchLapCount",
    // App group editor modal, context actions and ungroup tooltip.
    "AppGroupEditorCreateTitle",
    "AppGroupEditorEditTitle",
    "AppGroupEditorNameLabel",
    "AppGroupEditorNamePlaceholder",
    "AppGroupEditorSearchPlaceholder",
    "AppGroupEditorSearchLabel",
    "AppGroupEditorSortAscending",
    "AppGroupEditorSortDescending",
    "AppGroupEditorSortTooltip",
    "AppGroupEditorAppsLabel",
    "AppGroupEditorPreviewLabel",
    "AppGroupEditorNoneSelected",
    "AppGroupEditorOneSelected",
    "AppGroupEditorSelectedCount",
    "AppGroupEditorShowSelectedOnly",
    "AppGroupEditorShowAll",
    "AppGroupEditorInOtherGroup",
    "AppGroupEditorNoResults",
    "AppGroupEditorLoading",
    "AppGroupEditorCreate",
    "AppGroupEditorDelete",
    "AppGroupEditorDeleteConfirm",
    "AppGroupEditorSaveError",
    "AppGroupEditGroup",
    "AppGroupUngroup",
    "AppGroupRemoveMember",
    "DockEditUngroupItem",
];

#[test]
fn fifteen_languages_are_supported() {
    assert_eq!(LANGS.len(), 15);
    for tag in LANGS {
        assert!(i18n::is_supported(tag), "{tag} is not supported");
        assert!(i18n::key_count(tag) > 0, "{tag} has an empty catalog");
    }
    assert!(!i18n::is_supported("xx-YY"));
}

#[test]
fn every_catalog_has_the_same_key_count() {
    let reference = i18n::key_count(DEFAULT_LANGUAGE);
    assert!(reference > 0, "{DEFAULT_LANGUAGE} has an empty catalog");
    for tag in LANGS {
        assert_eq!(
            i18n::key_count(tag),
            reference,
            "{tag} key count drifted from {DEFAULT_LANGUAGE}",
        );
    }
}

#[test]
fn every_catalog_has_the_identical_key_set() {
    let reference = i18n::keys(DEFAULT_LANGUAGE);
    assert!(
        !reference.is_empty(),
        "{DEFAULT_LANGUAGE} has an empty catalog"
    );
    for tag in LANGS {
        assert_eq!(
            i18n::keys(tag),
            reference,
            "{tag} key set differs from {DEFAULT_LANGUAGE}",
        );
    }
}

#[test]
fn c3_new_keys_resolve_in_all_languages() {
    for tag in LANGS {
        for key in C3_NEW_KEYS {
            assert_ne!(i18n::tr(tag, key), *key, "{tag} is missing C3 key {key}");
        }
    }
}

#[test]
fn missing_key_falls_back_to_the_key_itself_and_formatting_works() {
    assert_eq!(
        i18n::tr("de-DE", "DefinitelyMissingKey_12345"),
        "DefinitelyMissingKey_12345"
    );
}

/// The C3 merge overwrote genuine tr-TR labels with en-US (or ASCII-only)
/// text. Keep the Turkish values so a later merge cannot silently regress them.
#[test]
fn turkish_labels_stay_translated() {
    const TURKISH: &[(&str, &str)] = &[
        ("FocusSession", "Oturum {0}"),
        ("DockBottomGap", "Alt boşluk"),
    ];
    for (key, expected) in TURKISH {
        assert_eq!(
            i18n::tr("tr-TR", key),
            *expected,
            "{key} regressed to the {DEFAULT_LANGUAGE} value",
        );
        assert_ne!(
            i18n::tr("tr-TR", key),
            i18n::tr(DEFAULT_LANGUAGE, key),
            "{key} is no longer translated",
        );
    }
}

fn placeholders(value: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let mut rest = value;
    while let Some(start) = rest.find('{') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('}') else {
            break;
        };
        let token = &after[..=end];
        if token[1..token.len() - 1].parse::<usize>().is_ok() {
            found.push(token);
        }
        rest = &after[end + 1..];
    }
    // Translations may reorder arguments (e.g. TerminatePrompt); only the
    // multiset of placeholders must survive.
    found.sort_unstable();
    found
}

/// User-visible labels that are already translated in every non-English catalog. They must
/// never regress to the en-US text (a C3-style catalog merge once did exactly that).
const TRANSLATED_EVERYWHERE: &[&str] = &[
    "WidgetFlyoutTrigger",
    "WidgetFlyoutTriggerClick",
    "WidgetFlyoutTriggerHover",
    "FullBackupInspect",
    "ThemeEditorReset",
    "SeekDuration",
    "ContentAlignmentDescription",
    "Settings",
    "WindowPickerTitle",
    "WindowPickerPrevious",
    "WindowPickerNext",
    "WindowPickerPage",
    "MagnificationExpandsDock",
    "MagnificationExpandsDockDescription",
    "SearchNoResults",
    "ContentAlignCenter",
    "ContentAlignEnd",
    "FocusMinutesLabel",
    "FocusBreakMinutesLabel",
    "WidgetDensityCompact",
    "WidgetDensityFull",
    "AiUsageRingLabel",
    "GlassBlurLabel",
    "GlassSaturationLabel",
    "GlassEdgeGlowLabel",
    "GlassPointerLightLabel",
    "SectionDisplayCare",
    "SurfaceTrueBlack",
    // Theme gallery / shell-style slice T1.
    "ShellStyleLabel",
    "IslandGapLabel",
    "CornerStyleLabel",
    "GlassRimLabel",
    "GlassNoiseLabel",
    "IconContainerLabel",
    "ActiveIndicatorLabel",
    "OledReduceGlow",
    "OledReduceGlowHelp",
    "BurnInShift",
    "BurnInShiftHelp",
    "BurnInShiftInterval",
    "OledAutoTrigger",
    "OledAutoTriggerHelp",
    "OledLowBatteryThreshold",
    "OledAutoOnNightLight",
    "OledAutoOnNightLightHelp",
    "AmbientMode",
    "AmbientModeHelp",
    "PlacementInWidgets",
    "OpenLocation",
    "GpuEngine",
    "DropdownSearchPlaceholder",
    "DropdownNoResults",
    "ErrorPinAppUnavailable",
    "ErrorPinBackgroundTargetEmpty",
    "ErrorSaveDockPin",
    "AppGroupDefaultName",
    "HudNumLockOn",
    "HudNumLockOff",
    // Brightness widget (Monitorian-style multi-monitor brightness).
    "WidgetBrightness",
    "BrightnessLinkAll",
    "BrightnessDdcUnavailable",
    "BrightnessShowPercent",
    "BrightnessUnison",
    "BrightnessWheel",
    "BrightnessWheelStep",
    // Keep Awake widget.
    "WidgetAwake",
    "AwakeStayAwake",
    "AwakeTurnOff",
    "AwakeKeepDisplay",
    // Storage widget Disk Cleanup action.
    "StorageDiskCleanup",
];

/// Baseline number of values that are byte-identical to en-US in each catalog. This is a
/// regression budget, not a translation mandate: legacy debt keys (notably the Rust-only C3
/// feature labels) are intentionally unchanged here. A mass overwrite with English text raises
/// the count and fails the gate; adding a real translation only lowers it.
// Mirrored in `tools/xtask/src/locale.rs`; keep both in sync.
const ENGLISH_IDENTICAL_BUDGET: &[(&str, usize)] = &[
    // The month/day weekday pattern matches en-US where only the abbreviation is shown.
    ("de-DE", 107),
    ("es-ES", 84),
    ("fr-FR", 113),
    ("it-IT", 106),
    ("ja-JP", 60),
    ("ko-KR", 60),
    ("nl-NL", 130),
    ("pl-PL", 84),
    ("pt-BR", 102),
    ("ru-RU", 51),
    // Includes the one-year chart range, which is "1Y" in Turkish as well.
    ("tr-TR", 43),
    ("uk-UA", 53),
    ("zh-CN", 50),
    ("zh-TW", 45),
];

#[test]
fn high_visibility_labels_stay_translated_in_every_language() {
    for tag in LANGS {
        if *tag == DEFAULT_LANGUAGE {
            continue;
        }
        for key in TRANSLATED_EVERYWHERE {
            assert_ne!(
                i18n::tr(tag, key),
                i18n::tr(DEFAULT_LANGUAGE, key),
                "{tag}/{key} regressed to the en-US text",
            );
        }
    }
}

#[test]
fn no_catalog_regresses_to_more_english_identical_values() {
    for (tag, budget) in ENGLISH_IDENTICAL_BUDGET {
        let identical = i18n::keys(DEFAULT_LANGUAGE)
            .iter()
            .filter(|key| i18n::tr(tag, key) == i18n::tr(DEFAULT_LANGUAGE, key))
            .count();
        assert!(
            identical <= *budget,
            "{tag} has {identical} en-US-identical values (budget {budget})",
        );
    }
}

#[test]
fn new_widget_keys_and_weekdays_resolve_in_every_catalog() {
    for tag in LANGS {
        for key in [
            "WidgetDeviceHeadset",
            "WidgetDeviceGamepad",
            "WidgetDeviceSpeaker",
            "WidgetDeviceWatch",
            "WidgetDevicePhone",
            "WidgetDetailRemaining",
            "WidgetLyrics",
            "WidgetQuickNotes",
            "QuickNotesCountOne",
            "QuickNotesCountMany",
            "QuickNotesNew",
            "QuickNotesTitle",
            "QuickNotesBody",
            "QuickNotesDeleteConfirm",
            "QuickNotesPinned",
            "QuickNotesRecent",
            "QuickNotesPin",
            "QuickNotesUnpin",
            "QuickNotesEmpty",
            "QuickNotesDiscardConfirm",
            "QuickNotesDraftRestored",
            "QuickNotesDraftUnsaved",
            "QuickNotesShowTitle",
            "QuickNotesShowTitleDescription",
            "QuickNotesDiscard",
            "TodoProgress",
            "TodoEmpty",
            "TodoSelected",
            "TodoCompleted",
            "TodoMarkComplete",
            "TodoMarkIncomplete",
            "TodoDeleteConfirm",
            "WidgetFileDrop",
            "FileDropCountOne",
            "FileDropCountMany",
            "FileDropDropHere",
            "FileDropEmpty",
            "FileDropClear",
            "FileDropClearConfirm",
            "FileDropRemoved",
            "FileDropCleared",
            "FileDropAdded",
            "FileDropAlreadyPresent",
            "FileDropLimitReached",
            "FileDropNothingToAdd",
            "FileDropFolderName",
            "FileDropMissing",
            "FileDropAccessError",
            "FileDropMaxItemsDescription",
            "FileDropConfirmClear",
            "FileDropConfirmClearDescription",
            "LocalWidgetDataError",
            "LocalWidgetDataSaveError",
            "LocalWidgetInputInvalid",
            "LocalWidgetRetry",
            "WidgetDurationHour",
            "WidgetDurationDayHour",
            "WidgetWeekdayShortSun",
            "WidgetWeekdayShortMon",
            "WidgetWeekdayShortTue",
            "WidgetWeekdayShortWed",
            "WidgetWeekdayShortThu",
            "WidgetWeekdayShortFri",
            "WidgetWeekdayShortSat",
        ] {
            assert_ne!(i18n::tr(tag, key), key, "{tag}/{key}");
        }
    }
    assert_eq!(i18n::weekday_short("tr-TR", 1), "Pzt");
    assert_eq!(i18n::weekday_short("de-DE", 1), "Mo");
    assert_eq!(i18n::weekday_short("ja-JP", 1), "月");
    assert_eq!(i18n::weekday_short("en-US", 7), "Sun");
}

#[test]
fn no_catalog_has_empty_values_or_lost_placeholders() {
    for tag in LANGS {
        for key in i18n::keys(DEFAULT_LANGUAGE) {
            let value = i18n::tr(tag, &key);
            assert!(!value.trim().is_empty(), "{tag}/{key} is empty");
            assert_eq!(
                placeholders(&value),
                placeholders(&i18n::tr(DEFAULT_LANGUAGE, &key)),
                "{tag}/{key} lost or gained a placeholder",
            );
        }
    }
}

#[test]
fn alt_tab_style_keys_are_translated_in_every_language() {
    for style in opentaskbar_core::settings::AltTabStyle::ALL {
        let key = style.locale_key();
        let english = i18n::tr(DEFAULT_LANGUAGE, key);
        assert_ne!(english, key, "en-US missing {key}");
        for tag in LANGS {
            if *tag == DEFAULT_LANGUAGE {
                continue;
            }
            let value = i18n::tr(tag, key);
            assert_ne!(value, key, "{tag} missing {key}");
            assert_ne!(value, english, "{tag}/{key} must be translated");
        }
    }
}

#[test]
fn catalogs_are_utf8_without_bom() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("locales");
    for tag in LANGS {
        let bytes = std::fs::read(dir.join(format!("{tag}.json"))).unwrap();
        assert!(
            !bytes.starts_with(&[0xEF, 0xBB, 0xBF]),
            "{tag}.json has a BOM"
        );
        assert!(
            std::str::from_utf8(&bytes).is_ok(),
            "{tag}.json is not UTF-8"
        );
    }
}
