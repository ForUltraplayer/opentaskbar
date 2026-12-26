//! Single source of truth for widget metadata.
//!
//! Built-in catalog cards, dock-only helpers and shell actions are declared once
//! in [`BUILTINS`]. User-created widgets are added dynamically by `custom_widgets`.
//! The catalog, settings UI, dock layout, hover/flyout gate and search index all
//! read from these sources, so a widget can no longer be "known" in one place and
//! missing in another.
//!
//! This is metadata only. Rendering (`chip_spec`) and interaction dispatch stay in
//! `WidgetRuntime`; every ID lookup (including legacy PascalCase and custom widget IDs)
//! goes through [`descriptor_for`] so they cannot disagree about what a widget is.
#![allow(
    clippy::fn_params_excessive_bools,
    clippy::needless_continue,
    clippy::struct_excessive_bools
)]

use std::borrow::Cow;
use std::ops::Deref;
use std::sync::{Arc, LazyLock};

use opentaskbar_core::i18n as loc;
use opentaskbar_core::settings::DockSettings;

use super::catalog_ops::setting_bool;

/// `DockWidget.ShrinkPriority`, lower values shrink first when the dock overflows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ShrinkPriority {
    First = 0,
    Early = 1,
    Normal = 2,
    Late = 3,
    Never = 4,
}

/// Capability a widget needs before it should be shown on the dock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HardwareNeed {
    None,
    Network,
    Battery,
    Audio,
    Bluetooth,
}

/// All metadata for one built-in widget. `name` is the English fallback and
/// search keyword; `name_key` resolves the localized name through `i18n`.
#[derive(Clone, Debug)]
pub struct WidgetDescriptor {
    pub id: Cow<'static, str>,
    pub name: Cow<'static, str>,
    pub name_key: Cow<'static, str>,
    pub category: Cow<'static, str>,
    pub width_dips: f32,
    /// Has a Settings catalog card.
    pub catalog: bool,
    /// Has a dock chip (`widget_descriptor` resolves it).
    pub dock_descriptor: bool,
    /// Reserved for aggregate widgets without a dock chip or catalog card of their own.
    pub has_flyout: bool,
    pub has_settings: bool,
    pub live_preview: bool,
    pub shrink_priority: ShrinkPriority,
    pub hardware: HardwareNeed,
}

/// Owner-carrying descriptor handle. Built-in descriptors remain borrowed from
/// the process-lifetime [`BUILTINS`] table, while dynamic descriptors are owned
/// by the generation or bounded instance cache that publishes them. No
/// descriptor API returns a borrowed pointer whose lifetime outlives its owner.
#[derive(Clone, Debug)]
pub enum WidgetDescriptorHandle {
    /// Immutable process-lifetime metadata declared in [`BUILTINS`]. This variant is a
    /// pointer copy and never allocates or clones an `Arc` on lookup.
    Builtin(&'static WidgetDescriptor),
    /// Metadata owned by a custom-widget generation or bounded instance cache.
    Owned(Arc<WidgetDescriptor>),
}

impl Deref for WidgetDescriptorHandle {
    type Target = WidgetDescriptor;

    fn deref(&self) -> &Self::Target {
        match self {
            Self::Builtin(descriptor) => descriptor,
            Self::Owned(descriptor) => descriptor,
        }
    }
}

impl WidgetDescriptorHandle {
    fn builtin(descriptor: &'static WidgetDescriptor) -> Self {
        Self::Builtin(descriptor)
    }

