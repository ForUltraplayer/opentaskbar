//! Deterministic category assignment for locale keys.
//!
//! The nested catalog shape groups keys by the feature area they belong to. This
//! module is the single source of truth for that mapping so the runtime lookup
//! and the gates all agree.

/// Categories in display order. `other` is the deliberate fallback for keys that
/// do not match a feature prefix (common actions, standalone labels, errors).
pub const CATEGORIES: &[&str] = &[
    "shell",
    "settings",
    "dock",
    "themes",
    "widgets",
    "telemetry",
    "common",
    "other",
];

/// Prefix rules checked in order; first match wins.
const RULES: &[(&str, &[&str])] = &[
    (
        "settings",
        &[
            "Setting",
            "SearchLabel",
            "Dropdown",
            "Section",
            "Startup",
            "Animations",
            "Previews",
            "HardwareAcceleration",
            "Badges",
            "Clock",
            "DateStyle",
            "Language",
            "CommandPalette",
            "UriProtocol",
        ],
    ),
    (
        "dock",
        &[
            "Dock",
            "AutoHide",
            "ResizeDock",
            "ScrollDock",
            "Position",
            "Alignment",
            "Fisheye",
            "MiddleClick",
            "Start",
            "Show",
            "Launcher",
            "Pin",
            "Taskbar",
            " tray",
            "Tray",
            "AppGroupEditor",
            "AppGroupEditGroup",
            "AppGroupUngroup",
            "AppGroupRemoveMember",
        ],
    ),
    (
        "themes",
        &[
            "Theme", "Color", "Surface", "Border", "Opacity", "Size", "Font", "Dark", "Light",
        ],
    ),
    (
        "widgets",
        &[
            "Widget",
            "DynamicIsland",
            "Island",
            "AiUsage",
            "Focus",
            "Timer",
            "Countdown",
            "Stopwatch",
            "Agent",
            "Hud",
            "Notification",
            "Prayer",
            "QuickNotes",
            "Currency",
            "Crypto",
            "StockMarket",
            "GitStatus",
            "Email",
            "Google",
            "LocalWidget",
            "TodoProgress",
            "TodoEmpty",
            "TodoSelected",
            "TodoCompleted",
            "TodoMarkComplete",
            "TodoMarkIncomplete",
            "TodoDeleteConfirm",
            "FileDrop",
            "Markets",
            "PrivacyGuard",
            "Developer",
            "Analytics",
            "Brightness",
            "Social",
            "Awake",
            "ScreenTime",
            "Finance",
            "Calendar",
            "PowerMode",
        ],
    ),
    (
        "telemetry",
        &[
            "Stats",
            "Net",
            "SpeedTest",
            "Gpu",
            "Cpu",
            "Wireless",
            "Battery",
            "Radio",
            "Audio",
            "Volume",
            "Storage",
            "Weather",
        ],
    ),
    (
        "common",
        &[
            "Error",
            "Warning",
            "Info",
            "Prompt",
            "Confirm",
            "Yes",
            "No",
            "Ok",
            "Cancel",
            "Apply",
            "Save",
            "Close",
            "Open",
            "Remove",
            "Delete",
            "Add",
            "Exit",
            "Unpin",
            "Terminate",
            "Activate",
            "Minimize",
            "Maximize",
            "Restore",
            "Copy",
            "Paste",
            "Reset",
            "Back",
            "Next",
            "Previous",
            "Retry",
            "Refresh",
            "Search",
            "Select",
            "Enable",
            "Disable",
        ],
    ),
    ("shell", &["OpenTaskbar", "Version", "GitHub"]),
];

pub fn category_for(key: &str) -> &'static str {
    // The standalone "Calendar" label lives under `other`;
    // all Calendar widget keys (`Calendar*`) live under `widgets`.
    if key == "Calendar" {
        return "other";
    }
    for (category, prefixes) in RULES {
        if prefixes.iter().any(|prefix| key.starts_with(prefix)) {
            return category;
        }
    }
    "other"
}

/// Flat key → `category.key` path used by `loc::t()` in the nested catalogs.
pub fn path_for(key: &str) -> String {
    format!("{}.{}", category_for(key), key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_category_is_declared_and_paths_are_stable() {
        assert_eq!(CATEGORIES.len(), 8);
        assert_eq!(category_for("SettingsTitle"), "settings");
        assert_eq!(category_for("PrayerFajr"), "widgets");
        assert_eq!(path_for("PrayerMethodLabel"), "widgets.PrayerMethodLabel");
        assert_eq!(path_for("QuickNotesEmpty"), "widgets.QuickNotesEmpty");
        assert_eq!(path_for("CurrencyFetchedAt"), "widgets.CurrencyFetchedAt");
        assert_eq!(path_for("CryptoFetchedAt"), "widgets.CryptoFetchedAt");
        assert_eq!(path_for("TodoProgress"), "widgets.TodoProgress");
        assert_eq!(path_for("LocalWidgetRetry"), "widgets.LocalWidgetRetry");
        assert_eq!(path_for("EmailConsentTitle"), "widgets.EmailConsentTitle");
        assert_eq!(category_for("DeveloperConfigure"), "widgets");
        assert_eq!(category_for("AnalyticsVisitors"), "widgets");
        assert_eq!(path_for("AnalyticsTrend"), "widgets.AnalyticsTrend");
        assert_eq!(category_for("SocialSubscribers"), "widgets");
        assert_eq!(
            path_for("SocialYoutubeChannelLabel"),
            "widgets.SocialYoutubeChannelLabel"
        );
        assert_eq!(path_for("AwakeKeepDisplay"), "widgets.AwakeKeepDisplay");
        assert_eq!(
            path_for("ScreenTimeClearHistory"),
            "widgets.ScreenTimeClearHistory"
        );
        assert_eq!(
            path_for("SettingDescScreenTime"),
            "settings.SettingDescScreenTime"
        );
        assert_eq!(category_for("Calendar"), "other");
        assert_eq!(category_for("CalendarJoinProvider"), "widgets");
        assert_eq!(category_for("MiddleClickClose"), "dock");
        assert_eq!(category_for("AppGroupEditorCreateTitle"), "dock");
        assert_eq!(category_for("AppGroupUngroup"), "dock");
        assert_eq!(category_for("DockEditUngroupItem"), "dock");
        assert_eq!(category_for("ThemeFieldName"), "themes");
        assert_eq!(path_for("BrightnessLinkAll"), "widgets.BrightnessLinkAll");
        assert_eq!(path_for("PowerModeOnBattery"), "widgets.PowerModeOnBattery");
        assert_eq!(category_for("WidgetPowerMode"), "widgets");
        assert_eq!(category_for("CompletelyUnknown"), "other");
    }
}
