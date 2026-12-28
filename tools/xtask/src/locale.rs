//! Locale key-parity gate over the 25 embedded Rust catalogs.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::Path;

use serde_json::Value;

use crate::repo_root;

const LANGS: [&str; 25] = [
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

/// Number of embedded UI catalogs the localization gate validates.
pub(crate) fn language_count() -> usize {
    LANGS.len()
}

/// App catalogs whose platform resource tag differs from the in-app BCP 47 tag.
/// Cantonese is only offered by the app; Windows and the Store declare Hong
/// Kong Traditional Chinese (`zh-HK`) instead of the non-platform `yue` tag.
/// Sri Lankan Tamil (`ta-LK`) maps to Store-supported `ta-in`; the app resolves
/// `ta-IN` back to its bundled Tamil catalog (IS-001).
const MSIX_ALIASES: &[(&str, &str)] = &[("yue-Hant-HK", "zh-hk"), ("ta-LK", "ta-in")];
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
    // Developer widgets (deduplicated; VAL-017).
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
    // Wi-Fi join results shown on the network row.
    "QuickWiFiWrongPassword",
    "QuickWiFiPasswordRequired",
    "QuickWiFiNameRequired",
    "QuickWiFiNotInRange",
    "QuickWiFiTimedOut",
    "QuickWiFiSignInUnsupported",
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
/// Re-baselined after the localization-quality remediation; every catalog is at
/// its reviewed count, so any new identical value fails.
// Mirrored in `crates/opentaskbar-core/tests/i18n_parity.rs`; keep both in sync.
const ENGLISH_IDENTICAL_BUDGET: [(&str, usize); 24] = [
    ("ar", 149),
    ("bg-BG", 179),
    ("de-DE", 120),
    ("es-ES", 100),
    ("fr-FR", 134),
    ("hi-IN", 150),
    ("id-ID", 197),
    ("it-IT", 123),
    ("ja-JP", 65),
    ("ko-KR", 63),
    ("nl-NL", 140),
    ("pl-PL", 99),
    ("pt-BR", 116),
    ("ru-RU", 55),
    ("si-LK", 182),
    ("sr-Cyrl-RS", 141),
    ("sr-Latn-RS", 155),
    ("sv-SE", 209),
    ("ta-LK", 149),
    ("tr-TR", 53),
    ("uk-UA", 57),
    ("yue-Hant-HK", 152),
    ("zh-CN", 52),
    ("zh-TW", 50),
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
            || (0x80..=0x9F).contains(&code) // C1 controls (mojibake signature, UF-005)
            || code == 0xAD // soft hyphen (double-encoded UTF-8 signature)
            || code == 0xFEFF // byte-order mark leaked into a value
            || code == 0xFFFD // Unicode replacement character
            || (0x2500..=0x257F).contains(&code) // CP437 box-drawing mojibake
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

    let reference = catalogs.get("en-US");
    let english_placeholders: HashMap<(&str, &str), Vec<usize>> = reference
        .into_iter()
        .flat_map(|catalog| catalog.iter())
        .flat_map(|(category, group)| {
            group.iter().map(move |(key, value)| {
                (
                    (category.as_str(), key.as_str()),
                    placeholder_indices(value).unwrap_or_default(),
                )
            })
        })
        .collect();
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
                let indices = match placeholder_indices(value) {
                    Ok(indices) => indices,
                    Err(reason) => {
                        failures.push(format!("{lang}/{path}: {reason}"));
                        continue;
                    }
                };
                if *lang != "en-US"
                    && let Some(expected) =
                        english_placeholders.get(&(category.as_str(), key.as_str()))
                    && indices != *expected
                {
                    failures.push(format!(
                        "{lang}/{path}: placeholder indices differ from en-US"
                    ));
                }
            }
        }
        // Keep every catalog visually diffable: identical key order to en-US.
        if *lang != "en-US"
            && let Some(english) = reference
        {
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

pub(crate) fn read_catalog(path: &Path) -> Result<Catalog, String> {
    use serde::de::{Deserialize, Deserializer, MapAccess, Visitor};
    struct StrictCatalog(Catalog);
    impl<'de> Deserialize<'de> for StrictCatalog {
        fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            struct OuterVisitor;
            impl<'de> Visitor<'de> for OuterVisitor {
                type Value = Catalog;
                fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    f.write_str("a nested object of category -> key -> string")
                }
                fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                    let mut out = Catalog::new();
                    while let Some(category) = map.next_key::<String>()? {
                        if out.contains_key(&category) {
                            return Err(serde::de::Error::custom(format!(
                                "duplicate category `{category}`"
                            )));
                        }
                        let inner = map.next_value::<StrictInner>()?.0;
                        out.insert(category, inner);
                    }
                    Ok(out)
                }
            }
            Ok(Self(deserializer.deserialize_map(OuterVisitor)?))
        }
    }
    struct StrictInner(BTreeMap<String, String>);
    impl<'de> Deserialize<'de> for StrictInner {
        fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            struct InnerVisitor;
            impl<'de> Visitor<'de> for InnerVisitor {
                type Value = BTreeMap<String, String>;
                fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    f.write_str("an object mapping key names to strings")
                }
                fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                    let mut out = BTreeMap::new();
                    while let Some(key) = map.next_key::<String>()? {
                        if out.contains_key(&key) {
                            return Err(serde::de::Error::custom(format!("duplicate key `{key}`")));
                        }
                        let value = map.next_value::<String>()?;
                        out.insert(key, value);
                    }
                    Ok(out)
                }
            }
            Ok(Self(deserializer.deserialize_map(InnerVisitor)?))
        }
    }
    let text = fs::read_to_string(path)
        .map_err(|error| format!("Cannot read {}: {error}", path.display()))?;
    serde_json::from_str::<StrictCatalog>(&text)
        .map(|strict| strict.0)
        .map_err(|error| format!("Invalid catalog {}: {error}", path.display()))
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
    let mut first_language: Option<String> = None;
    for node in resources
        .children()
        .filter(|node| node.has_tag_name("Resource"))
    {
        let language = node
            .attribute("Language")
            .ok_or("MSIX Resource has no language")?;
        let lowered = language.to_ascii_lowercase();
        if first_language.is_none() {
            first_language = Some(lowered.clone());
        }
        if !declared.insert(lowered) {
            return Err(format!("duplicate MSIX language: {language}"));
        }
    }
    if first_language.as_deref() != Some("en-us") {
        return Err(format!(
            "MSIX default (first) Resource Language must be en-us, got {first_language:?}"
        ));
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
    let expected = {
        let mut expected = BTreeSet::new();
        for language in LANGS {
            let tag = MSIX_ALIASES
                .iter()
                .find(|(catalog, _)| catalog.eq_ignore_ascii_case(language))
                .map_or(language, |(_, platform)| *platform);
            if !expected.insert(tag.to_ascii_lowercase()) {
                return Err(format!("MSIX language mapped twice: {tag}"));
            }
        }
        expected
    };
    let embedded_declared = embedded
        .iter()
        .map(|tag| {
            MSIX_ALIASES
                .iter()
                .find(|(catalog, _)| catalog.eq_ignore_ascii_case(tag))
                .map_or_else(
                    || tag.clone(),
                    |(_, platform)| platform.to_ascii_lowercase(),
                )
        })
        .collect::<BTreeSet<_>>();
    if declared != expected || embedded_declared != expected {
        return Err(format!(
            "MSIX and embedded locale mismatch: declared={declared:?}, embedded={embedded:?}, expected={expected:?}"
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
    let english_paths = catalog_paths(rust_en);
    let rust_key_count = english_paths.len();
    if rust_key_count == 0 {
        failures.push("Rust en-US catalog is empty".to_owned());
    }

    validate_schema(&root, &rust, &mut failures);

    for &lang in &LANGS {
        let Some(catalog) = rust.get(lang) else {
            continue;
        };
        let paths = catalog_paths(catalog);
        if !paths
            .iter()
            .map(|(path, _)| path)
            .eq(english_paths.iter().map(|(path, _)| path))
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
            let Some(english) = catalog_get(rust_en, &path) else {
                failures.push(format!("HIGH_VISIBILITY key {key} is missing from en-US"));
                continue;
            };
            if let Some(value) = catalog_get(catalog, &path)
                && value.trim() == english.trim()
                // A value made only of placeholders and separators ("{0} · {1}")
                // has no translatable text; only real words must differ.
                && english.chars().any(char::is_alphabetic)
            {
                failures.push(format!(
                    "{lang} high-visibility key {key} regressed to the en-US text"
                ));
            }
        }
        let identical = english_paths
            .iter()
            .filter(|(path, english)| catalog_get(catalog, path) == Some(*english))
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
    fn catalog_requires_nested_string_values() {
        struct CatalogFile(std::path::PathBuf);
        impl Drop for CatalogFile {
            fn drop(&mut self) {
                if let Err(error) = fs::remove_file(&self.0) {
                    eprintln!("cannot remove catalog fixture: {error}");
                }
            }
        }
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system clock after Unix epoch")
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "opentaskbar-catalog-{}-{nonce}.json",
            std::process::id()
        ));
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .expect("create catalog fixture");
        let fixture = CatalogFile(path);
        fs::write(&fixture.0, r#"{"common":{"Title":"Title"}}"#).expect("write valid catalog");
        assert_eq!(
            read_catalog(&fixture.0).expect("valid catalog")["common"]["Title"],
            "Title"
        );
        for invalid in ["[]", r#"{"common":[]}"#, r#"{"common":{"Title":7}}"#, "{"] {
            fs::write(&fixture.0, invalid).expect("write invalid catalog");
            assert!(read_catalog(&fixture.0).is_err(), "{invalid}");
        }
    }

    #[test]
    fn schema_compares_placeholder_indices_with_english() {
        let english = Catalog::from([(
            "common".to_owned(),
            BTreeMap::from([("Title".to_owned(), "{0} {1}".to_owned())]),
        )]);
        let mut translated = Catalog::from([(
            "common".to_owned(),
            BTreeMap::from([("Title".to_owned(), "{1} {0}".to_owned())]),
        )]);
        let mut failures = Vec::new();
        validate_schema(
            &repo_root(),
            &BTreeMap::from([
                ("de-DE", translated.clone()),
                ("en-US", english.clone()),
                ("fr-FR", translated.clone()),
            ]),
            &mut failures,
        );
        assert!(
            !failures
                .iter()
                .any(|failure| failure.contains("placeholder indices differ"))
        );

        translated
            .get_mut("common")
            .expect("category")
            .insert("Title".to_owned(), "{0} {0}".to_owned());
        failures.clear();
        validate_schema(
            &repo_root(),
            &BTreeMap::from([
                ("de-DE", translated.clone()),
                ("en-US", english),
                ("fr-FR", translated),
            ]),
            &mut failures,
        );
        for language in ["de-DE", "fr-FR"] {
            assert!(failures.iter().any(|failure| {
                failure
                    == &format!("{language}/common.Title: placeholder indices differ from en-US")
            }));
        }
    }

    #[test]
    fn schema_shape_is_checked() {
        assert!(valid_key("WeatherCityProvince"));
        assert!(!valid_key("weather-city"));
        assert!(!valid_key("1Key"));
        assert!(has_forbidden_char("bo\u{2500}x"));
        assert!(has_forbidden_char("\u{feff}Title"));
        assert!(has_forbidden_char("bad\u{fffd}value"));
        // Valid Unicode stays allowed: NBSP is used by French typography and
        // ZWJ by Indic shaping and emoji sequences.
        assert!(!has_forbidden_char("Merhaba dünya"));
        assert!(!has_forbidden_char("20\u{a0}%"));
        assert!(!has_forbidden_char("\u{200d}ක්"));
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