    pub(crate) fn owned(descriptor: WidgetDescriptor) -> Self {
        Self::Owned(Arc::new(descriptor))
    }
}

// Const table builder: a named-field literal would repeat all 13 fields for every widget.
#[allow(clippy::too_many_arguments)]
const fn catalog_wd(
    id: &'static str,
    name: &'static str,
    name_key: &'static str,
    category: &'static str,
    width_dips: f32,
    has_flyout: bool,
    has_settings: bool,
    hardware: HardwareNeed,
    shrink_priority: ShrinkPriority,
) -> WidgetDescriptor {
    WidgetDescriptor {
        id: Cow::Borrowed(id),
        name: Cow::Borrowed(name),
        name_key: Cow::Borrowed(name_key),
        category: Cow::Borrowed(category),
        width_dips,
        catalog: true,
        dock_descriptor: true,
        live_preview: true,
        has_flyout,
        has_settings,
        hardware,
        shrink_priority,
    }
}

const fn dock_wd(
    id: &'static str,
    name: &'static str,
    name_key: &'static str,
    category: &'static str,
    width_dips: f32,
) -> WidgetDescriptor {
    WidgetDescriptor {
        id: Cow::Borrowed(id),
        name: Cow::Borrowed(name),
        name_key: Cow::Borrowed(name_key),
        category: Cow::Borrowed(category),
        width_dips,
        catalog: false,
        dock_descriptor: true,
        live_preview: false,
        has_flyout: true,
        has_settings: false,
        hardware: HardwareNeed::None,
        shrink_priority: ShrinkPriority::Never,
    }
}

const fn shell_wd(
    id: &'static str,
    name: &'static str,
    name_key: &'static str,
    category: &'static str,
    width_dips: f32,
) -> WidgetDescriptor {
    WidgetDescriptor {
        id: Cow::Borrowed(id),
        name: Cow::Borrowed(name),
        name_key: Cow::Borrowed(name_key),
        category: Cow::Borrowed(category),
        width_dips,
        catalog: false,
        dock_descriptor: false,
        live_preview: false,
        has_flyout: false,
        has_settings: false,
        hardware: HardwareNeed::None,
        shrink_priority: ShrinkPriority::First,
    }
}

/// `(alias, canonical_id)` pairs accepted by `DockWidgetService.ResolveId`.
pub const WIDGET_ALIASES: &[(&str, &str)] = &[
    ("date", "clock"),
    ("world_clock", "worldclock"),
    ("day_progress", "dayprogress"),
    ("week_progress", "weekprogress"),
    ("month_progress", "monthprogress"),
    ("year_progress", "yearprogress"),
    ("quicknotes", "quicknotes"),
    ("show_desktop", "showdesktop"),
    ("sysstats", "stats"),
    ("systemstats", "stats"),
    ("net", "netspeed"),
    ("network", "netspeed"),
    ("btbattery", "bluetoothbattery"),
    ("keyboardlayout", "keyboard"),
    ("claude", "aiusage_claude"),
    ("codex", "aiusage_codex"),
    ("opencode", "aiusage_opencode"),
    ("copilot", "aiusage_copilot"),
    ("deepseek", "aiusage_deepseek"),
    ("ollama", "aiusage_ollama"),
    ("kimi", "aiusage_kimi"),
    ("openrouter", "aiusage_openrouter"),
    ("cursor", "aiusage_cursor"),
    ("plausible", "dev_plausible"),
    ("datafast", "dev_datafast"),
    ("dub", "dev_dub"),
    ("screenbrightness", "brightness"),
    ("monitorbrightness", "brightness"),
    ("power_mode", "powermode"),
    ("power", "powermode"),
    ("youtube", "social_youtube"),
    ("instagram", "social_instagram"),
    ("twitter", "social_x"),
    ("x", "social_x"),
    ("market", "markets"),
    ("fx", "markets"),
    ("screen_time", "screentime"),
];

/// Every built-in descriptor in one table.
pub const BUILTINS: &[WidgetDescriptor] = &[
    // Time & Weather
    catalog_wd(
        "clock",
        "Clock & Date",
        "WidgetClock",
        "Time & Weather",
        148.0,
        true,
        true,
        HardwareNeed::None,
        ShrinkPriority::Early,
    ),
    catalog_wd(
        "worldclock",
        "World Clock",
        "WidgetWorldClock",
        "Time & Weather",
        96.0,
        false,
        true,
        HardwareNeed::None,
        ShrinkPriority::Early,
    ),
    catalog_wd(
        "prayer",
        "Prayer Times",
        "WidgetPrayer",
        "Time & Weather",
        152.0,
        true,
        true,
        HardwareNeed::None,
        ShrinkPriority::Early,
    ),
    catalog_wd(
        "weather",
        "Weather",
        "WidgetWeather",
        "Time & Weather",
        196.0,
        true,
        true,
        HardwareNeed::None,
        ShrinkPriority::Early,
    ),
    catalog_wd(
        "dayprogress",
        "Day Progress",
        "WidgetDayProgress",
        "Time & Weather",
        112.0,
        true,
        true,
        HardwareNeed::None,
        ShrinkPriority::First,
    ),
    catalog_wd(
        "weekprogress",
        "Week Progress",
        "WidgetWeekProgress",
        "Time & Weather",
        112.0,
        true,
        true,
        HardwareNeed::None,
        ShrinkPriority::First,
    ),
    catalog_wd(
        "monthprogress",
        "Month Progress",
        "WidgetMonthProgress",
        "Time & Weather",
        112.0,
        true,
        true,
        HardwareNeed::None,
        ShrinkPriority::First,
    ),
    catalog_wd(
        "yearprogress",
        "Year Progress",
        "WidgetYearProgress",
        "Time & Weather",
        112.0,
        true,
        true,
        HardwareNeed::None,
        ShrinkPriority::First,
    ),
    catalog_wd(
        "stopwatch",
        "Stopwatch",
        "WidgetStopwatch",
        "Time & Weather",
        116.0,
        true,
        true,
        HardwareNeed::None,
        ShrinkPriority::Normal,
    ),
    catalog_wd(
        "countdown",
        "Countdown",
        "WidgetCountdown",
        "Time & Weather",
        120.0,
        true,
        true,
        HardwareNeed::None,
        ShrinkPriority::Normal,
    ),
    // System & Hardware
    catalog_wd(
        "stats",
        "System Stats",
        "WidgetSystemStats",
        "System & Hardware",
        114.0,
        true,
        true,
        HardwareNeed::None,
        ShrinkPriority::Early,
    ),
    catalog_wd(
        "netspeed",
        "Net Speed",
        "WidgetNetSpeed",
        "System & Hardware",
        156.0,
        true,
        true,
        HardwareNeed::Network,
        ShrinkPriority::Early,
    ),
    catalog_wd(
        "battery",
        "Battery",
        "WidgetBattery",
        "System & Hardware",
        96.0,
        false,
        true,
        HardwareNeed::Battery,
        ShrinkPriority::Normal,
    ),
    catalog_wd(
        "powermode",
        "Power mode",
        "WidgetPowerMode",
        "System & Hardware",
        112.0,
        true,
        false,
        HardwareNeed::None,
        ShrinkPriority::Normal,
    ),
    catalog_wd(
        "bluetoothbattery",
        "Bluetooth Battery",
        "WidgetBluetoothBattery",
        "System & Hardware",
        78.0,
        true,
        true,
        HardwareNeed::Bluetooth,
        ShrinkPriority::Normal,
    ),
    catalog_wd(
        "storage",
        "Storage",
        "WidgetStorage",
        "System & Hardware",
        136.0,
        true,
        true,
        HardwareNeed::None,
        ShrinkPriority::Normal,
    ),
    // AI Quotas
    catalog_wd(
        "aiusage_claude",
        "Claude",
        "WidgetAiUsageClaude",
        "AI Quotas",
        168.0,
        false,
        true,
        HardwareNeed::None,
        ShrinkPriority::Normal,
    ),
    catalog_wd(
        "aiusage_codex",
        "Codex",
        "WidgetAiUsageCodex",
        "AI Quotas",
        168.0,
        false,
        true,
        HardwareNeed::None,
        ShrinkPriority::Normal,
    ),
    catalog_wd(
        "aiusage_opencode",
        "OpenCode",
        "WidgetAiUsageOpenCode",
        "AI Quotas",
        216.0,
        false,
        true,
        HardwareNeed::None,
        ShrinkPriority::Normal,
    ),
    catalog_wd(
        "aiusage_copilot",
        "Copilot",
        "WidgetAiUsageCopilot",
        "AI Quotas",
        152.0,
        false,
        true,
        HardwareNeed::None,
        ShrinkPriority::Normal,
    ),
    catalog_wd(
        "aiusage_deepseek",
        "DeepSeek",
        "WidgetAiUsageDeepSeek",
        "AI Quotas",
        154.0,
        false,
        true,
        HardwareNeed::None,
        ShrinkPriority::Normal,
    ),
    catalog_wd(
        "aiusage_ollama",
        "Ollama",
        "WidgetAiUsageOllama",
        "AI Quotas",
        154.0,
        false,
        true,
        HardwareNeed::None,
        ShrinkPriority::Normal,
    ),
    catalog_wd(
        "aiusage_kimi",
        "Kimi",
        "WidgetAiUsageKimi",
        "AI Quotas",
        154.0,
        false,
        true,
        HardwareNeed::None,
        ShrinkPriority::Normal,
    ),
    catalog_wd(
        "aiusage_openrouter",
        "OpenRouter",
        "WidgetAiUsageOpenRouter",
        "AI Quotas",
        154.0,
        false,
        true,
        HardwareNeed::None,
        ShrinkPriority::Normal,
    ),
    catalog_wd(
        "aiusage_cursor",
        "Cursor",
        "WidgetAiUsageCursor",
        "AI Quotas",
        166.0,
        false,
        true,
        HardwareNeed::None,
        ShrinkPriority::Normal,
    ),
    catalog_wd(
        "dev_resend",
        "Resend",
        "WidgetDevResend",
        "Developer",
        150.0,
        true,
        true,
        HardwareNeed::None,
        ShrinkPriority::Early,
    ),
    catalog_wd(
        "dev_linear",
        "Linear",
        "WidgetDevLinear",
        "Developer",
        168.0,
        true,
        true,
        HardwareNeed::None,
        ShrinkPriority::Early,
    ),
    catalog_wd(
        "dev_supabase",
        "Supabase",
        "WidgetDevSupabase",
        "Developer",
        162.0,
        true,
        true,
        HardwareNeed::None,
        ShrinkPriority::Early,
    ),
    catalog_wd(
        "dev_github_notifications",
        "GitHub PR & Issues",
        "WidgetDevGitHub",
        "Developer",
        104.0,
        true,
        true,
        HardwareNeed::None,
        ShrinkPriority::Early,
    ),
    catalog_wd(
        "dev_github_activity",
        "GitHub Contributions",
        "WidgetDevGitHubActivity",
        "Developer",
        192.0,
        true,
        true,
        HardwareNeed::None,
        ShrinkPriority::Early,
    ),
    catalog_wd(
        "dev_github_overview",
        "GitHub Stars",
        "WidgetDevGitHubOverview",
        "Developer",
        136.0,
        true,
        true,
        HardwareNeed::None,
        ShrinkPriority::Early,
    ),
    catalog_wd(
        "dev_leetcode",
        "LeetCode",
        "WidgetDevLeetCode",
        "Developer",
        136.0,
        true,
        true,
        HardwareNeed::None,
        ShrinkPriority::Early,
    ),
    // Media & Controls
    catalog_wd(
        "media",
        "Media",
        "WidgetMedia",
        "Media & Controls",
        244.0,
        true,
        true,
        HardwareNeed::Audio,
        ShrinkPriority::Normal,
    ),
    catalog_wd(
        "audio",
        "Audio",
        "WidgetAudio",
        "Media & Controls",
        84.0,
        true,
        true,
        HardwareNeed::Audio,
        ShrinkPriority::Normal,
    ),
    catalog_wd(
        "brightness",
        "Brightness",
        "WidgetBrightness",
        "Media & Controls",
        136.0,
        true,
        true,
        HardwareNeed::None,
        ShrinkPriority::Normal,
    ),
    catalog_wd(
        "quicksettings",
        "Quick Settings",
        "WidgetQuickSettings",
        "Media & Controls",
        216.0,
        true,
        true,
        HardwareNeed::None,
        ShrinkPriority::Normal,
    ),
    catalog_wd(
        "keyboard",
        "Keyboard Layout",
        "WidgetKeyboardLayout",
        "Media & Controls",
        60.0,
        true,
        true,
        HardwareNeed::None,
        ShrinkPriority::Normal,
    ),
    // Productivity
    catalog_wd(
        "focus",
        "Focus",
        "WidgetFocus",
        "Productivity",
        104.0,
        true,
        true,
        HardwareNeed::None,
        ShrinkPriority::Normal,
    ),
    catalog_wd(
        "awake",
        "Keep Awake",
        "WidgetAwake",
        "Productivity",
        136.0,
        true,
        true,
        HardwareNeed::None,
        ShrinkPriority::Normal,
    ),
    catalog_wd(
        "screentime",
        "Screen time",
        "WidgetScreenTime",
        "Productivity",
        120.0,
        true,
        true,
        HardwareNeed::None,
        ShrinkPriority::Normal,
    ),
    catalog_wd(
        "twitch",
        "Twitch",
        "WidgetTwitch",
        "Productivity",
        112.0,
        true,
        true,
        HardwareNeed::None,
        ShrinkPriority::Normal,
    ),
    catalog_wd(
        "stickynotes",
        "Sticky Notes",
        "WidgetStickyNotes",
        "Productivity",
        140.0,
        true,
        false,
        HardwareNeed::None,
        ShrinkPriority::Normal,
    ),
    super::widget_screenshot::SCREENSHOT_WIDGET_DESC,
    catalog_wd(
        "quicknotes",
        "Quick Notes",
        "WidgetQuickNotes",
        "Productivity",
        184.0,
        true,
        true,
        HardwareNeed::None,
        ShrinkPriority::Normal,
    ),
    catalog_wd(
        "todo",
        "Todo",
        "WidgetTodo",
        "Productivity",
        184.0,
        true,
        false,
        HardwareNeed::None,
        ShrinkPriority::Normal,
    ),
    catalog_wd(
        "filedrop",
        "File Drop",
        "WidgetFileDrop",
        "Productivity",
        118.0,
        true,
        true,
        HardwareNeed::None,
        ShrinkPriority::Normal,
    ),
    catalog_wd(
        "clipboardhistory",
        "Clipboard History",
        "WidgetClipboard",
        "Productivity",
        172.0,
        true,
        true,
        HardwareNeed::None,
        ShrinkPriority::Normal,
    ),
    // Finance
    catalog_wd(
        "currency",
        "Currency",
        "WidgetCurrency",
        "Finance",
        208.0,
        true,
        true,
        HardwareNeed::None,
        ShrinkPriority::Normal,
    ),
    catalog_wd(
        "crypto",
        "Crypto",
        "WidgetCrypto",
        "Finance",
        216.0,
        true,
        true,
        HardwareNeed::None,
        ShrinkPriority::Normal,
    ),
    catalog_wd(
        "stockmarket",
        "Stock Market",
        "WidgetStockMarket",
        "Finance",
        216.0,
        true,
        true,
        HardwareNeed::Network,
        ShrinkPriority::Normal,
    ),
    catalog_wd(
        "gitstatus",
        "Git Status",
        "WidgetGitStatus",
        "Developer",
        156.0,
        true,
        true,
        HardwareNeed::None,
        ShrinkPriority::Normal,
    ),
    catalog_wd(
        "githubactivity",
        "GitHub Repository",
        "WidgetGitHubActivity",
        "Developer",
        104.0,
        true,
        true,
        HardwareNeed::Network,
        ShrinkPriority::Normal,
    ),
    catalog_wd(
        "email",
        "Email",
        "WidgetEmail",
        "Productivity",
        196.0,
        true,
        true,
        HardwareNeed::Network,
        ShrinkPriority::Normal,
    ),
    catalog_wd(
        "dev_plausible",
        "Plausible",
        "WidgetDevPlausible",
        "Developer",
        148.0,
        true,
        true,
        HardwareNeed::None,
        ShrinkPriority::Normal,
    ),
    catalog_wd(
        "dev_datafast",
        "DataFast",
        "WidgetDevDataFast",
        "Developer",
        148.0,
        true,
        true,
        HardwareNeed::None,
        ShrinkPriority::Normal,
    ),
    catalog_wd(
        "dev_dub",
        "Dub",
        "WidgetDevDub",
        "Developer",
        154.0,
        true,
        true,
        HardwareNeed::None,
        ShrinkPriority::Normal,
    ),
    catalog_wd(
        "social_youtube",
        "YouTube",
        "WidgetSocialYouTube",
        "Productivity",
        112.0,
        true,
        true,
        HardwareNeed::None,
        ShrinkPriority::Normal,
    ),
    catalog_wd(
        "social_twitch",
        "Twitch Followers",
        "WidgetSocialTwitch",
        "Productivity",
        112.0,
        true,
        true,
        HardwareNeed::None,
        ShrinkPriority::Normal,
    ),
    catalog_wd(
        "social_kick",
        "Kick Followers",
        "WidgetSocialKick",
        "Productivity",
        112.0,
        true,
        true,
        HardwareNeed::None,
        ShrinkPriority::Normal,
    ),
    catalog_wd(
        "social_instagram",
        "Instagram Followers",
        "WidgetSocialInstagram",
        "Productivity",
        124.0,
        true,
        true,
        HardwareNeed::None,
        ShrinkPriority::Normal,
    ),
    catalog_wd(
        "social_x",
        "X Followers",
        "WidgetSocialX",
        "Productivity",
        124.0,
        true,
        true,
        HardwareNeed::None,
        ShrinkPriority::Normal,
    ),
    catalog_wd(
        "kick",
        "Kick",
        "WidgetKick",
        "Productivity",
        112.0,
        true,
        true,
        HardwareNeed::None,
        ShrinkPriority::Normal,
    ),
    // Dock-only helpers (no Settings card, but a real dock chip).
    dock_wd(
        "stacks",
        "Folder Stacks",
        "FolderStacks",
        "System & Hardware",
        116.0,
    ),
    dock_wd(
        "groups",
        "App Groups",
        "AppGroups",
        "System & Hardware",
        116.0,
    ),
    // Shell action exposed through the catalog resolver, with no chip of its own.
    shell_wd(
        "showdesktop",
        "Show Desktop",
        "WidgetShowDesktop",
        "Media & Controls",
        58.0,
    ),
];

/// Categories in catalog order, derived from [`BUILTINS`].
pub static WIDGET_CATEGORIES: LazyLock<Vec<&'static str>> = LazyLock::new(|| {
    let mut out: Vec<&'static str> = Vec::new();
    for w in BUILTINS.iter().filter(|w| w.catalog) {
        if !out.contains(&w.category.as_ref()) {
            out.push(w.category.as_ref());
        }
    }
    out
});

