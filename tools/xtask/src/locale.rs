//! Locale key-parity gate over the 15 embedded Rust catalogs.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde_json::Value;

use crate::repo_root;

const LANGS: [&str; 15] = [
    "de-DE", "en-US", "es-ES", "fr-FR", "it-IT", "ja-JP", "ko-KR", "nl-NL", "pl-PL", "pt-BR",
    "ru-RU", "tr-TR", "uk-UA", "zh-CN", "zh-TW",
];
const REQUIRED: &[&str] = &[
    "HudNumLockOn",
    "HudNumLockOff",
    "ErrorPinAppUnavailable",
    "ErrorPinBackgroundTargetEmpty",
    "ErrorSaveDockPin",
    "AppGroupDefaultName",
    "SettingsPageDisplaysDescription",
    "DisplayLayoutHeading",
    "DisplaySelectedHeading",
    "DisplayDockBehaviorHeading",
    "DisplaySetMainDock",
    "DisplayMainDockBadge",
    "DisplayFollowPrimary",
    "DisplayIslandEnabled",
    "DisplayIslandEnabledDesc",
    "DisplayIslandPositionDesc",
    "DisplayOpenSettings",
    "DisplaySingleMonitorHint",
    "DisplayDisconnectedNote",
    "ErrorWidgetOpenFolder",
    "ErrorWidgetOpenEditor",
    "ErrorWidgetRemove",
    "DynamicIslandHorizontalPosition",
    "WidgetPreviewSampleData",
    "DynamicIslandReplaceVolumeOsd",
    "SettingDescDynamicIslandReplaceVolumeOsd",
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
    // New Rust workspace feature keys.
    "SpeedTestDownload",
    "SpeedTestUpload",
    "FocusSession",
    "FullBackupInspect",
    "ThemeEditorReset",
    "SeekDuration",
    "PlacementInWidgets",
    "OpenLocation",
    "GpuEngine",
    // Folder-stack context menu labels.
    "Downloads",
    "Documents",
    "DropdownSearchPlaceholder",
    "DropdownNoResults",
    "WeatherDetectLocation",
    "SettingDescWeatherDetectLocation",
    // Developer widgets.
    "WidgetCategoryDeveloper",
    "WidgetDevGitHubActivity",
    "WidgetDevGitHubOverview",
    "WidgetDevLeetCode",
    "DeveloperConfigure",
    "DeveloperAccessDenied",
    "DeveloperAccountNotFound",
    "DeveloperRateLimited",
    "DeveloperCached",
    "DeveloperHealthy",
    "DeveloperCurrentStreak",
    "DeveloperDays",
    "DeveloperSentWeek",
    "DeveloperDelivered",
    "DeveloperDeliveryRate",
    "DeveloperAssigned",
    "DeveloperInProgress",
    "DeveloperProjectRef",
    "DeveloperRequestsDay",
    "DeveloperWeek",
    "DeveloperStreak",
    "DeveloperOpenPulls",
    "DeveloperStars",
    "DeveloperSolved",
    "DeveloperEasy",
    "DeveloperMedium",
    "DeveloperHard",
    "DeveloperActiveDays",
    "DeveloperAccessToken",
    "DeveloperGitHubToken",
    "DeveloperUsername",
    "DeveloperInvalidInput",
    "DeveloperGitHubTokenHelp",
    "DeveloperPollingHelp",
    "WidgetDevResend",
    "WidgetDevLinear",
    "WidgetDevSupabase",
    "WidgetDevGitHub",
    "DeveloperCountK",
    "DeveloperCountM",
    "DeveloperCountB",
    "DeveloperDecimal",
    // Finance / Revenue widgets.
    "WidgetCategoryFinance",
    // Prayer Times widget.
    "WidgetPrayer",
    "PrayerChooseCity",
    "PrayerReminders",
    "GlassBlurLabel",
    "GlassSaturationLabel",
    "GlassEdgeGlowLabel",
    "GlassPointerLightLabel",
    // OLED and display care.
    "SectionDisplayCare",
    "SurfaceTrueBlack",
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
    // Local Quick Notes and Todo widgets.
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
    "GitHubActivityRepositoryDuplicate",
    "GitHubActivityRepositoryLimit",
    "GitHubActivityInvalidRepository",
    "SocialFollowerTokenLabel",
    "SocialFollowerTokenPlaceholder",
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
    "WidgetEmail",
    "EmailUnread",
    "EmailUnreadCount",
    "EmailConnectedAccounts",
    "EmailClientId",
    "EmailClientIdDescription",
    "EmailClientIdConfigured",
    "EmailClientIdInvalid",
    "EmailClientIdMissing",
    "EmailClientIdChanged",
    "EmailConnect",
    "EmailConnecting",
    "EmailDisconnect",
    "EmailNotConnected",
    "EmailRefreshDescription",
    "EmailUnreadOnly",
    "EmailUnreadOnlyDescription",
    "EmailPreviewsUnavailable",
    "EmailPreviewsUnavailableDescription",
    "EmailConsentTitle",
    "EmailConsentBody",
    "EmailConsentContinue",
    "EmailAvailable",
    "EmailPartial",
    "EmailAuthenticationRequired",
    "EmailPermissionDenied",
    "EmailRateLimited",
    "EmailFailed",
    "EmailLoading",
    "EmailOpenInbox",
    "EmailConfigureClientId",
    "EmailBrowserAuthSuccess",
    "EmailBrowserAuthFailure",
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
    // Brightness widget (Monitorian-style multi-monitor brightness).
    "WidgetBrightness",
    "BrightnessLinkAll",
    "BrightnessDdcUnavailable",
    "BrightnessUnison",
    // World Clock widget.
    "WidgetWorldClock",
    "WorldClockYesterday",
    "WorldClockWatchlist",
    "WorldClockWatchlistDesc",
    "WorldClockResetDefaults",
    // Social widget (YouTube).
    "WidgetSocialYouTube",
    "SocialSubscribers",
    "SocialStatusConnected",
    "SocialStatusConfigure",
    "SocialStatusAuthError",
    "SocialStatusNotFound",
    "SocialStatusRateLimited",
    "SocialStatusUnavailable",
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
    // Markets widget.
    "WidgetMarkets",
    "MarketsPrimarySymbol",
    "SettingDescMarketsPrimarySymbol",
    "MarketsRefreshNote",
    "MarketsAssetGold",
    "MarketsChartTitle",
    "MarketsWatchlist",
    "MarketsLoading",
    "MarketsUnavailable",
    "MarketsRateLimited",
    "MarketsSourcesSubtitle",
    // Localized clock and calendar date patterns.
    "CalendarMonthDayFormat",
    "CalendarMonthYearFormat",
    "CalendarLongDateFormat",
    "CalendarFullDateFormat",
    "ClockDayAndShortDateFormat",
    "ClockMonthDayWeekdayFormat",
    "ClockDateLayoutDateFirst",
    "DisabledReasonWindowsAnimationsOff",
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

/// High-visibility labels that are already translated everywhere and must
/// never regress to the en-US text.
const HIGH_VISIBILITY: &[&str] = &[
    "WidgetEmail",
    "EmailConnect",
    "EmailConsentTitle",
    "EmailConsentBody",
    "EmailClientId",
    "EmailClientIdDescription",
    "EmailRefreshDescription",
    "EmailUnreadOnly",
    "EmailPreviewsUnavailable",
    "EmailOpenInbox",
    "SettingsPageDisplaysDescription",
    "DisplayLayoutHeading",
    "DisplaySelectedHeading",
    "DisplaySetMainDock",
    "DisplayMainDockBadge",
    "DisplayFollowPrimary",
    "DisplayIslandEnabled",
    "DisplayOpenSettings",
    "DynamicIslandReplaceVolumeOsd",
    "SettingDescDynamicIslandReplaceVolumeOsd",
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
    "WidgetFlyoutTrigger",
    "WidgetFlyoutTriggerClick",
    "WidgetFlyoutTriggerHover",
    "FullBackupInspect",
    "ThemeEditorReset",
    "SeekDuration",
    "ContentAlignmentDescription",
    "ErrorPinAppUnavailable",
    "ErrorPinBackgroundTargetEmpty",
    "ErrorSaveDockPin",
    "AppGroupDefaultName",
    "HudNumLockOn",
    "HudNumLockOff",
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
    "WidgetCategoryDeveloper",
    "AnalyticsVisitors",
    "AnalyticsPageviews",
    "AnalyticsClicks",
    "AnalyticsTrend",
    "AnalyticsDailyBreakdown",
    "AnalyticsSiteDomainLabel",
    // Brightness widget labels rendered on the dock chip, flyout and island.
    "WidgetBrightness",
    "BrightnessLinkAll",
    "BrightnessDdcUnavailable",
    "BrightnessUnison",
    "WidgetWorldClock",
    "WorldClockYesterday",
    "WorldClockWatchlist",
    "WidgetAwake",
    "AwakeStayAwake",
    "AwakeTurnOff",
    "AwakeKeepDisplay",
];

/// Bounded legacy debt: en-US-identical values that are still acceptable in
/// each translated catalog (units, placeholders, format examples, product names).
// Mirrored in `crates/opentaskbar-core/tests/i18n_parity.rs`; keep both in sync.
const ENGLISH_IDENTICAL_BUDGET: [(&str, usize); 14] = [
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
    ("tr-TR", 43),
    ("uk-UA", 53),
    ("zh-CN", 50),
    ("zh-TW", 45),
];

/// Nested catalog: category → key → value.
type Catalog = BTreeMap<String, BTreeMap<String, String>>;

fn catalog_paths(catalog: &Catalog) -> Vec<(String, &String)> {
    catalog
        .iter()
        .flat_map(|(category, group)| {
            group
                .iter()
                .map(move |(key, value)| (format!("{category}.{key}"), value))
        })
        .collect()
}

fn catalog_get<'a>(catalog: &'a Catalog, path: &str) -> Option<&'a String> {
    let (category, key) = path.split_once('.')?;
    catalog.get(category)?.get(key)
}