/// Built-in catalog cards followed by the dynamically registered custom widgets.
pub fn catalog_widgets() -> impl Iterator<Item = WidgetDescriptorHandle> {
    BUILTINS
        .iter()
        .filter(|w| w.catalog)
        .map(WidgetDescriptorHandle::builtin)
        .chain(super::custom_widgets::descriptor_iter())
}

/// Resolves a widget that owns a dock chip. Case-insensitive, matching the old
/// `widget_descriptor` behavior for `stacks` / `groups`.
pub fn widget_descriptor(id: &str) -> Option<WidgetDescriptorHandle> {
    BUILTINS
        .iter()
        .find(|w| w.dock_descriptor && w.id.eq_ignore_ascii_case(id))
        .map(WidgetDescriptorHandle::builtin)
        .or_else(|| {
            super::custom_widgets::descriptors_arc()
                .iter()
                .find(|w| w.id.eq_ignore_ascii_case(id))
                .cloned()
        })
}

/// Returns the process-lifetime ID for an exact built-in descriptor lookup.
///
/// This is intentionally narrower than [`descriptor_for`]: aliases, compact
/// spellings, custom widgets, and instance IDs do not produce a static string.
/// Static-only integrations can therefore use this helper without borrowing
/// from a dynamic generation or leaking an owned ID.
pub fn builtin_widget_id(id: &str) -> Option<&'static str> {
    BUILTINS
        .iter()
        .find(|descriptor| descriptor.id.eq_ignore_ascii_case(id))
        .map(|descriptor| descriptor.id.as_ref())
}

/// Returns every built-in catalog widget ID in registry order.
/// Preview Studio and determinism tests derive their Dynamic Island catalogs from
/// this single source of truth so new built-in widgets cannot drift out of sync.
pub fn builtin_catalog_ids() -> impl Iterator<Item = &'static str> {
    BUILTINS
        .iter()
        .filter(|descriptor| descriptor.catalog)
        .map(|descriptor| descriptor.id.as_ref())
}

/// Zero-allocation comparison ignoring `_`/`-` and ASCII/Unicode case, matching `compact_id`.
fn eq_compact_id(a: &str, b: &str) -> bool {
    let mut ai = a
        .chars()
        .filter(|c| *c != '_' && *c != '-')
        .flat_map(char::to_lowercase);
    let mut bi = b
        .chars()
        .filter(|c| *c != '_' && *c != '-')
        .flat_map(char::to_lowercase);
    loop {
        match (ai.next(), bi.next()) {
            (Some(ac), Some(bc)) if ac == bc => continue,
            (None, None) => return true,
            _ => return false,
        }
    }
}

/// Resolves a user-facing / legacy widget ID to its canonical catalog ID without heap allocation.
pub fn canonical_widget_id(id: &str) -> &str {
    // Fast path: exact case-insensitive match against built-in IDs (covers 99% of hot-path calls).
    // All virtual/instance IDs contain ':' so skip the 7 instance parsers when none is present.
    if id.as_bytes().contains(&b':') {
        // Virtual per-account email pages (`email:0`, `email:1`, ...) share the `email` descriptor.
        if super::email::email_page_account_index(id).is_some() {
            return "email";
        }
        // Additional finance widget instances (`currency:EUR-TRY`, `markets:ETH`, `crypto:SOL`, `stockmarket:NVDA`).
        if opentaskbar_core::settings::parse_currency_instance_id(id).is_some() {
            return "currency";
        }
        if opentaskbar_core::settings::parse_markets_instance_id(id).is_some() {
            return "markets";
        }
        if opentaskbar_core::settings::parse_crypto_instance_id(id).is_some() {
            return "crypto";
        }
        if opentaskbar_core::settings::parse_stock_market_instance_id(id).is_some() {
            return "stockmarket";
        }
        if opentaskbar_core::settings::parse_git_status_instance_id(id).is_some() {
            return "gitstatus";
        }
        if opentaskbar_core::settings::parse_github_activity_instance_id(id).is_some() {
            return "githubactivity";
        }
    }
    if let Some(w) = BUILTINS.iter().find(|w| w.id.eq_ignore_ascii_case(id)) {
        return w.id.as_ref();
    }
    if let Some((_, canonical)) = WIDGET_ALIASES
        .iter()
        .find(|(alias, _)| alias.eq_ignore_ascii_case(id))
    {
        return canonical;
    }
    // Reference writes `AiUsageClaude` / `KeyboardLayout` while the catalog uses
    // `aiusage_claude` / `keyboard`; ignore word separators so both spellings
    // resolve to the same card. Only catalog IDs participate, exactly as before.
    if let Some(w) = BUILTINS.iter().find(|w| eq_compact_id(w.id.as_ref(), id)) {
        return w.id.as_ref();
    }
    // Dynamic Island instances such as `worldclock@tokyo` belong to their widget.
    if let (base, Some(_)) = super::island_productivity::split_instance(id) {
        let canonical = canonical_widget_id(base);
        if let Some(w) = BUILTINS.iter().find(|w| w.id.as_ref() == canonical) {
            return w.id.as_ref();
        }
    }
    id
}

/// The single ID lookup used by names, flyout gates, options and hardware gating.
/// Accepts canonical IDs, legacy PascalCase spellings and custom widget IDs.
pub fn descriptor_for(id: &str) -> Option<WidgetDescriptorHandle> {
    let canonical = canonical_widget_id(id);
    BUILTINS
        .iter()
        .find(|w| w.id.eq_ignore_ascii_case(id) || w.id.eq_ignore_ascii_case(canonical))
        .map(WidgetDescriptorHandle::builtin)
        .or_else(|| {
            super::custom_widgets::descriptors_arc()
                .iter()
                .find(|w| w.id.eq_ignore_ascii_case(id) || w.id.eq_ignore_ascii_case(canonical))
                .cloned()
        })
}

/// Category → i18n key, shared with `ui::settings::category_label`.
pub fn category_i18n_key(category: &str) -> &str {
    match category {
        "Time & Weather" => "WidgetCategoryTime",
        "System & Hardware" => "WidgetCategorySystem",
        "AI Quotas" => "WidgetCategoryAi",
        "Developer" => "WidgetCategoryDeveloper",
        "Media & Controls" => "WidgetCategoryMedia",
        "Productivity" => "WidgetCategoryProductivity",
        "Finance" => "WidgetCategoryFinance",
        other => other,
    }
}

/// Localized widget name for the settings catalog and widget menus.
pub fn widget_name(id: &str) -> String {
    if super::custom_widgets::is_custom(id) {
        return super::custom_widgets::display_name(id);
    }
    descriptor_for(id).map_or_else(|| id.to_owned(), |w| loc::t(w.name_key.as_ref()).to_owned())
}