fn valid_key(key: &str) -> bool {
    key.bytes()
        .next()
        .is_some_and(|byte| byte.is_ascii_alphabetic())
        && key.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

fn has_forbidden_char(value: &str) -> bool {
    value.chars().any(|ch| {
        let code = ch as u32;
        (code <= 0x08)
            || code == 0x0B
            || code == 0x0C
            || (0x0E..=0x1F).contains(&code)
            || (0x2500..=0x257F).contains(&code)
    })
}

fn placeholder_indices(value: &str) -> Result<Vec<usize>, String> {
    let mut indices = Vec::new();
    let mut rest = value;
    while let Some(start) = rest.find('{') {
        rest = &rest[start + 1..];
        let Some(end) = rest.find('}') else {
            return Err("unclosed placeholder".to_owned());
        };
        let token = &rest[..end];
        match token.parse::<usize>() {
            Ok(index) => indices.push(index),
            Err(_) => {
                return Err(format!("invalid placeholder {{{token}}}, expected {{N}}"));
            }
        }
        rest = &rest[end + 1..];
    }
    indices.sort_unstable();
    Ok(indices)
}

/// Regex-free validation of the nested category contract declared in `schemas/locale.schema.json`.
/// JSON Schema cannot express cross-file/per-key rules; those stay procedural below.
fn validate_schema(root: &Path, catalogs: &BTreeMap<&str, Catalog>, failures: &mut Vec<String>) {
    let schema_path = root.join("schemas/locale.schema.json");
    let raw = match fs::read_to_string(&schema_path) {
        Ok(raw) => raw,
        Err(error) => {
            failures.push(format!("Cannot read locale schema: {error}"));
            return;
        }
    };
    let schema: Value = match serde_json::from_str(&raw) {
        Ok(value) => value,
        Err(error) => {
            failures.push(format!("Invalid locale schema JSON: {error}"));
            return;
        }
    };
    if schema.get("type").and_then(Value::as_str) != Some("object") {
        failures.push("Locale schema must declare type: object".to_owned());
    }
    let min_categories = schema
        .get("minProperties")
        .and_then(Value::as_u64)
        .unwrap_or_default() as usize;
    let max_length = schema
        .get("additionalProperties")
        .and_then(|value| value.get("additionalProperties"))
        .and_then(|value| value.get("maxLength"))
        .and_then(Value::as_u64)
        .unwrap_or_default() as usize;

    let mut reference: Option<(&str, &Catalog)> = None;
    for (lang, catalog) in catalogs {
        if catalog.len() < min_categories {
            failures.push(format!(
                "{lang}: schema minProperties {min_categories}, got {} categories",
                catalog.len()
            ));
        }
        for (category, group) in catalog {
            if !crate::locale_groups::CATEGORIES.contains(&category.as_str()) {
                failures.push(format!("{lang}: unknown category `{category}`"));
            }
            for (key, value) in group {
                let path = format!("{category}.{key}");
                if !valid_key(key) {
                    failures.push(format!("{lang}/{path}: key breaks ^[A-Za-z][A-Za-z0-9]*$"));
                }
                if crate::locale_groups::category_for(key) != category {
                    failures.push(format!(
                        "{lang}/{path}: key belongs in category `{}`",
                        crate::locale_groups::category_for(key)
                    ));
                }
                if value.trim().is_empty() {
                    failures.push(format!("{lang}/{path}: schema minLength 1 violated"));
                }
                if value.chars().count() > max_length {
                    failures.push(format!(
                        "{lang}/{path}: schema maxLength {max_length} violated"
                    ));
                }
                if has_forbidden_char(value) {
                    failures.push(format!(
                        "{lang}/{path}: forbidden control/mojibake character"
                    ));
                }
                let mut indices = match placeholder_indices(value) {
                    Ok(indices) => indices,
                    Err(reason) => {
                        failures.push(format!("{lang}/{path}: {reason}"));
                        continue;
                    }
                };
                indices.sort_unstable();
                if let Some((_, english)) = reference
                    && let Some(expected) = catalog_get(english, &path)
                {
                    let mut expected_indices = placeholder_indices(expected).unwrap_or_default();
                    expected_indices.sort_unstable();
                    if indices != expected_indices {
                        failures.push(format!(
                            "{lang}/{path}: placeholder indices differ from en-US"
                        ));
                    }
                }
            }
        }
        // Keep every catalog visually diffable: identical key order to en-US.
        if *lang == "en-US" {
            reference = Some((lang, catalog));
        } else if let Some((_, english)) = reference {
            for ((category, key), (en_category, en_key)) in catalog
                .iter()
                .flat_map(|(c, g)| g.keys().map(move |k| (c, k)))
                .zip(
                    english
                        .iter()
                        .flat_map(|(c, g)| g.keys().map(move |k| (c, k))),
                )
            {
                if category != en_category || key != en_key {
                    failures.push(format!(
                        "{lang}: key order differs from en-US at {category}.{key}"
                    ));
                    break;
                }
            }
        }
    }
}

fn read_catalog(path: &Path) -> Result<Catalog, String> {
    let text = fs::read_to_string(path)
        .map_err(|error| format!("Cannot read {}: {error}", path.display()))?;
    let json: Value = serde_json::from_str(&text)
        .map_err(|error| format!("Invalid JSON in {}: {error}", path.display()))?;
    let object = json
        .as_object()
        .ok_or_else(|| format!("Catalog {} is not a JSON object", path.display()))?;
    let mut catalog = Catalog::new();
    for (category, group) in object {
        let group = group
            .as_object()
            .ok_or_else(|| format!("{}: category {category} is not an object", path.display()))?;
        let mut entries = BTreeMap::new();
        for (key, value) in group {
            let text = value.as_str().ok_or_else(|| {
                format!(
                    "{}: value of {category}.{key} is not a string",
                    path.display()
                )
            })?;
            entries.insert(key.clone(), text.to_owned());
        }
        catalog.insert(category.clone(), entries);
    }
    Ok(catalog)
}

fn validate_msix_languages(root: &Path) -> Result<(), String> {
    use std::collections::BTreeSet;
    let xml = fs::read_to_string(root.join("packaging/msix/AppxManifest.Rust.xml"))
        .map_err(|error| error.to_string())?;
    let doc = roxmltree::Document::parse(&xml).map_err(|error| error.to_string())?;
    let resources = doc
        .root_element()
        .children()
        .find(|node| node.has_tag_name("Resources"))
        .ok_or("missing MSIX Resources")?;
    let mut declared = BTreeSet::new();
    for node in resources
        .children()
        .filter(|node| node.has_tag_name("Resource"))
    {
        let language = node
            .attribute("Language")
            .ok_or("MSIX Resource has no language")?;
        if !declared.insert(language.to_ascii_lowercase()) {
            return Err(format!("duplicate MSIX language: {language}"));
        }
    }
    let mut embedded = BTreeSet::new();
    for entry in fs::read_dir(root.join("crates/opentaskbar-core/locales"))
        .map_err(|error| error.to_string())?
    {
        let path = entry.map_err(|error| error.to_string())?.path();
        if path.extension().and_then(|extension| extension.to_str()) == Some("json") {
            let name = path
                .file_stem()
                .and_then(|name| name.to_str())
                .ok_or("invalid locale filename")?;
            embedded.insert(name.to_ascii_lowercase());
        }
    }
    let expected = LANGS
        .iter()
        .map(|language| language.to_ascii_lowercase())
        .collect::<BTreeSet<_>>();
    if declared != expected || embedded != expected {
        return Err(format!(
            "MSIX and embedded locale mismatch: declared={declared:?}, embedded={embedded:?}"
        ));
    }
    Ok(())
}

pub fn run() -> Result<String, Vec<String>> {
    let root = repo_root();
    let rust_dir = root.join("crates/opentaskbar-core/locales");
    let mut failures = Vec::new();
    if let Err(error) = validate_msix_languages(&root) {
        failures.push(error);
    }
    let mut rust = BTreeMap::new();

    for &lang in &LANGS {
        match read_catalog(&rust_dir.join(format!("{lang}.json"))) {
            Ok(catalog) => {
                rust.insert(lang, catalog);
            }
            Err(error) => failures.push(error),
        }
    }

    let Some(rust_en) = rust.get("en-US") else {
        failures.push("Rust en-US catalog is unavailable".to_owned());
        return Err(failures);
    };
    // The Rust catalog key count is not pinned to a literal: deriving it from
    // en-US keeps adding a locale key a one-file change, while the key-set
    // equality checks below still catch drift between languages.
    let rust_key_count = catalog_paths(rust_en).len();
    if rust_key_count == 0 {
        failures.push("Rust en-US catalog is empty".to_owned());
    }

    validate_schema(&root, &rust, &mut failures);

    for &lang in &LANGS {
        let Some(catalog) = rust.get(lang) else {
            continue;
        };
        let paths: Vec<String> = catalog_paths(catalog)
            .into_iter()
            .map(|(path, _)| path)
            .collect();
        if paths
            != catalog_paths(rust_en)
                .into_iter()
                .map(|(path, _)| path)
                .collect::<Vec<_>>()
        {
            failures.push(format!("Rust key set differs for {lang}"));
        }
        for &key in REQUIRED {
            if catalog_get(catalog, &crate::locale_groups::path_for(key)).is_none() {
                failures.push(format!("{lang} missing required key {key}"));
            }
        }
        if lang == "en-US" {
            continue;
        }
        for &key in HIGH_VISIBILITY {
            let path = crate::locale_groups::path_for(key);
            if let (Some(value), Some(english)) =
                (catalog_get(catalog, &path), catalog_get(rust_en, &path))
                && value == english
            {
                failures.push(format!(
                    "{lang} high-visibility key {key} regressed to the en-US text"
                ));
            }
        }
        let identical = catalog_paths(rust_en)
            .into_iter()
            .filter(|(path, english)| catalog_get(catalog, path) == Some(english))
            .count();
        let Some((_, budget)) = ENGLISH_IDENTICAL_BUDGET
            .iter()
            .find(|(tag, _)| *tag == lang)
        else {
            failures.push(format!("Missing en-US-identical budget for {lang}"));
            continue;
        };
        if identical > *budget {
            failures.push(format!(
                "{lang} has {identical} en-US-identical values; budget is {budget}"
            ));
        }
    }

    if !failures.is_empty() {
        return Err(failures);
    }
    Ok(format!(
        "Locale parity OK: {} Rust catalogs x {rust_key_count} keys; {} required keys present everywhere; {} high-visibility labels translated.",
        LANGS.len(),
        REQUIRED.len(),
        HIGH_VISIBILITY.len()
    ))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn schema_shape_is_checked() {
        assert!(valid_key("WeatherCityProvince"));
        assert!(!valid_key("weather-city"));
        assert!(!valid_key("1Key"));
        assert!(has_forbidden_char("bo\u{2500}x"));
        assert!(!has_forbidden_char("Merhaba dünya"));
    }

    #[test]
    fn placeholder_rules_are_checked() {
        assert_eq!(placeholder_indices("Force quit {1} of {0}"), Ok(vec![0, 1]));
        assert!(placeholder_indices("{name}").is_err());
        assert!(placeholder_indices("{0} and {").is_err());
    }

    #[test]
    fn schema_file_declares_nested_catalog_contract() {
        let raw = fs::read_to_string(repo_root().join("schemas/locale.schema.json")).unwrap();
        let schema: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(schema["type"], "object");
        assert_eq!(schema["additionalProperties"]["type"], "object");
        assert_eq!(
            schema["additionalProperties"]["additionalProperties"]["type"],
            "string"
        );
        assert_eq!(schema["minProperties"], 8);
    }
}