/// Single source of truth for widgets that open a popup flyout via direct
/// click or Dynamic Island full-flyout dispatch.
pub fn widget_has_flyout(id: &str) -> bool {
    // The Media chip is intentionally flyout-free: clicks on its body are handled
    // directly (transport controls / play-pause), never open a popup. The descriptor
    // keeps `has_flyout` for catalog/UI metadata, so exclude it explicitly here.
    if id.eq_ignore_ascii_case("media") {
        return false;
    }
    // Custom widgets always expose a flyout (see `custom_widgets::descriptor_for`), even
    // before the first folder scan has produced a descriptor.
    super::custom_widgets::is_custom(id) || descriptor_for(id).is_some_and(|w| w.has_flyout)
}

/// Widgets whose dock click opens no popup at all (neither the island card nor a dock
/// flyout). Their click outcome still expands the Dynamic Island inline card.
pub fn widget_opens_no_dock_popup(id: &str) -> bool {
    matches!(
        canonical_widget_id(id),
        "worldclock" | "battery" | "markets"
    ) || canonical_widget_id(id).starts_with("aiusage_")
}

/// Descriptor of an additional multi-instance widget chip (`currency:EUR-TRY`,
/// `worldclock@tokyo`, …). The returned handle owns the dynamic ID and keeps it
/// alive for exactly as long as the published widget snapshot does.
const MAX_INSTANCE_DESCRIPTORS: usize = 256;

/// Per-dock owner for expanded instance descriptors. The map is deliberately
/// local to the active dock snapshot: no global lock, no process-lifetime IDs,
/// and no retention beyond the bounded cache budget.
#[derive(Default)]
pub struct WidgetInstanceCache {
    descriptors: std::collections::HashMap<String, WidgetDescriptorHandle>,
}

impl WidgetInstanceCache {
    fn instance_descriptor(&mut self, base_id: &str, id: &str) -> Option<WidgetDescriptorHandle> {
        let base = BUILTINS.iter().find(|w| w.id == base_id)?;
        if let Some(descriptor) = self.descriptors.get(id) {
            return Some(descriptor.clone());
        }

        if self.descriptors.len() >= MAX_INSTANCE_DESCRIPTORS {
            let evicted = self.descriptors.keys().next().cloned()?;
            self.descriptors.remove(&evicted);
        }
        let descriptor = WidgetDescriptorHandle::owned(WidgetDescriptor {
            id: Cow::Owned(id.to_owned()),
            catalog: false,
            ..base.clone()
        });
        self.descriptors.insert(id.to_owned(), descriptor.clone());
        Some(descriptor)
    }

    /// Returns a cached email page without formatting its ID on the refresh
    /// path. Formatting is only needed for a newly observed account index.
    fn email_instance_descriptor(&mut self, index: usize) -> Option<WidgetDescriptorHandle> {
        if let Some(descriptor) = self.descriptors.iter().find_map(|(id, descriptor)| {
            let suffix = id.strip_prefix("email:")?;
            (suffix.parse::<usize>().ok() == Some(index)).then(|| descriptor.clone())
        }) {
            return Some(descriptor);
        }
        self.instance_descriptor("email", &format!("email:{index}"))
    }

    /// Returns a cached World Clock page without rebuilding its `worldclock@…`
    /// ID on every refresh. The owned ID is formatted only for a new city.
    fn worldclock_instance_descriptor(&mut self, city_id: &str) -> Option<WidgetDescriptorHandle> {
        if let Some(descriptor) = self.descriptors.iter().find_map(|(id, descriptor)| {
            id.strip_prefix("worldclock@")
                .filter(|cached_city| *cached_city == city_id)
                .map(|_| descriptor.clone())
        }) {
            return Some(descriptor);
        }
        let mut id = String::with_capacity("worldclock@".len() + city_id.len());
        id.push_str("worldclock@");
        id.push_str(city_id);
        self.instance_descriptor("worldclock", &id)
    }

    fn prune_to(&mut self, active: &[WidgetDescriptorHandle]) {
        self.descriptors
            .retain(|id, _| active.iter().any(|descriptor| descriptor.id.as_ref() == id));
    }
}

/// Expands multi-instance dock widgets into one chip per configured instance: the
/// primary instance keeps the catalog descriptor and each additional instance
/// follows it (`<widget>:<INSTANCE>` for finance, `worldclock@<city>` for the
/// World Clock watchlist).
pub fn expand_widget_instances(
    widgets: Vec<WidgetDescriptorHandle>,
    settings: &DockSettings,
) -> Vec<WidgetDescriptorHandle> {
    expand_widget_instances_with_cache(widgets, settings, &mut WidgetInstanceCache::default())
}

/// Expands instances using the caller-owned bounded cache. Production docks
/// keep this cache across refreshes, so unchanged IDs reuse their descriptors.
pub fn expand_widget_instances_with_cache(
    widgets: Vec<WidgetDescriptorHandle>,
    settings: &DockSettings,
    cache: &mut WidgetInstanceCache,
) -> Vec<WidgetDescriptorHandle> {
    let mut out = Vec::with_capacity(widgets.len());
    for widget in widgets {
        let instance_base = match widget.id.as_ref() {
            "currency" => Some("currency"),
            "crypto" => Some("crypto"),
            "stockmarket" => Some("stockmarket"),
            "gitstatus" => Some("gitstatus"),
            "githubactivity" => Some("githubactivity"),
            "weather" => Some("weather"),
            "prayer" => Some("prayer"),
            "worldclock" if !settings.worldclock_cities.is_empty() => Some("worldclock"),
            _ => None,
        };
        out.push(widget);
        match instance_base {
            Some("currency") => {
                out.extend(
                    settings
                        .currency_instance_ids()
                        .iter()
                        .skip(1)
                        .filter_map(|id| cache.instance_descriptor("currency", id)),
                );
            }
            Some("crypto") => {
                out.extend(
                    settings
                        .crypto_instance_ids()
                        .iter()
                        .skip(1)
                        .filter_map(|id| cache.instance_descriptor("crypto", id)),
                );
            }
            Some("stockmarket") => {
                out.extend(
                    settings
                        .stock_market_instance_ids()
                        .iter()
                        .skip(1)
                        .filter_map(|id| cache.instance_descriptor("stockmarket", id)),
                );
            }
            Some("gitstatus") => {
                out.extend(
                    settings
                        .git_status_instance_ids()
                        .iter()
                        .skip(1)
                        .filter_map(|id| cache.instance_descriptor("gitstatus", id)),
                );
            }
            Some("githubactivity") => {
                out.extend(
                    settings
                        .github_activity_instance_ids()
                        .iter()
                        .skip(1)
                        .filter_map(|id| cache.instance_descriptor("githubactivity", id)),
                );
            }
            Some("weather") => {
                out.extend(
                    settings
                        .weather_instance_ids()
                        .iter()
                        .skip(1)
                        .filter_map(|id| cache.instance_descriptor("weather", id)),
                );
            }
            Some("prayer") => {
                out.extend(
                    settings
                        .prayer_instance_ids()
                        .iter()
                        .skip(1)
                        .filter_map(|id| cache.instance_descriptor("prayer", id)),
                );
            }
            Some("worldclock") => {
                out.extend(
                    super::telemetry::tracked_world_cities(settings)
                        .iter()
                        .skip(1)
                        .filter_map(|city| cache.worldclock_instance_descriptor(city.id)),
                );
            }
            _ => {}
        }
    }
    out
}

/// Expands the plain `email` descriptor into one cache-owned chip per connected
/// account (`email:0`, `email:1`, …) at its order position, mirroring
/// `expand_email_island_pages`: with 0 or 1 account the plain descriptor is
/// kept unchanged.
pub fn expand_email_dock_instances(
    widgets: Vec<WidgetDescriptorHandle>,
    email_account_count: usize,
) -> Vec<WidgetDescriptorHandle> {
    expand_email_dock_instances_with_cache(
        widgets,
        email_account_count,
        &mut WidgetInstanceCache::default(),
    )
}

/// Email expansion using the caller-owned bounded instance cache.
pub fn expand_email_dock_instances_with_cache(
    widgets: Vec<WidgetDescriptorHandle>,
    email_account_count: usize,
    cache: &mut WidgetInstanceCache,
) -> Vec<WidgetDescriptorHandle> {
    if email_account_count <= 1 {
        cache.prune_to(&widgets);
        return widgets;
    }
    let mut out = Vec::with_capacity(widgets.len() + email_account_count - 1);
    for widget in widgets {
        if widget.id.as_ref() == "email" {
            out.extend(
                (0..email_account_count).filter_map(|idx| cache.email_instance_descriptor(idx)),
            );
        } else {
            out.push(widget);
        }
    }
    cache.prune_to(&out);
    out
}

/// True when hovering the dock chip may automatically open a popup flyout.
///
/// AI quota widgets open their detail flyout on direct click (respecting
/// Claude's app-launch preference) and from Dynamic Island, but must not
/// auto-pop on hover because hover expands compact AI chips inline.
pub fn widget_has_hover_flyout(id: &str) -> bool {
    if !widget_has_flyout(id) {
        return false;
    }
    let canonical = canonical_widget_id(id);
    super::telemetry::ai_provider_meta(canonical).is_none()
}

/// Widgets currently rendered on the dock. Reads the effective enabled state
/// from `DockSettings::is_widget_enabled`; Focus Mode hides widgets here just
/// as `WidgetCoordinator.Apply` does.
///
/// Folder stacks and app groups are rendered directly in the dock strip
/// (folder icons and stacked app-group slots) rather than as `"stacks"` /
/// `"groups"` widget chips, so neither is pushed here (their metadata
/// descriptors remain in [`BUILTINS`] for legacy lookups).
pub fn active_widgets(settings: &DockSettings) -> Vec<WidgetDescriptorHandle> {
    catalog_widgets()
        .filter(|w| settings.is_widget_enabled(w.id.as_ref()))
        .collect()
}

/// Dynamic Clock chip width accounting for seconds, 12-hour AM/PM suffix, date style,
/// opt-in appearance, and beside-vs-below layout.
pub fn clock_width_dips(settings: &DockSettings) -> f32 {
    clock_width_dips_for(settings, settings.clock_appearance)
}

/// [`clock_width_dips`] for a host that paints `appearance` instead of the selected one.
pub(crate) fn clock_width_dips_for(
    settings: &DockSettings,
    appearance: opentaskbar_core::settings::ClockAppearance,
) -> f32 {
    use opentaskbar_core::settings::{ClockAppearance, ClockDateLayout, ClockDateStyle};
    let time_w: f32 = match (settings.clock_24_hour, settings.clock_show_seconds) {
        (true, false) => 50.0,
        (true, true) => 70.0,
        (false, false) => 68.0,
        (false, true) => 88.0,
    };
    let date_w: f32 = match settings.date_style {
        ClockDateStyle::Hidden => 0.0,
        ClockDateStyle::ShortDateOnly => 60.0,
        ClockDateStyle::DayAndShortDate | ClockDateStyle::Unknown => 78.0,
        ClockDateStyle::NumericDate => 78.0,
        ClockDateStyle::MonthDayWeekday => 78.0,
    };
    match appearance.resolved() {
        ClockAppearance::Original | ClockAppearance::Unknown => {
            if settings.date_style == ClockDateStyle::Hidden {
                return (34.0 + time_w + 10.0).max(88.0);
            }
            match settings.clock_date_layout {
                ClockDateLayout::Below => (32.0 + time_w.max(date_w) + 12.0).clamp(92.0, 128.0),
                ClockDateLayout::Beside | ClockDateLayout::DateFirst | ClockDateLayout::Unknown => {
                    (32.0 + time_w + 12.0 + date_w + 8.0).clamp(142.0, 224.0)
                }
            }
        }
        ClockAppearance::StackedClassic => {
            if settings.date_style == ClockDateStyle::Hidden {
                (22.0 + time_w).max(68.0)
            } else {
                (22.0 + time_w.max(date_w)).clamp(84.0, 136.0)
            }
        }
        ClockAppearance::BesideSplit => {
            if settings.date_style == ClockDateStyle::Hidden {
                (22.0 + time_w).max(68.0)
            } else {
                (22.0 + time_w + 17.0 + date_w).clamp(132.0, 220.0)
            }
        }
        ClockAppearance::CalendarLeaf | ClockAppearance::AnalogDial => {
            (22.0 + 22.0 + 8.0 + time_w.max(date_w)).clamp(108.0, 168.0)
        }
        ClockAppearance::DayProgress => {
            (22.0 + time_w.max(date_w) + 8.0 + 34.0).clamp(120.0, 186.0)
        }
        ClockAppearance::TimezoneCapsule => {
            (22.0 + time_w.max(date_w) + 8.0 + 54.0).clamp(138.0, 210.0)
        }
    }
}

/// Dynamic Weather chip width (`196` full with Hi/Lo range, `120` compact).
pub fn weather_width_dips(compact: bool) -> f32 {
    if compact { 120.0 } else { 196.0 }
}

/// The dedicated weather switch hides the place, condition and daily range.
#[must_use]
pub fn weather_icon_only(settings: &DockSettings) -> bool {
    setting_bool(settings, "WeatherCompactMode", false)
}

/// Resolve the icon-only switch independently of the shared widget density.
pub fn weather_width_dips_for(settings: &DockSettings) -> f32 {
    let appearance = settings.weather_appearance.resolved();
    if !appearance.is_original() {
        return opentaskbar_ui::weather_style::weather_styled_base_width(appearance, false);
    }
    if weather_icon_only(settings) {
        90.0
    } else {
        weather_width_dips(
            opentaskbar_core::settings::resolve_widget_density(settings, "weather")
                == opentaskbar_core::settings::WidgetDensityMode::Compact,
        )
    }
}

/// Weather chips only have room for the Hi/Lo range at the full 196 DIP layout.
#[must_use]
pub fn weather_show_range(width_dips: f32) -> bool {
    width_dips >= WEATHER_FULL_LAYOUT_MIN_DIPS
}

const WEATHER_FULL_LAYOUT_MIN_DIPS: f32 = 184.0;

/// Keep the compact layout while giving the localized weather labels room to grow.
pub fn weather_width_for_content(
    spec: &opentaskbar_ui::chip_spec::WidgetChipSpec,
    base_width: f32,
    measure: impl Fn(&str, f32, bool) -> f32,
) -> f32 {
    use opentaskbar_design::fonts::{scaled_role_size, scaled_size};
    use opentaskbar_design::tokens::TypeRole;
    use opentaskbar_ui::chip_spec::WidgetChipSpec;

    let WidgetChipSpec::Weather {
        available,
        icon_only,
        temp,
        place,
        condition,
        today_range,
        ..
    } = spec
    else {
        return base_width;
    };
    if let Some(styled_width) =
        opentaskbar_ui::weather_style::weather_styled_width_dips(spec, base_width, &measure)
    {
        return styled_width;
    }
    if !available {
        return base_width
            .max(36.0 + measure(condition, scaled_role_size(TypeRole::ChipSecondary), false));
    }

    let full = !icon_only && weather_show_range(base_width);
    let temp_width = measure(temp, scaled_size(if full { 18.0 } else { 15.0 }), true).max(32.0);
    // Left inset, icon well (at most 26 DIP), and icon-to-temperature gap.
    let temp_right = 8.0 + 26.0 + 6.0 + temp_width;
    if *icon_only {
        return base_width.max(temp_right + 8.0);
    }
    let label_width = measure(place, scaled_size(11.0), true)
        .max(measure(condition, scaled_size(10.0), false))
        .max(18.0);
    let right_inset = if full {
        today_range.as_deref().map_or(8.0, |range| {
            weather_range_column_width(range, |text, bold| measure(text, scaled_size(10.0), bold))
        })
    } else {
        8.0
    };
    let content_width = temp_right + 5.0 + label_width + right_inset + 2.0;
    if full {
        base_width.max(content_width)
    } else {
        // Width-based overflow compaction also uses this threshold to hide the range.
        base_width.max(content_width.min(WEATHER_FULL_LAYOUT_MIN_DIPS - 1.0))
    }
}

/// The divider and insets leave 16 DIP outside the range text itself.
pub fn weather_range_column_width(range: &str, measure: impl Fn(&str, bool) -> f32) -> f32 {
    let text_width = match range.split_once('/') {
        Some((hi, lo)) if !hi.trim().is_empty() && !lo.trim().is_empty() => {
            measure(&format!("↑{}", hi.trim()), true)
                .max(measure(&format!("↓{}", lo.trim()), false))
        }
        _ => measure(range, true),
    };
    (text_width + 18.0).max(58.0)
}

/// Whether the Net Speed chip is in its compact, graph-free mode. The per-widget
/// switch and the shared density setting both feed this one decision.
#[must_use]
pub fn netspeed_compact(settings: &DockSettings) -> bool {
    setting_bool(settings, "NetSpeedCompactMode", false)
        || opentaskbar_core::settings::resolve_widget_density(settings, "netspeed")
            == opentaskbar_core::settings::WidgetDensityMode::Compact
}

/// Dynamic Net Speed chip width (`156` with the sparkline lanes, `88` compact speeds only).
pub fn netspeed_width_dips(compact: bool) -> f32 {
    if compact { 88.0 } else { 156.0 }
}

/// Dynamic Net Speed chip width for a specific appearance, compact mode, and icon toggle.
#[must_use]
pub fn netspeed_width_dips_for(
    appearance: opentaskbar_core::settings::NetSpeedAppearance,
    compact: bool,
    show_icon: bool,
) -> f32 {
    use opentaskbar_core::settings::NetSpeedAppearance as Look;
    let resolved = appearance.resolved();
    if matches!(resolved, Look::Original | Look::Unknown) {
        return netspeed_width_dips(compact);
    }
    let icon_extra = if show_icon { 18.0 } else { 0.0 };
    let base = match resolved {
        Look::Original | Look::Unknown => return netspeed_width_dips(compact),
        Look::Stacked => {
            if compact {
                88.0
            } else {
                96.0
            }
        }
        Look::Horizontal => {
            if compact {
                144.0
            } else {
                160.0
            }
        }
        Look::DirectionBars => {
            if compact {
                140.0
            } else {
                156.0
            }
        }
        Look::CompactColumns => {
            if compact {
                90.0
            } else {
                102.0
            }
        }
        Look::FilledCapsule => {
            if compact {
                148.0
            } else {
                168.0
            }
        }
        Look::SingleFocus => {
            if compact {
                134.0
            } else {
                150.0
            }
        }
    };
    base + icon_extra
}

/// Dynamic Net Speed chip width resolved from the user's current settings.
#[must_use]
pub fn netspeed_width_dips_for_settings(settings: &DockSettings) -> f32 {
    netspeed_width_dips_for(
        settings.net_speed_appearance,
        netspeed_compact(settings),
        settings.net_speed_show_icon,
    )
}

/// Dynamic Brightness chip width (`136` with warm bar + percentage readout, `48` icon-only sun pill).
#[must_use]
pub fn brightness_width_dips(show_percent: bool) -> f32 {
    if show_percent { 136.0 } else { 48.0 }
}

/// Dynamic Period Progress chip width (`152` bar + percentage, `116` bar only, `92` percentage only).
#[must_use]
pub const fn period_progress_width_dips(
    mode: opentaskbar_core::settings::PeriodProgressChipMode,
) -> f32 {
    match mode {
        opentaskbar_core::settings::PeriodProgressChipMode::Both => 152.0,
        opentaskbar_core::settings::PeriodProgressChipMode::Bar => 116.0,
        opentaskbar_core::settings::PeriodProgressChipMode::Percent => 92.0,
    }
}

/// Dynamic Prayer chip width (`152` full two-line layout, `90` compact single time line).
pub fn prayer_width_dips(compact: bool) -> f32 {
    prayer_width_dips_for(compact, false)
}

/// Prayer chip width; the localized hours+minutes countdown needs extra room.
pub fn prayer_width_dips_for(compact: bool, hours: bool) -> f32 {
    if compact {
        90.0
    } else if hours {
        176.0
    } else {
        152.0
    }
}

/// Dynamic Storage chip width from fixed drives only + compact mode (`primary_only`).
pub fn storage_width_dips(fixed_drive_count: usize, compact: bool) -> f32 {
    storage_width_dips_for(fixed_drive_count, compact, false)
}

/// Dynamic Storage chip width distinguishing `StorageCompactMode` (`primary_only`: show only
/// primary drive `C:`) from `WidgetDensity::Compact` (`density_compact`: keep all drives up to 3
/// in a narrower `C: 48%  D: 53%` layout without the verbose `240 / 465 GB` subtitle).
pub fn storage_width_dips_for(
    fixed_drive_count: usize,
    primary_only: bool,
    density_compact: bool,
) -> f32 {
    if fixed_drive_count == 0 {
        return 76.0;
    }
    let shown = if primary_only {
        1
    } else {
        fixed_drive_count.clamp(1, 3)
    };
    if primary_only {
        if density_compact { 84.0 } else { 104.0 }
    } else if density_compact {
        (shown as f32 * 68.0 + 16.0).max(84.0)
    } else {
        (shown as f32 * 108.0 + 16.0).max(118.0)
    }
}

/// Dynamic BluetoothBattery chip width excluding ignored devices (`74` DIP tiles
/// so three-digit `%100` / `100%` labels and a charging bolt fit without ellipsis).
pub fn bluetooth_width_dips(visible_device_count: usize) -> f32 {
    let n = visible_device_count.min(3);
    if n == 0 {
        72.0
    } else {
        (n as f32 * 74.0 + 14.0).max(88.0)
    }
}

/// Device tiles the BluetoothBattery chip shows at most.
pub const BLUETOOTH_MAX_TILES: usize = 3;
/// Horizontal inset of the first BluetoothBattery tile inside the chip.
const BLUETOOTH_TILE_INSET: f32 = 6.0;

/// Left edge and width of BluetoothBattery tile `index` in a `width`-DIP chip showing `count`
/// devices. The chip painter and the hover hit test share it so a tooltip always names the
/// tile under the pointer.
pub fn bluetooth_tile_span(width: f32, count: usize, index: usize) -> (f32, f32) {
    let tile_w = (width - BLUETOOTH_TILE_INSET * 2.0) / count.clamp(1, BLUETOOTH_MAX_TILES) as f32;
    (BLUETOOTH_TILE_INSET + index as f32 * tile_w, tile_w)
}

/// BluetoothBattery tile under `rel_x` (chip-relative DIPs), clamped to the shown tiles.
pub fn bluetooth_tile_at(rel_x: f32, width: f32, count: usize) -> Option<u8> {
    let shown = count.min(BLUETOOTH_MAX_TILES);
    if shown == 0 {
        return None;
    }
    let (start, tile_w) = bluetooth_tile_span(width, shown, 0);
    let index = ((rel_x - start) / tile_w.max(1.0)).floor().max(0.0) as usize;
    u8::try_from(index.min(shown - 1)).ok()
}

/// Dynamic SystemStats chip width matching visible stat columns (`1..=4`).
pub fn stats_width_dips(col_count: u8) -> f32 {
    match col_count {
        1 => 64.0,
        2 => 114.0,
        3 => 168.0,
        _ => 226.0,
    }
}

/// Narrowest System Stats column that still fits a short heading (`GPU °C`) and a
/// three-digit percentage without trimming at the default typography.
pub const STATS_MIN_COLUMN_DIPS: f32 = 40.0;
/// Conservative Segoe UI line height used to reserve non-clipping Stats text rows.
const STATS_LINE_HEIGHT: f32 = 1.35;

/// Horizontal System Stats metrics shared by the dock painter and the Settings preview.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StatsColumnLayout {
    pub pad_x: f32,
    pub gap: f32,
    pub column_width: f32,
    pub text_width: f32,
}

/// Fits `count` stat columns into `chip_width`. Full-width chips keep the reference
/// 10 DIP inset/gap. Compact chips reserve balanced gutters around their bars,
/// while text can use the space up to the divider when needed.
#[must_use]
pub fn stats_column_layout(chip_width: f32, column_count: usize) -> StatsColumnLayout {
    let count = column_count.clamp(1, 4) as f32;
    let width = if chip_width.is_finite() {
        chip_width.max(1.0)
    } else {
        1.0
    };
    let gutter = ((width - STATS_MIN_COLUMN_DIPS * count) / (count + 1.0))
        .clamp(6.0, 10.0)
        .min(width / (2.0 * (count + 1.0)));
    let column_width = (width - gutter * (count + 1.0)) / count;
    let text_width =
        column_width.max(STATS_MIN_COLUMN_DIPS.min(column_width + (gutter - 1.0).max(0.0) * 0.5));
    StatsColumnLayout {
        pad_x: gutter,
        gap: gutter,
        column_width,
        text_width,
    }
}

/// Vertical System Stats metrics shared by the dock painter and the Settings preview.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StatsRowLayout {
    /// Already multiplied by the caller's text scale.
    pub label_size: f32,
    /// Already multiplied by the caller's text scale, shrunk when the row is short.
    pub value_size: f32,
    pub label_top: f32,
    pub label_bottom: f32,
    pub value_top: f32,
    pub value_bottom: f32,
    pub bar_y: f32,
    pub bar_h: f32,
    pub divider_h: f32,
}

/// Fits and centers the three rows as a group, leaving extra room below the
/// bars because text has its own internal leading and the card corners curve in.
#[must_use]
pub fn stats_row_layout(height_dips: f32, text_scale: f32) -> StatsRowLayout {
    let height = if height_dips.is_finite() {
        height_dips.max(1.0)
    } else {
        1.0
    };
    let scale = if text_scale.is_finite() && text_scale > 0.0 {
        text_scale
    } else {
        1.0
    };
    let compact = height < 36.0;
    let tiny = height < 30.0;
    let label_base = if tiny {
        8.0
    } else if height < 33.0 {
        8.5
    } else if height < 40.0 {
        9.0
    } else {
        10.0
    };
    let value_base = if tiny {
        9.5
    } else if height < 33.0 {
        10.5
    } else if height < 38.0 {
        11.0
    } else {
        12.0
    };
    let bar_h: f32 = if tiny {
        1.5
    } else if compact {
        2.0
    } else {
        2.5
    };
    let bar_h = bar_h.min(height * 0.1);
    let bottom_pad: f32 = if tiny {
        2.0
    } else if compact {
        3.5
    } else {
        5.0
    };
    let bottom_pad = bottom_pad.min(height * 0.15);
    let top_pad = (height * 0.05).min(2.0);
    let label_gap = 0.5_f32.min(height * 0.03);
    let bar_gap = 1.0_f32.min(height * 0.05);
    let available_text_height = height - top_pad - bottom_pad - bar_h - label_gap - bar_gap;
    let fitted_scale =
        scale.min(available_text_height / ((label_base + value_base) * STATS_LINE_HEIGHT));
    let label_size = label_base * fitted_scale;
    let value_size = value_base * fitted_scale;
    let label_height = label_size * STATS_LINE_HEIGHT;
    let value_height = value_size * STATS_LINE_HEIGHT;
    let extra_space = (available_text_height - label_height - value_height).max(0.0);
    let label_top = top_pad + extra_space * 0.5;
    let label_bottom = label_top + label_height;
    let value_top = label_bottom + label_gap;
    let value_bottom = value_top + value_height;
    let bar_y = value_bottom + bar_gap;
    StatsRowLayout {
        label_size,
        value_size,
        label_top,
        label_bottom,
        value_top,
        value_bottom,
        bar_y,
        bar_h,
        divider_h: (height - 12.0).clamp(14.0, 20.0).min(height),
    }
}

/// Horizontal chrome reserved by `paint.rs` for social chips:
/// left brand badge + divider + gap (`tx = 39.0`) plus right inset (`8.0`).
pub const SOCIAL_CHIP_CHROME_DIPS: f32 = 47.0;

fn estimate_social_text_width(text: &str, size_pt: f32) -> f32 {
    let em: f32 = text
        .chars()
        .map(|c| match c {
            '\u{2E80}'.. => 1.0,
            ' ' | '.' | ',' | ':' | '|' | 'i' | 'l' | 'j' | 'I' => 0.3,
            'm' | 'w' | 'M' | 'W' => 0.85,
            c if c.is_uppercase() => 0.68,
            _ => 0.55,
        })
        .sum();
    em * size_pt
}

/// Content-aware compact chip width for social widgets (`social_youtube`, `social_twitch`,
/// `social_kick`, `social_instagram`, `social_x`), aligned with `paint.rs` (`47.0 DIP` chrome).
///
/// Single-column chips clamp to `96.0..=128.0` DIP; dual-column chips (`social_x`,
/// `social_instagram`) clamp to `104.0..=136.0` DIP.
#[must_use]
pub fn social_chip_width_dips(handle: &str, value_display: &str, dual_column: bool) -> f32 {
    let text_w = estimate_social_text_width(handle.trim(), 10.0)
        .max(estimate_social_text_width(value_display.trim(), 12.0));
    let raw = (SOCIAL_CHIP_CHROME_DIPS + text_w).ceil();
    if dual_column {
        raw.clamp(104.0, 136.0)
    } else {
        raw.clamp(96.0, 128.0)
    }
}

/// Only reject a device when a local capability probe establishes absence.
pub fn hardware_install_allowed(id: &str) -> bool {
    match descriptor_for(id).map(|widget| widget.hardware) {
        Some(HardwareNeed::Battery) => super::sample_battery().has_battery,
        _ => true,
    }
}

#[cfg(test)]
mod tests;
