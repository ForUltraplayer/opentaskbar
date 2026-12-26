//! Standalone native GPUI Preview Studio (`OpenTaskBar.exe --preview` or
//! `cargo xtask preview`).
//!
//! Renders widgets, flyouts, Dynamic Island pills/cards, isolated Settings
//! pages, and right-click context menus offscreen using the production painters
//! without starting the dock, acquiring its mutex, hiding Explorer's taskbar,
//! registering global hooks, starting telemetry workers, or saving settings.
//! Every visual preview surface displays Dark and Light variants side by side
//! so contrast, borders, and transparency can be compared directly.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use gpui::{
    AnyElement, App, Bounds, Context, FocusHandle, InteractiveElement, KeyDownEvent, MouseButton,
    RenderImage, ScrollHandle, SharedString, TitlebarOptions, Window, WindowBackgroundAppearance,
    WindowBounds, WindowOptions, div, prelude::*, px, rgba, size,
};
use opentaskbar_core::i18n as loc;
use opentaskbar_core::settings::{AppTheme, DockSettings};
use opentaskbar_design::fonts;
use opentaskbar_design::icons::glyph_for_icon;
use opentaskbar_ui::chip_spec::{ChipChrome, WidgetInteraction};
use opentaskbar_ui::flyout::{
    CalendarView, FlyoutEdge, FlyoutOptions, FlyoutSpec, render_flyout_spec_offscreen,
    show_flyout_interactive_with_options,
};
use opentaskbar_ui::menu::{
    BorderStyle, MenuEntry, MenuIcon, show_popup_menu_with_anchor, to_app_icon,
};
use opentaskbar_ui::settings_search::SettingsPage;
use opentaskbar_widgets_ui as widgets;

use crate::components::{
    ButtonVariant, UiTheme, button, icon_glyph, segmented_item, segmented_track,
};
use crate::{PreviewStudioOptions, SettingsTeardownGuard, SettingsView, fit_settings_size};

const STUDIO_MIN_W: f32 = 960.0;
const STUDIO_MIN_H: f32 = 640.0;
const STUDIO_DEFAULT_W: f32 = 1360.0;
const STUDIO_DEFAULT_H: f32 = 880.0;
const SIDEBAR_W: f32 = 212.0;
const ISLAND_PILL_W: f32 = 216.0;
const ISLAND_PILL_H: f32 = 38.0;
const ISLAND_CARD_W: f32 = 420.0;
const ISLAND_CARD_H: f32 = 320.0;
const MAX_CACHE_ENTRIES: usize = 3072;
const WIDGET_FRAME_RASTER_BUDGET: usize = 24;
const LARGE_FRAME_RASTER_BUDGET: usize = 4;
const WIDGET_SECTION_HEADER_H: f32 = 32.0;
const WIDGET_SECTIONS_SPACING: f32 = 24.0;
const WIDGET_CARD_GAP: f32 = 16.0;
const WIDGET_OVERSCAN_PX: f32 = 900.0;
const WIDGET_TOP_EST_H: f32 = 80.0;
const SCROLL_SYNC_DELTA_PX: f32 = 48.0;
const VARIANT_TILE_STAGE_H: f32 = 46.0;
const CHROME_STAGE_H: f32 = 52.0;
const SCALE_LABEL_W: f32 = 40.0;
const PREVIEW_LOCALES: [&str; 5] = ["en-US", "tr-TR", "ar", "ja-JP", "de-DE"];
const PREVIEW_SCALES: [f32; 3] = [1.0, 1.5, 2.0];

// Flat matte stage backdrops without heavy inner borders so dark and light
// chips can be compared effortlessly down crisp vertical columns.
const DARK_STAGE_BG: u32 = 0x0f11_16ff;
const LIGHT_STAGE_BG: u32 = 0xf2f3_f7ff;

fn island_preview_ids() -> Vec<&'static str> {
    widgets::registry::builtin_catalog_ids().collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum PreviewTab {
    Widgets,
    Flyouts,
    DynamicIsland,
    Settings,
    ContextMenus,
}

impl PreviewTab {
    pub(crate) const ALL: [Self; 5] = [
        Self::Widgets,
        Self::Flyouts,
        Self::DynamicIsland,
        Self::Settings,
        Self::ContextMenus,
    ];

    pub(crate) fn from_cli(value: Option<&str>) -> Self {
        let Some(raw) = value.map(str::trim) else {
            return Self::Widgets;
        };
        match raw.to_ascii_lowercase().as_str() {
            "widget" | "widgets" | "chip" | "chips" => Self::Widgets,
            "flyout" | "flyouts" | "panel" | "panels" => Self::Flyouts,
            "island" | "dynamic-island" | "dynamicisland" | "dynamic_island" => Self::DynamicIsland,
            "setting" | "settings" => Self::Settings,
            "menu" | "menus" | "context" | "context-menu" | "context-menus" | "context_menus" => {
                Self::ContextMenus
            }
            _ => Self::Widgets,
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::Widgets => "tab-widgets",
            Self::Flyouts => "tab-flyouts",
            Self::DynamicIsland => "tab-island",
            Self::Settings => "tab-settings",
            Self::ContextMenus => "tab-menus",
        }
    }

    fn glyph(self) -> &'static str {
        match self {
            Self::Widgets => "\u{E71D}",
            Self::Flyouts => "\u{E8A7}",
            Self::DynamicIsland => "\u{EC4F}",
            Self::Settings => "\u{E713}",
            Self::ContextMenus => "\u{E700}",
        }
    }

    fn label(self) -> String {
        match self {
            Self::Widgets => loc::t("SurfaceWidget").to_owned(),
            Self::Flyouts => loc::t("SurfaceFlyout").to_owned(),
            Self::DynamicIsland => loc::t("DynamicIslandTitle").to_owned(),
            Self::Settings => loc::t("Settings").to_owned(),
            Self::ContextMenus => loc::t("SurfaceMenu").to_owned(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum WidgetCategory {
    TimeWeather,
    System,
    MediaControls,
    Developer,
    Ai,
    Finance,
    Productivity,
    Custom,
}

impl WidgetCategory {
    const ALL: [Self; 8] = [
        Self::TimeWeather,
        Self::System,
        Self::MediaControls,
        Self::Developer,
        Self::Ai,
        Self::Finance,
        Self::Productivity,
        Self::Custom,
    ];

    fn for_widget(id: &str) -> Self {
        if id.starts_with("aiusage_") {
            return Self::Ai;
        }
        if id.starts_with("dev_") {
            return Self::Developer;
        }
        match id {
            "clock" | "worldclock" | "prayer" | "stopwatch" | "countdown" | "focus"
            | "screentime" | "dayprogress" | "weekprogress" | "monthprogress" | "yearprogress"
            | "awake" | "weather" => Self::TimeWeather,
            "stats" | "storage" | "battery" | "bluetoothbattery" | "powermode" | "netspeed"
            | "keyboard" | "screenshot" => Self::System,
            "media" | "audio" | "brightness" | "quicksettings" | "twitch" | "kick"
            | "social_youtube" | "social_twitch" | "social_kick" | "social_instagram"
            | "social_x" => Self::MediaControls,
            "githubactivity" | "gitstatus" => Self::Developer,
            "currency" | "crypto" | "stockmarket" => Self::Finance,
            "quicknotes" | "stickynotes" | "todo" | "filedrop" | "clipboardhistory" | "email" => {
                Self::Productivity
            }
            _ => Self::Custom,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::TimeWeather => loc::t("WidgetCategoryTime"),
            Self::System => loc::t("WidgetCategorySystem"),
            Self::MediaControls => loc::t("WidgetCategoryMedia"),
            Self::Developer => loc::t("WidgetCategoryDeveloper"),
            Self::Ai => loc::t("WidgetCategoryAi"),
            Self::Finance => loc::t("WidgetCategoryFinance"),
            Self::Productivity => loc::t("WidgetCategoryProductivity"),
            Self::Custom => "Custom",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum PreviewStateKind {
    Idle,
    Hovered,
    Pressed,
}

impl PreviewStateKind {
    const ALL: [Self; 3] = [Self::Idle, Self::Hovered, Self::Pressed];

    fn to_interaction(self) -> WidgetInteraction {
        match self {
            Self::Idle => WidgetInteraction::Idle,
            Self::Hovered => WidgetInteraction::Hovered(None),
            Self::Pressed => WidgetInteraction::Pressed(None),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Idle => loc::t("Idle"),
            Self::Hovered => "Hover",
            Self::Pressed => "Pressed",
        }
    }
}

const CHROME_OPTIONS: [ChipChrome; 4] = [
    ChipChrome::Card,
    ChipChrome::Glass,
    ChipChrome::Bare,
    ChipChrome::FrostedPill,
];

fn chrome_index(chrome: ChipChrome) -> usize {
    CHROME_OPTIONS
        .iter()
        .position(|candidate| *candidate == chrome)
        .unwrap_or(0)
}

fn chrome_label(chrome: ChipChrome) -> &'static str {
    match chrome {
        ChipChrome::Card => "Card",
        ChipChrome::Glass => loc::t("SurfaceGlass"),
        ChipChrome::Bare => "Bare",
        ChipChrome::FrostedPill => "Frosted",
    }
}

fn scale_index(scale: f32) -> usize {
    PREVIEW_SCALES
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| ((*a - scale).abs()).total_cmp(&((*b - scale).abs())))
        .map_or(0, |(idx, _)| idx)
}

fn format_display_label(raw: &str) -> String {
    match raw {
        "quicksettings" => "Quick Settings".to_owned(),
        "screentime" => "Screen Time".to_owned(),
        "bluetoothbattery" => "Bluetooth Battery".to_owned(),
        "powermode" => "Power Mode".to_owned(),
        "dayprogress" => "Day Progress".to_owned(),
        "weekprogress" => "Week Progress".to_owned(),
        "monthprogress" => "Month Progress".to_owned(),
        "yearprogress" => "Year Progress".to_owned(),
        "worldclock" => "World Clock".to_owned(),
        "netspeed" => "Net Speed".to_owned(),
        "systemstats" => "System Stats".to_owned(),
        "quicknotes" => "Quick Notes".to_owned(),
        "stickynotes" => "Sticky Notes".to_owned(),
        "filedrop" => "File Drop".to_owned(),
        "clipboardhistory" => "Clipboard History".to_owned(),
        "stockmarket" => "Stock Market".to_owned(),
        "githubactivity" => "GitHub Activity".to_owned(),
        "gitstatus" => "Git Status".to_owned(),
        "dev_github_notifications" => "GitHub Notifications".to_owned(),
        "dev_github_activity" => "GitHub Activity".to_owned(),
        "dev_github_overview" => "GitHub Overview".to_owned(),
        "dev_datafast" => "DataFast".to_owned(),
        "dev_leetcode" => "LeetCode".to_owned(),
        "dev_plausible" => "Plausible".to_owned(),
        "dev_dub" => "Dub".to_owned(),
        "dev_resend" => "Resend".to_owned(),
        "dev_linear" => "Linear".to_owned(),
        "dev_supabase" => "Supabase".to_owned(),
        "social_youtube" => "YouTube".to_owned(),
        "social_twitch" => "Twitch".to_owned(),
        "social_kick" => "Kick".to_owned(),
        "social_instagram" => "Instagram".to_owned(),
        "social_x" => "X".to_owned(),
        "aiusage_opencode" => "AI OpenCode".to_owned(),
        "aiusage_openrouter" => "AI OpenRouter".to_owned(),
        "aiusage_deepseek" => "AI DeepSeek".to_owned(),
        "custom:preview-test" => "Custom Widget".to_owned(),
        _ => raw
            .replace("aiusage_", "AI ")
            .replace("dev_", "")
            .replace("social_", "")
            .split(['_', '-', ' ', ':'])
            .filter(|part| !part.is_empty())
            .map(|part| {
                let mut chars = part.chars();
                match chars.next() {
                    Some(first) => {
                        let mut out = first.to_uppercase().to_string();
                        out.push_str(chars.as_str());
                        out
                    }
                    None => String::new(),
                }
            })
            .collect::<Vec<_>>()
            .join(" "),
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct RenderCacheKey {
    surface: PreviewTab,
    id: String,
    variant: String,
    is_dark: bool,
    scale_bits: u32,
    locale: String,
    chrome: u8,
    interaction: u8,
}

struct CachedSurface {
    width: f32,
    height: f32,
    image: Option<Arc<RenderImage>>,
}

struct SurfaceCache {
    entries: HashMap<RenderCacheKey, CachedSurface>,
    order: VecDeque<RenderCacheKey>,
    capacity: usize,
}

impl SurfaceCache {
    fn new(capacity: usize) -> Self {
        Self {
            entries: HashMap::new(),
            order: VecDeque::new(),
            capacity: capacity.max(1),
        }
    }

    fn get(&self, key: &RenderCacheKey) -> Option<&CachedSurface> {
        self.entries.get(key)
    }

    fn insert(&mut self, key: RenderCacheKey, value: CachedSurface) {
        if let std::collections::hash_map::Entry::Occupied(mut occupied) =
            self.entries.entry(key.clone())
        {
            occupied.insert(value);
            return;
        }
        while self.entries.len() >= self.capacity {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            self.entries.remove(&oldest);
        }
        self.order.push_back(key.clone());
        self.entries.insert(key, value);
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.entries.len()
    }
}

struct FlyoutPreviewItem {
    id: &'static str,
    title: String,
    spec: FlyoutSpec,
}

struct ContextMenuPreviewItem {
    id: &'static str,
    title: String,
    entries: Vec<MenuEntry>,
}

/// Converts a premultiplied 32-bit BGRA buffer (returned by D2D flyout
/// offscreen rendering) into straight-alpha BGRA for GPUI `RenderImage`.
pub(crate) fn unpremultiply_bgra(
    width: u32,
    height: u32,
    mut bgra: Vec<u8>,
) -> Option<image::RgbaImage> {
    let expected = (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(4)?;
    if bgra.len() < expected {
        return None;
    }
    bgra.truncate(expected);
    for px in bgra.as_chunks_mut::<4>().0 {
        let a = px[3];
        if a > 0 && a < 255 {
            let alpha = u16::from(a);
            px[0] = ((u16::from(px[0]) * 255 + alpha / 2) / alpha).min(255) as u8;
            px[1] = ((u16::from(px[1]) * 255 + alpha / 2) / alpha).min(255) as u8;
            px[2] = ((u16::from(px[2]) * 255 + alpha / 2) / alpha).min(255) as u8;
        }
    }
    image::RgbaImage::from_raw(width, height, bgra)
}

fn matches_filter(filter: &str, parts: &[&str]) -> bool {
    let needle = filter.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return true;
    }
    parts
        .iter()
        .any(|part| part.to_ascii_lowercase().contains(&needle))
}

fn deterministic_flyout_catalog(settings: &DockSettings, is_dark: bool) -> Vec<FlyoutPreviewItem> {
    let preview_settings = widgets::preview_fixtures::preview_studio_settings(settings);
    let mut runtime = crate::widget_cards::preview_runtime(&preview_settings);
    widgets::preview_fixtures::seed_preview_studio_runtime(&mut runtime, &preview_settings);
    let weather_cache = widgets::preview_fixtures::sample_weather_cache(&preview_settings);
    let reminders = widgets::reminders::ReminderBook::default();
    let calendar_spec = widgets::WidgetRuntime::build_calendar_spec_with_now(
        2026,
        12,
        Some((2026, 12, 26)),
        CalendarView::Days,
        &reminders,
        None,
        &preview_settings,
        (2026, 12, 26),
        14,
        35,
        "14:35".to_owned(),
    );
    let drives = [
        opentaskbar_widgets::telemetry::DriveSpace {
            letter: 'C',
            free_gb: 148.5,
            total_gb: 512.0,
        },
        opentaskbar_widgets::telemetry::DriveSpace {
            letter: 'D',
            free_gb: 612.0,
            total_gb: 1000.0,
        },
    ];
    let awake_snapshot = widgets::awake::AwakeSnapshot {
        mood: widgets::awake::CaffeineMood::ActiveTimed,
        remaining_secs: Some(42 * 60),
        preset_minutes: Some(60),
        keep_display: true,
        default_minutes: 60,
    };
    let focus_session = widgets::focus_break::FocusSession {
        running: true,
        remaining_secs: 18 * 60 + 24,
        sessions_completed: 1,
        ..Default::default()
    };
    let power_snapshot = opentaskbar_platform::power_mode::PowerModeSnapshot {
        has_battery: true,
        source: opentaskbar_platform::power_mode::PowerSource::PluggedIn,
        battery_mode: opentaskbar_platform::power_mode::PowerMode::Balanced,
        plugged_in_mode: opentaskbar_platform::power_mode::PowerMode::BestPerformance,
        effective_mode: opentaskbar_platform::power_mode::PowerMode::BestPerformance,
        overlay_supported: true,
        plans: vec![
            opentaskbar_platform::power_mode::PowerPlan {
                id: opentaskbar_platform::power_mode::GUID_PLAN_POWER_SAVER,
                name: "Power saver".to_owned(),
                is_active: false,
            },
            opentaskbar_platform::power_mode::PowerPlan {
                id: opentaskbar_platform::power_mode::GUID_PLAN_BALANCED,
                name: "Balanced".to_owned(),
                is_active: true,
            },
            opentaskbar_platform::power_mode::PowerPlan {
                id: opentaskbar_platform::power_mode::GUID_PLAN_HIGH_PERFORMANCE,
                name: "High performance".to_owned(),
                is_active: false,
            },
        ],
        active_plan: Some(opentaskbar_platform::power_mode::GUID_PLAN_BALANCED),
        available: true,
    };
    let power_session = widgets::power_mode::PowerModeFlyoutSession::default();

    let mut items = vec![
        FlyoutPreviewItem {
            id: "calendar",
            title: loc::t(loc::Key::WidgetClock).to_owned(),
            spec: calendar_spec,
        },
        FlyoutPreviewItem {
            id: "weather",
            title: loc::t(loc::Key::WidgetWeather).to_owned(),
            spec: widgets::WidgetRuntime::weather_spec(&weather_cache, &preview_settings, is_dark),
        },
        FlyoutPreviewItem {
            id: "prayer",
            title: loc::t(loc::Key::WidgetPrayer).to_owned(),
            spec: runtime.prayer_flyout_spec(&preview_settings, is_dark),
        },
        FlyoutPreviewItem {
            id: "twitch",
            title: loc::t(loc::Key::WidgetTwitch).to_owned(),
            spec: runtime.twitch_flyout_with_logins(&preview_settings).0,
        },
        FlyoutPreviewItem {
            id: "kick",
            title: loc::t(loc::Key::WidgetKick).to_owned(),
            spec: runtime
                .kick_flyout_with_logins(&preview_settings, is_dark)
                .0,
        },
        FlyoutPreviewItem {
            id: "analytics-plausible",
            title: "Plausible".to_owned(),
            spec: runtime.build_analytics_spec("dev_plausible", &preview_settings, is_dark),
        },
        FlyoutPreviewItem {
            id: "analytics-datafast",
            title: "DataFast".to_owned(),
            spec: runtime.build_analytics_spec("dev_datafast", &preview_settings, is_dark),
        },
        FlyoutPreviewItem {
            id: "analytics-dub",
            title: "Dub".to_owned(),
            spec: runtime.build_analytics_spec("dev_dub", &preview_settings, is_dark),
        },
        FlyoutPreviewItem {
            id: "stats",
            title: widgets::widget_name("stats"),
            spec: runtime.build_stats_spec(&preview_settings, is_dark),
        },
        FlyoutPreviewItem {
            id: "netspeed",
            title: loc::t(loc::Key::WidgetNetSpeed).to_owned(),
            spec: runtime.build_netspeed_gallery_spec(&preview_settings, is_dark),
        },
        FlyoutPreviewItem {
            id: "brightness",
            title: loc::t(loc::Key::WidgetBrightness).to_owned(),
            spec: runtime.build_brightness_spec(&preview_settings, is_dark, &mut Vec::new()),
        },
        FlyoutPreviewItem {
            id: "storage",
            title: loc::t(loc::Key::WidgetStorage).to_owned(),
            spec: widgets::WidgetRuntime::build_storage_spec(&drives, is_dark),
        },
        FlyoutPreviewItem {
            id: "audio",
            title: loc::t(loc::Key::WidgetAudio).to_owned(),
            spec: runtime.build_audio_mixer_spec_preview(is_dark),
        },
        FlyoutPreviewItem {
            id: "quicksettings",
            title: loc::t(loc::Key::WidgetQuickSettings).to_owned(),
            spec: runtime.quick_settings_preview_spec(&preview_settings, is_dark),
        },
        FlyoutPreviewItem {
            id: "stopwatch",
            title: loc::t(loc::Key::WidgetStopwatch).to_owned(),
            spec: runtime.build_stopwatch_spec(is_dark),
        },
        FlyoutPreviewItem {
            id: "countdown",
            title: loc::t(loc::Key::WidgetCountdown).to_owned(),
            spec: runtime.build_countdown_spec(is_dark),
        },
        FlyoutPreviewItem {
            id: "focus",
            title: loc::t(loc::Key::WidgetFocus).to_owned(),
            spec: widgets::focus_break::build_focus_flyout(&focus_session, is_dark),
        },
        FlyoutPreviewItem {
            id: "awake",
            title: loc::t(loc::Key::WidgetAwake).to_owned(),
            spec: widgets::awake::build_awake_flyout(&awake_snapshot, false, is_dark),
        },
        FlyoutPreviewItem {
            id: "powermode",
            title: loc::t(loc::Key::WidgetPowerMode).to_owned(),
            spec: widgets::power_mode::build_power_mode_flyout(&power_snapshot, &power_session),
        },
        FlyoutPreviewItem {
            id: "screentime",
            title: loc::t(loc::Key::WidgetScreenTime).to_owned(),
            spec: widgets::screen_time::sample_screen_time_flyout_spec(0),
        },
        FlyoutPreviewItem {
            id: "bluetooth-grid",
            title: loc::t(loc::Key::WidgetBluetoothBattery).to_owned(),
            spec: widgets::wireless_battery_flyout::sample_wireless_flyout_grid(4),
        },
        FlyoutPreviewItem {
            id: "bluetooth-detail",
            title: loc::t(loc::Key::WidgetBluetoothBattery).to_owned(),
            spec: widgets::wireless_battery_flyout::sample_wireless_flyout_detail_hover(),
        },
        FlyoutPreviewItem {
            id: "dayprogress",
            title: loc::t(loc::Key::WidgetDayProgress).to_owned(),
            spec: widgets::WidgetRuntime::build_period_progress_spec_at(
                "dayprogress",
                2026,
                12,
                26,
                14,
                35,
                is_dark,
            ),
        },
        FlyoutPreviewItem {
            id: "weekprogress",
            title: loc::t(loc::Key::WidgetWeekProgress).to_owned(),
            spec: widgets::WidgetRuntime::build_period_progress_spec_at(
                "weekprogress",
                2026,
                12,
                26,
                14,
                35,
                is_dark,
            ),
        },
        FlyoutPreviewItem {
            id: "monthprogress",
            title: loc::t(loc::Key::WidgetMonthProgress).to_owned(),
            spec: widgets::WidgetRuntime::build_period_progress_spec_at(
                "monthprogress",
                2026,
                12,
                26,
                14,
                35,
                is_dark,
            ),
        },
        FlyoutPreviewItem {
            id: "yearprogress",
            title: loc::t(loc::Key::WidgetYearProgress).to_owned(),
            spec: widgets::WidgetRuntime::build_period_progress_spec_at(
                "yearprogress",
                2026,
                12,
                26,
                14,
                35,
                is_dark,
            ),
        },
    ];
    for (id, title, spec) in widgets::preview_fixtures::preview_studio_extra_flyouts(
        &runtime,
        &preview_settings,
        is_dark,
    ) {
        items.push(FlyoutPreviewItem { id, title, spec });
    }
    items
}

fn context_menu_catalog() -> Vec<ContextMenuPreviewItem> {
    vec![
        ContextMenuPreviewItem {
            id: "dock",
            title: loc::t("Dock").to_owned(),
            entries: vec![
                MenuEntry::submenu(
                    MenuIcon::Profile,
                    loc::t("Profiles"),
                    vec![
                        MenuEntry::with_shortcut(1, MenuIcon::Profile, "Default", loc::t("Active")),
                        MenuEntry::item(2, MenuIcon::Profile, loc::t("WidgetPresetWork")),
                    ],
                ),
                MenuEntry::submenu(
                    MenuIcon::Folder,
                    loc::t("FolderStacks"),
                    vec![MenuEntry::item(3, MenuIcon::Folder, loc::t("Downloads"))],
                ),
                MenuEntry::item(4, MenuIcon::Focus, loc::t("FocusMode")),
                MenuEntry::item(5, MenuIcon::EditDock, loc::t("DockEditEnter")),
                MenuEntry::item(6, MenuIcon::Settings, loc::t("Settings")),
                MenuEntry::Separator,
                MenuEntry::with_shortcut(
                    7,
                    MenuIcon::Settings,
                    loc::t("QuickSettingsPanel"),
                    "Win+A",
                ),
                MenuEntry::with_shortcut(8, MenuIcon::Bell, loc::t("NotificationCenter"), "Win+N"),
                MenuEntry::item(9, MenuIcon::Tray, loc::t("WindowsTray")),
                MenuEntry::Separator,
                MenuEntry::with_shortcut(
                    10,
                    MenuIcon::Activity,
                    loc::t("TaskManager"),
                    "Ctrl+Shift+Esc",
                ),
                MenuEntry::with_shortcut(11, MenuIcon::Monitor, loc::t("ShowDesktop"), "Win+D"),
                MenuEntry::item(12, MenuIcon::Refresh, loc::t("RestoreWindowsTaskbar")),
                MenuEntry::Separator,
                MenuEntry::destructive(13, MenuIcon::Power, loc::t("Exit")),
            ],
        },
        ContextMenuPreviewItem {
            id: "start",
            title: "Start".to_owned(),
            entries: vec![
                MenuEntry::with_shortcut(
                    1,
                    MenuIcon::Activity,
                    loc::t("TaskManager"),
                    "Ctrl+Shift+Esc",
                ),
                MenuEntry::item(2, MenuIcon::Terminal, loc::t("OpenTerminal")),
                MenuEntry::item(3, MenuIcon::Shield, loc::t("OpenTerminalAdmin")),
                MenuEntry::Separator,
                MenuEntry::item(4, MenuIcon::Folder, loc::t("OpenFileExplorer")),
                MenuEntry::with_shortcut(
                    5,
                    MenuIcon::Search,
                    loc::t(loc::Key::SearchApps),
                    "Win+S",
                ),
                MenuEntry::item(6, MenuIcon::Settings, loc::t("Settings")),
                MenuEntry::Separator,
                MenuEntry::submenu(
                    MenuIcon::Power,
                    loc::t("WidgetPowerMode"),
                    vec![
                        MenuEntry::item(7, MenuIcon::Focus, loc::t("SleepComputer")),
                        MenuEntry::item(8, MenuIcon::Refresh, loc::t("RestartComputer")),
                        MenuEntry::destructive(9, MenuIcon::Power, loc::t("ShutDownComputer")),
                    ],
                ),
            ],
        },
        ContextMenuPreviewItem {
            id: "app",
            title: "Application".to_owned(),
            entries: vec![
                MenuEntry::item(1, MenuIcon::Play, loc::t("Open")),
                MenuEntry::item(2, MenuIcon::Plus, loc::t("NewInstance")),
                MenuEntry::Separator,
                MenuEntry::item(3, MenuIcon::Pin, loc::t("Unpin")),
                MenuEntry::item(4, MenuIcon::Group, loc::t("AppGroupEditGroup")),
                MenuEntry::Separator,
                MenuEntry::destructive(5, MenuIcon::Close, loc::t("Close")),
            ],
        },
        ContextMenuPreviewItem {
            id: "widget",
            title: loc::t("SurfaceWidget").to_owned(),
            entries: vec![
                MenuEntry::item(1, MenuIcon::Refresh, loc::t("AiUsageRefresh")),
                MenuEntry::item(2, MenuIcon::Settings, loc::t("Settings")),
                MenuEntry::Separator,
                MenuEntry::destructive(3, MenuIcon::Trash, loc::t("RemoveWidget")),
            ],
        },
        ContextMenuPreviewItem {
            id: "tray",
            title: loc::t("WindowsTray").to_owned(),
            entries: vec![
                MenuEntry::item(1, MenuIcon::Monitor, loc::t("SectionDisplays")),
                MenuEntry::item(2, MenuIcon::Bell, loc::t("NotificationCenter")),
                MenuEntry::Separator,
                MenuEntry::item(3, MenuIcon::Settings, loc::t("Settings")),
            ],
        },
        ContextMenuPreviewItem {
            id: "stack",
            title: loc::t("FolderStacks").to_owned(),
            entries: vec![
                MenuEntry::item(1, MenuIcon::Folder, loc::t("OpenFolder")),
                MenuEntry::item(2, MenuIcon::Refresh, loc::t("AiUsageRefresh")),
                MenuEntry::Separator,
                MenuEntry::destructive(3, MenuIcon::Trash, loc::t("RemoveStack")),
            ],
        },
    ]
}

struct DualWidgetSamples {
    locale: String,
    battery_state: opentaskbar_widgets_ui::BatteryPreviewState,
    dark: Vec<crate::AppearanceSample>,
    light: Vec<crate::AppearanceSample>,
}

struct WidgetGroup {
    widget: String,
    category: WidgetCategory,
    sample_indices: Vec<usize>,
}

fn group_widget_samples(samples: &[crate::AppearanceSample]) -> Vec<WidgetGroup> {
    let mut groups: Vec<WidgetGroup> = Vec::new();
    let mut index_by_id: HashMap<String, usize> = HashMap::new();
    for (idx, sample) in samples.iter().enumerate() {
        if let Some(&group_idx) = index_by_id.get(&sample.widget) {
            groups[group_idx].sample_indices.push(idx);
        } else {
            let group_idx = groups.len();
            index_by_id.insert(sample.widget.clone(), group_idx);
            groups.push(WidgetGroup {
                widget: sample.widget.clone(),
                category: WidgetCategory::for_widget(&sample.widget),
                sample_indices: vec![idx],
            });
        }
    }
    groups
}

const WIDE_VARIANT_THRESHOLD_W: f32 = 160.0;

/// Uses a 2-column thumbnail grid for wide chips (for example `AI OpenCode`
/// and multi-device `Bluetooth Battery`) so each Dark/Light stage stays legible.
fn variant_columns_for_width(max_live_width: f32) -> usize {
    if max_live_width > WIDE_VARIANT_THRESHOLD_W {
        2
    } else {
        4
    }
}

fn estimate_widget_card_height(variant_count: usize, cols: usize) -> f32 {
    let cols = cols.max(1);
    let variant_rows = variant_count.max(1).div_ceil(cols) as f32;
    let chrome_rows = CHROME_OPTIONS.len().div_ceil(cols) as f32;
    let variants_h = 18.0 + variant_rows * 68.0 + (variant_rows - 1.0).max(0.0) * 8.0;
    let header_h = 22.0;
    let chrome_h = 28.0 + chrome_rows * 70.0 + (chrome_rows - 1.0).max(0.0) * 8.0;
    let scales_h = 28.0 + (48.0 + 68.0 + 88.0) + 12.0;
    let chrome_padding_and_gaps = 28.0 + 3.0 * 10.0 + 18.0;
    header_h + variants_h + chrome_h + scales_h + chrome_padding_and_gaps
}

struct FlyoutGroup {
    id: String,
    title: String,
    items: Vec<(usize, String)>,
}

fn flyout_group_meta(item: &FlyoutPreviewItem) -> (&str, String, String) {
    match item.id {
        "analytics-plausible" => ("analytics", "Analytics".to_owned(), "Plausible".to_owned()),
        "analytics-datafast" => ("analytics", "Analytics".to_owned(), "DataFast".to_owned()),
        "analytics-dub" => ("analytics", "Analytics".to_owned(), "Dub".to_owned()),
        "bluetooth-grid" => (
            "wireless-battery",
            loc::t(loc::Key::WidgetBluetoothBattery).to_owned(),
            "Grid".to_owned(),
        ),
        "bluetooth-detail" => (
            "wireless-battery",
            loc::t(loc::Key::WidgetBluetoothBattery).to_owned(),
            "Detail".to_owned(),
        ),
        "dayprogress" => (
            "period-progress",
            "Period Progress".to_owned(),
            loc::t(loc::Key::WidgetDayProgress).to_owned(),
        ),
        "weekprogress" => (
            "period-progress",
            "Period Progress".to_owned(),
            loc::t(loc::Key::WidgetWeekProgress).to_owned(),
        ),
        "monthprogress" => (
            "period-progress",
            "Period Progress".to_owned(),
            loc::t(loc::Key::WidgetMonthProgress).to_owned(),
        ),
        "yearprogress" => (
            "period-progress",
            "Period Progress".to_owned(),
            loc::t(loc::Key::WidgetYearProgress).to_owned(),
        ),
        _ => (item.id, item.title.clone(), item.title.clone()),
    }
}

fn group_flyout_items(items: &[FlyoutPreviewItem]) -> Vec<FlyoutGroup> {
    let mut groups: Vec<FlyoutGroup> = Vec::new();
    let mut index_by_id: HashMap<String, usize> = HashMap::new();
    for (idx, item) in items.iter().enumerate() {
        let (group_id, group_title, variant_label) = flyout_group_meta(item);
        if let Some(&group_idx) = index_by_id.get(group_id) {
            groups[group_idx].items.push((idx, variant_label));
        } else {
            let group_idx = groups.len();
            index_by_id.insert(group_id.to_owned(), group_idx);
            groups.push(FlyoutGroup {
                id: group_id.to_owned(),
                title: group_title,
                items: vec![(idx, variant_label)],
            });
        }
    }
    groups
}

struct DualFlyoutCatalog {
    locale: String,
    dark: Vec<FlyoutPreviewItem>,
    light: Vec<FlyoutPreviewItem>,
}

struct PreviewStudioView {
    tab: PreviewTab,
    settings: DockSettings,
    shell_is_dark: bool,
    scale: f32,
    locale: String,
    interaction: PreviewStateKind,
    selected_category: Option<WidgetCategory>,
    selected_looks: HashMap<String, usize>,
    selected_flyout_variants: HashMap<String, usize>,
    filter: String,
    filter_focus: FocusHandle,
    scale_focus: FocusHandle,
    state_focus: FocusHandle,
    scroll: ScrollHandle,
    cache: SurfaceCache,
    widget_samples_cache: Option<DualWidgetSamples>,
    flyout_catalog_cache: Option<DualFlyoutCatalog>,
    menu_catalog_cache: Option<(String, Vec<ContextMenuPreviewItem>)>,
    tab_counts_cache: Option<(String, String, [usize; PreviewTab::ALL.len()])>,
    raster_scheduled: bool,
    scroll_sync_scheduled: bool,
    last_rendered_scroll_y: f32,
    status: String,
    hovered_menu_row: Option<(&'static str, usize)>,
    hovered_widget_card: Option<String>,
    pressed_widget_card: Option<String>,
    live_island_active: Option<String>,
    preview_island_style: opentaskbar_core::settings::DynamicIslandStyle,
    preview_battery_state: opentaskbar_widgets_ui::BatteryPreviewState,
}

impl PreviewStudioView {
    fn new(settings: DockSettings, options: PreviewStudioOptions, cx: &mut Context<Self>) -> Self {
        let shell_is_dark = match options
            .theme
            .as_deref()
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("light") => false,
            Some("dark") => true,
            _ => match settings.theme {
                AppTheme::Light => false,
                AppTheme::Dark | AppTheme::System | AppTheme::Unknown => true,
            },
        };
        let locale = options
            .locale
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| loc::language().to_owned());
        loc::init(Some(&locale));
        let scale = options
            .scale
            .filter(|value| value.is_finite() && (0.5..=4.0).contains(value))
            .unwrap_or(1.0);
        let tab = PreviewTab::from_cli(options.surface.as_deref());
        let filter = options.filter.unwrap_or_default();
        let initial_theme = UiTheme::new(shell_is_dark);
        crate::plainui_theme::sync_global_theme(&initial_theme, shell_is_dark);
        Self {
            tab,
            settings,
            shell_is_dark,
            scale,
            locale,
            interaction: PreviewStateKind::Idle,
            selected_category: None,
            selected_looks: HashMap::new(),
            selected_flyout_variants: HashMap::new(),
            filter,
            filter_focus: cx.focus_handle(),
            scale_focus: cx.focus_handle(),
            state_focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            cache: SurfaceCache::new(MAX_CACHE_ENTRIES),
            widget_samples_cache: None,
            flyout_catalog_cache: None,
            menu_catalog_cache: None,
            tab_counts_cache: None,
            raster_scheduled: false,
            scroll_sync_scheduled: false,
            last_rendered_scroll_y: 0.0,
            status: String::new(),
            hovered_menu_row: None,
            hovered_widget_card: None,
            pressed_widget_card: None,
            live_island_active: None,
            preview_island_style: opentaskbar_core::settings::DynamicIslandStyle::Attached,
            preview_battery_state: opentaskbar_widgets_ui::BatteryPreviewState::Normal75,
        }
    }

    fn ensure_widget_samples(&mut self) {
        let stale = !matches!(
            &self.widget_samples_cache,
            Some(cached)
                if cached.locale == self.locale
                    && cached.battery_state == self.preview_battery_state
        );
        if stale {
            let dark = crate::appearance_samples_with_battery(
                &self.settings,
                true,
                self.preview_battery_state,
            );
            let light = crate::appearance_samples_with_battery(
                &self.settings,
                false,
                self.preview_battery_state,
            );
            self.widget_samples_cache = Some(DualWidgetSamples {
                locale: self.locale.clone(),
                battery_state: self.preview_battery_state,
                dark,
                light,
            });
        }
    }

    fn ensure_flyout_catalog(&mut self) {
        let stale = !matches!(
            &self.flyout_catalog_cache,
            Some(cached) if cached.locale == self.locale
        );
        if stale {
            let dark = deterministic_flyout_catalog(&self.settings, true);
            let light = deterministic_flyout_catalog(&self.settings, false);
            self.flyout_catalog_cache = Some(DualFlyoutCatalog {
                locale: self.locale.clone(),
                dark,
                light,
            });
        }
    }

    fn ensure_menu_catalog(&mut self) {
        let stale = !matches!(
            &self.menu_catalog_cache,
            Some((loc_code, _)) if *loc_code == self.locale
        );
        if stale {
            let menus = context_menu_catalog();
            self.menu_catalog_cache = Some((self.locale.clone(), menus));
        }
    }

    fn schedule_next_raster(&mut self, cx: &mut Context<Self>) {
        if self.raster_scheduled {
            return;
        }
        self.raster_scheduled = true;
        let owner = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(16))
                .await;
            let _ = owner.update(cx, |this, cx| {
                this.raster_scheduled = false;
                cx.notify();
            });
        })
        .detach();
    }

    fn schedule_scroll_sync(&mut self, cx: &mut Context<Self>) {
        if self.scroll_sync_scheduled {
            return;
        }
        self.scroll_sync_scheduled = true;
        let owner = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(16))
                .await;
            let _ = owner.update(cx, |this, cx| {
                this.scroll_sync_scheduled = false;
                let current_y = (-f32::from(this.scroll.offset().y)).max(0.0);
                if (current_y - this.last_rendered_scroll_y).abs() >= SCROLL_SYNC_DELTA_PX {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn set_scale(&mut self, scale: f32, cx: &mut Context<Self>) {
        if (self.scale - scale).abs() > f32::EPSILON {
            self.scale = scale;
            cx.notify();
        }
    }

    fn set_locale(&mut self, locale: &str, cx: &mut Context<Self>) {
        if self.locale != locale {
            locale.clone_into(&mut self.locale);
            loc::init(Some(locale));
            cx.notify();
        }
    }

    fn set_interaction(&mut self, interaction: PreviewStateKind, cx: &mut Context<Self>) {
        if self.interaction != interaction {
            self.interaction = interaction;
            cx.notify();
        }
    }

    fn set_category(&mut self, category: Option<WidgetCategory>, cx: &mut Context<Self>) {
        if self.selected_category != category {
            self.selected_category = category;
            self.scroll.set_offset(gpui::point(px(0.0), px(0.0)));
            cx.notify();
        }
    }

    fn widget_matches_filter(&self, sample: &crate::AppearanceSample) -> bool {
        let look_title = loc::t(sample.look);
        let display_title = format_display_label(&sample.widget);
        let category_label = WidgetCategory::for_widget(&sample.widget).label();
        let descriptor = widgets::registry::widget_descriptor(&sample.widget);
        let english_name = descriptor.as_ref().map_or("", |d| d.name.as_ref());
        // Never match against raw internal localization keys like `ClockAppearanceOriginal`,
        // which are shared across unrelated widgets and pollute searches such as `"clock"`.
        matches_filter(
            &self.filter,
            &[
                &sample.widget,
                &display_title,
                english_name,
                look_title,
                category_label,
            ],
        )
    }

    fn tab_counts(&mut self) -> [usize; PreviewTab::ALL.len()] {
        if let Some((loc_code, filter_text, counts)) = &self.tab_counts_cache
            && *loc_code == self.locale
            && *filter_text == self.filter
        {
            return *counts;
        }
        let mut counts = [0_usize; PreviewTab::ALL.len()];
        for (idx, tab) in PreviewTab::ALL.into_iter().enumerate() {
            counts[idx] = self.compute_tab_count(tab);
        }
        self.tab_counts_cache = Some((self.locale.clone(), self.filter.clone(), counts));
        counts
    }

    fn compute_tab_count(&mut self, tab: PreviewTab) -> usize {
        match tab {
            PreviewTab::Widgets => {
                self.ensure_widget_samples();
                let Some(samples) = self.widget_samples_cache.as_ref() else {
                    return 0;
                };
                group_widget_samples(&samples.dark)
                    .into_iter()
                    .filter(|group| {
                        group
                            .sample_indices
                            .iter()
                            .any(|&idx| self.widget_matches_filter(&samples.dark[idx]))
                    })
                    .count()
            }
            PreviewTab::Flyouts => {
                self.ensure_flyout_catalog();
                let Some(cached) = self.flyout_catalog_cache.as_ref() else {
                    return 0;
                };
                group_flyout_items(&cached.dark)
                    .into_iter()
                    .filter(|group| {
                        matches_filter(&self.filter, &[&group.id, &group.title])
                            || group.items.iter().any(|(idx, variant_label)| {
                                let item = &cached.dark[*idx];
                                matches_filter(&self.filter, &[item.id, &item.title, variant_label])
                            })
                    })
                    .count()
            }
            PreviewTab::DynamicIsland => island_preview_ids()
                .into_iter()
                .filter(|id| {
                    let display = format_display_label(id);
                    matches_filter(&self.filter, &[id, &display])
                })
                .count(),
            PreviewTab::Settings => SettingsPage::TOP
                .into_iter()
                .chain(SettingsPage::BOTTOM)
                .filter(|page| matches_filter(&self.filter, &[&page.title(), &page.description()]))
                .count(),
            PreviewTab::ContextMenus => {
                self.ensure_menu_catalog();
                self.menu_catalog_cache.as_ref().map_or(0, |(_, menus)| {
                    menus
                        .iter()
                        .filter(|menu| matches_filter(&self.filter, &[menu.id, &menu.title]))
                        .count()
                })
            }
        }
    }

    fn handle_filter_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let mut changed = false;
        if key.eq_ignore_ascii_case("backspace") {
            changed = self.filter.pop().is_some();
        } else if key.eq_ignore_ascii_case("escape") {
            if !self.filter.is_empty() {
                self.filter.clear();
                changed = true;
            }
        } else if !event.keystroke.modifiers.control
            && !event.keystroke.modifiers.alt
            && let Some(ch) = event.keystroke.key_char.as_deref()
            && !ch.chars().any(char::is_control)
        {
            self.filter.push_str(ch);
            changed = true;
        }
        if changed {
            cx.notify();
        }
    }

    fn open_isolated_settings(&mut self, page: SettingsPage, cx: &mut Context<Self>) {
        let mut settings = self.settings.clone();
        settings.theme = if self.shell_is_dark {
            AppTheme::Dark
        } else {
            AppTheme::Light
        };
        settings.language.clone_from(&self.locale);
        let display_bounds: Vec<Bounds<gpui::Pixels>> =
            cx.displays().into_iter().map(|d| d.bounds()).collect();
        let primary_bounds = cx.primary_display().map(|d| d.bounds());
        let work = crate::window_chrome::active_work_area(&display_bounds, primary_bounds);
        let win_size = fit_settings_size(work.map(|w| w.size));
        let bounds = match work {
            Some(work) => Bounds::centered_at(work.center(), win_size),
            None => Bounds::centered(None, win_size, cx),
        };
        let window_options =
            crate::settings_window_options(Some(WindowBounds::Windowed(bounds)), false);
        let opened = cx.open_window(window_options, move |window, cx| {
            let view = cx.new(|cx| {
                SettingsView::new_isolated_preview(settings.clone(), page, win_size, window, cx)
            });
            let weak_view = view.downgrade();
            window.on_window_should_close(cx, move |window, cx| {
                let handle = gpui::Window::window_handle(window);
                let hwnd = SettingsView::window_hwnd(window) as isize;
                weak_view
                    .update(cx, |view, cx| view.request_window_close(handle, hwnd, cx))
                    .unwrap_or(true)
            });
            view
        });
        let owner = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let result = opened.await;
            let _ = owner.update(cx, |this, cx| {
                match result {
                    Ok(_) => this.status.clear(),
                    Err(error) => {
                        this.status = format!("Failed: {error}");
                        opentaskbar_core::log::error(format!(
                            "PreviewStudio: failed to open isolated settings window: {error}"
                        ));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn cache_key(&self, id: &str, variant: &str, is_dark: bool, interaction: u8) -> RenderCacheKey {
        self.cache_key_with(
            id,
            variant,
            is_dark,
            self.scale,
            ChipChrome::Card,
            interaction,
        )
    }

    fn cache_key_with(
        &self,
        id: &str,
        variant: &str,
        is_dark: bool,
        scale: f32,
        chrome: ChipChrome,
        interaction: u8,
    ) -> RenderCacheKey {
        let variant = if id == "battery" {
            format!("{variant}@{}", self.preview_battery_state.short_label())
        } else {
            variant.to_owned()
        };
        RenderCacheKey {
            surface: self.tab,
            id: id.to_owned(),
            variant,
            is_dark,
            scale_bits: scale.to_bits(),
            locale: self.locale.clone(),
            chrome: chrome_index(chrome) as u8,
            interaction,
        }
    }

    fn open_live_flyout(&mut self, id: &'static str, is_dark: bool, cx: &mut Context<Self>) {
        let settings = self.settings.clone();
        let Some(item) = deterministic_flyout_catalog(&settings, is_dark)
            .into_iter()
            .find(|item| item.id == id)
        else {
            return;
        };
        let border = BorderStyle::from_widget_settings(is_dark, &settings);
        let options = FlyoutOptions::default().with_edge(FlyoutEdge::Bottom);
        let (anchor_x, anchor_y) = active_monitor_anchor();
        let spawned = std::thread::Builder::new()
            .name("otb-preview-flyout".to_owned())
            .spawn(move || {
                let _ = show_flyout_interactive_with_options(
                    item.id, 0, is_dark, anchor_x, anchor_y, item.spec, None, border, options,
                );
            });
        match spawned {
            Ok(_) => self.status.clear(),
            Err(error) => {
                self.status = format!("Failed: {error}");
                opentaskbar_core::log::error(format!(
                    "PreviewStudio: failed to spawn live flyout thread: {error}"
                ));
            }
        }
        cx.notify();
    }

    fn open_live_menu(&mut self, id: &'static str, is_dark: bool, cx: &mut Context<Self>) {
        let settings = self.settings.clone();
        let Some(menu) = context_menu_catalog()
            .into_iter()
            .find(|item| item.id == id)
        else {
            return;
        };
        let border = BorderStyle::from_menu_settings(is_dark, &settings);
        let spawned = std::thread::Builder::new()
            .name("otb-preview-menu".to_owned())
            .spawn(move || {
                let _ = show_popup_menu_with_anchor(0, is_dark, &menu.entries, border, None);
            });
        match spawned {
            Ok(_) => self.status.clear(),
            Err(error) => {
                self.status = format!("Failed: {error}");
                opentaskbar_core::log::error(format!(
                    "PreviewStudio: failed to spawn live menu thread: {error}"
                ));
            }
        }
        cx.notify();
    }

    fn open_live_island(&mut self, id: &'static str, is_dark: bool, cx: &mut Context<Self>) {
        let Some(renderer) = crate::preview_studio_renderer() else {
            loc::t("PreviewUnavailable").clone_into(&mut self.status);
            cx.notify();
            return;
        };
        let mut isolated = self.settings.clone();
        isolated.set_dynamic_island_style(self.preview_island_style);
        match renderer.open_live_island(id, &isolated, is_dark) {
            Ok(()) => {
                self.live_island_active = Some(id.to_owned());
                self.status.clear();
            }
            Err(error) => {
                self.status = format!("Failed: {error}");
                opentaskbar_core::log::error(format!(
                    "PreviewStudio: failed to open live island: {error}"
                ));
            }
        }
        cx.notify();
    }

    fn close_live_island(&mut self, cx: &mut Context<Self>) {
        if let Some(renderer) = crate::preview_studio_renderer() {
            renderer.close_live_island();
        }
        self.live_island_active = None;
        self.status.clear();
        cx.notify();
    }

    #[allow(clippy::too_many_arguments)]
    fn render_widget_stage_image(
        cache: &mut SurfaceCache,
        renderer: Option<&std::sync::Arc<dyn crate::ChipPreviewRenderer>>,
        key: RenderCacheKey,
        chip: &crate::widget_cards::ChipSample,
        scale: f32,
        is_dark: bool,
        interaction: PreviewStateKind,
        border_color: Option<opentaskbar_design::Rgb>,
        border_thickness: f32,
        chrome: ChipChrome,
        max_w: f32,
        max_h: f32,
        raster_remaining: &mut usize,
        needs_more: &mut bool,
        theme: &UiTheme,
    ) -> AnyElement {
        if let Some(existing) = cache.get(&key) {
            return surface_image_element(existing, max_w, max_h, theme);
        }
        if *raster_remaining == 0 {
            *needs_more = true;
            return loading_surface_element(
                (chip.width * scale).clamp(56.0, max_w),
                (chip.height * scale).clamp(24.0, max_h),
                is_dark,
            );
        }
        *raster_remaining -= 1;
        let rendered = renderer.and_then(|r| {
            r.paint_widget_chip_with_state(
                &chip.spec,
                &chip.data,
                chip.width,
                chip.height,
                scale,
                is_dark,
                interaction.to_interaction(),
                border_color,
                border_thickness,
                chrome,
            )
            .ok()
            .map(|pixels| {
                let width = pixels.width() as f32;
                let height = pixels.height() as f32;
                (
                    width,
                    height,
                    Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])),
                )
            })
        });
        let entry = match rendered {
            Some((width, height, image)) => CachedSurface {
                width,
                height,
                image: Some(image),
            },
            None => CachedSurface {
                width: chip.width * scale,
                height: chip.height * scale,
                image: None,
            },
        };
        cache.insert(key.clone(), entry);
        match cache.get(&key) {
            Some(surface) => surface_image_element(surface, max_w, max_h, theme),
            None => loading_surface_element(
                (chip.width * scale).clamp(56.0, max_w),
                (chip.height * scale).clamp(24.0, max_h),
                is_dark,
            ),
        }
    }

    fn render_widgets_tab(
        &mut self,
        theme: &UiTheme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.ensure_widget_samples();
        let border_color = self
            .settings
            .widget_border_color
            .as_deref()
            .and_then(opentaskbar_design::parse_hex_rgb);
        let border_thickness = self.settings.widget_border_thickness.clamp(0.0, 8.0) as f32;
        let renderer = crate::chip_preview_renderer();
        let mut raster_remaining = WIDGET_FRAME_RASTER_BUDGET;
        let mut needs_more = false;
        let mut category_counts = [0_usize; WidgetCategory::ALL.len()];
        let mut grouped_widgets: Vec<Vec<WidgetGroup>> =
            (0..WidgetCategory::ALL.len()).map(|_| Vec::new()).collect();
        let mut total_matching = 0_usize;

        let scroll_top = (-f32::from(self.scroll.offset().y)).max(0.0);
        self.last_rendered_scroll_y = scroll_top;
        let measured_h = f32::from(self.scroll.bounds().size.height);
        let viewport_h = if measured_h > 1.0 {
            measured_h
        } else {
            (f32::from(window.viewport_size().height) - 120.0).max(480.0)
        };
        let view_top = (scroll_top - WIDGET_OVERSCAN_PX).max(0.0);
        let view_bottom = scroll_top + viewport_h + WIDGET_OVERSCAN_PX;

        let samples_bundle = self.widget_samples_cache.take();
        let mut sections = Vec::new();
        if let Some(ref bundle) = samples_bundle {
            for group in group_widget_samples(&bundle.dark) {
                let matches = group
                    .sample_indices
                    .iter()
                    .any(|&idx| self.widget_matches_filter(&bundle.dark[idx]));
                if !matches {
                    continue;
                }
                let cat_idx = WidgetCategory::ALL
                    .iter()
                    .position(|c| *c == group.category)
                    .unwrap_or(WidgetCategory::ALL.len() - 1);
                category_counts[cat_idx] += 1;
                total_matching += 1;
                if self
                    .selected_category
                    .is_some_and(|sel| sel != group.category)
                {
                    continue;
                }
                grouped_widgets[cat_idx].push(group);
            }

            let mut y_cursor = WIDGET_TOP_EST_H;
            for (cat_idx, category) in WidgetCategory::ALL.into_iter().enumerate() {
                let groups = &grouped_widgets[cat_idx];
                if groups.is_empty() {
                    continue;
                }
                let section_count = groups.len();
                let mut cards = Vec::new();
                y_cursor += WIDGET_SECTION_HEADER_H + 12.0;
                for group in groups {
                    let max_live_width = group
                        .sample_indices
                        .iter()
                        .map(|&idx| bundle.dark[idx].live.width)
                        .fold(0.0_f32, f32::max);
                    let variant_cols = variant_columns_for_width(max_live_width);
                    let tile_max_w = if variant_cols == 2 { 248.0 } else { 118.0 };
                    let tile_max_h = if variant_cols == 2 { 46.0 } else { 40.0 };
                    let fx_max_h = if variant_cols == 2 { 46.0 } else { 44.0 };
                    let card_h =
                        estimate_widget_card_height(group.sample_indices.len(), variant_cols);
                    let card_top = y_cursor;
                    let visible = row_is_visible(card_top, card_h, view_top, view_bottom);
                    if visible {
                        let widget_id = group.widget.clone();
                        let display_title = format_display_label(&widget_id);
                        let variant_count = group.sample_indices.len();
                        let selected_pos = self
                            .selected_looks
                            .get(&widget_id)
                            .copied()
                            .unwrap_or(0)
                            .min(variant_count.saturating_sub(1));
                        let selected_sample_idx = group.sample_indices[selected_pos];
                        let selected_dark = &bundle.dark[selected_sample_idx];
                        let Some(selected_light) = bundle.light.get(selected_sample_idx) else {
                            y_cursor += card_h + WIDGET_CARD_GAP;
                            continue;
                        };
                        let selected_look_title = loc::t(selected_dark.look);

                        // 1. Variants strip (adaptive 2 or 4 columns at 1.0x Card)
                        let mut variant_rows = Vec::new();
                        for (row_idx, chunk) in
                            group.sample_indices.chunks(variant_cols).enumerate()
                        {
                            let mut row_items = Vec::new();
                            for (offset, &sample_idx) in chunk.iter().enumerate() {
                                let pos = row_idx * variant_cols + offset;
                                let dark_sample = &bundle.dark[sample_idx];
                                let Some(light_sample) = bundle.light.get(sample_idx) else {
                                    continue;
                                };
                                let look_title = loc::t(dark_sample.look);
                                let tile_token = format!("{widget_id}:{}", dark_sample.look);
                                let is_selected = pos == selected_pos;
                                let is_pressed = self.pressed_widget_card.as_deref()
                                    == Some(tile_token.as_str());
                                let is_hovered = self.hovered_widget_card.as_deref()
                                    == Some(tile_token.as_str());
                                let tile_interaction = if is_pressed {
                                    PreviewStateKind::Pressed
                                } else if is_hovered {
                                    PreviewStateKind::Hovered
                                } else {
                                    self.interaction
                                };
                                let dark_key = self.cache_key_with(
                                    &dark_sample.widget,
                                    dark_sample.look,
                                    true,
                                    1.0,
                                    ChipChrome::Card,
                                    tile_interaction as u8,
                                );
                                let light_key = self.cache_key_with(
                                    &light_sample.widget,
                                    light_sample.look,
                                    false,
                                    1.0,
                                    ChipChrome::Card,
                                    tile_interaction as u8,
                                );
                                let dark_el = Self::render_widget_stage_image(
                                    &mut self.cache,
                                    renderer.as_ref(),
                                    dark_key,
                                    &dark_sample.live,
                                    1.0,
                                    true,
                                    tile_interaction,
                                    border_color,
                                    border_thickness,
                                    ChipChrome::Card,
                                    tile_max_w,
                                    tile_max_h,
                                    &mut raster_remaining,
                                    &mut needs_more,
                                    theme,
                                );
                                let light_el = Self::render_widget_stage_image(
                                    &mut self.cache,
                                    renderer.as_ref(),
                                    light_key,
                                    &light_sample.live,
                                    1.0,
                                    false,
                                    tile_interaction,
                                    border_color,
                                    border_thickness,
                                    ChipChrome::Card,
                                    tile_max_w,
                                    tile_max_h,
                                    &mut raster_remaining,
                                    &mut needs_more,
                                    theme,
                                );
                                let hover_token = tile_token.clone();
                                let press_token = tile_token.clone();
                                let release_token = tile_token.clone();
                                let select_widget_id = widget_id.clone();

                                row_items.push(
                                    div()
                                        .id(SharedString::from(format!("variant-{tile_token}")))
                                        .flex_1()
                                        .min_w_0()
                                        .cursor_pointer()
                                        .flex()
                                        .flex_col()
                                        .gap(px(4.0))
                                        .on_hover(cx.listener(
                                            move |this, hovered: &bool, _, cx| {
                                                if *hovered {
                                                    this.hovered_widget_card =
                                                        Some(hover_token.clone());
                                                } else {
                                                    if this.hovered_widget_card.as_deref()
                                                        == Some(hover_token.as_str())
                                                    {
                                                        this.hovered_widget_card = None;
                                                    }
                                                    if this.pressed_widget_card.as_deref()
                                                        == Some(hover_token.as_str())
                                                    {
                                                        this.pressed_widget_card = None;
                                                    }
                                                }
                                                cx.notify();
                                            },
                                        ))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _, _, cx| {
                                                this.pressed_widget_card =
                                                    Some(press_token.clone());
                                                this.selected_looks
                                                    .insert(select_widget_id.clone(), pos);
                                                cx.notify();
                                            }),
                                        )
                                        .on_mouse_up(
                                            MouseButton::Left,
                                            cx.listener(move |this, _, _, cx| {
                                                if this.pressed_widget_card.as_deref()
                                                    == Some(release_token.as_str())
                                                {
                                                    this.pressed_widget_card = None;
                                                    cx.notify();
                                                }
                                            }),
                                        )
                                        .child(compact_stage_pair(
                                            dark_el,
                                            light_el,
                                            VARIANT_TILE_STAGE_H,
                                        ))
                                        .child(
                                            div()
                                                .pb(px(3.0))
                                                .border_b_2()
                                                .border_color(rgba(if is_selected {
                                                    theme.accent
                                                } else {
                                                    0x0000_0000
                                                }))
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(6.0))
                                                .child(
                                                    div()
                                                        .truncate()
                                                        .text_size(px(11.0))
                                                        .font_weight(if is_selected {
                                                            gpui::FontWeight::MEDIUM
                                                        } else {
                                                            gpui::FontWeight::NORMAL
                                                        })
                                                        .text_color(rgba(
                                                            if is_selected
                                                                || is_hovered
                                                                || is_pressed
                                                            {
                                                                theme.text_primary
                                                            } else {
                                                                theme.text_secondary
                                                            },
                                                        ))
                                                        .child(look_title),
                                                )
                                                .when(is_hovered || is_pressed, |row| {
                                                    row.child(
                                                        div()
                                                            .text_size(px(10.0))
                                                            .text_color(rgba(theme.accent))
                                                            .child(tile_interaction.label()),
                                                    )
                                                }),
                                        )
                                        .into_any_element(),
                                );
                            }
                            while row_items.len() < variant_cols {
                                row_items.push(div().flex_1().min_w_0().into_any_element());
                            }
                            variant_rows.push(
                                div()
                                    .flex()
                                    .items_start()
                                    .gap(px(8.0))
                                    .children(row_items)
                                    .into_any_element(),
                            );
                        }

                        // 2. Effects / chromes strip (adaptive 2x2 or 4-column row flush with variants)
                        let mut chrome_rows = Vec::new();
                        for chunk in CHROME_OPTIONS.chunks(variant_cols) {
                            let mut chrome_items = Vec::new();
                            for &chrome in chunk {
                                let dark_key = self.cache_key_with(
                                    &selected_dark.widget,
                                    selected_dark.look,
                                    true,
                                    1.0,
                                    chrome,
                                    self.interaction as u8,
                                );
                                let light_key = self.cache_key_with(
                                    &selected_light.widget,
                                    selected_light.look,
                                    false,
                                    1.0,
                                    chrome,
                                    self.interaction as u8,
                                );
                                let dark_el = Self::render_widget_stage_image(
                                    &mut self.cache,
                                    renderer.as_ref(),
                                    dark_key,
                                    &selected_dark.live,
                                    1.0,
                                    true,
                                    self.interaction,
                                    border_color,
                                    border_thickness,
                                    chrome,
                                    tile_max_w,
                                    fx_max_h,
                                    &mut raster_remaining,
                                    &mut needs_more,
                                    theme,
                                );
                                let light_el = Self::render_widget_stage_image(
                                    &mut self.cache,
                                    renderer.as_ref(),
                                    light_key,
                                    &selected_light.live,
                                    1.0,
                                    false,
                                    self.interaction,
                                    border_color,
                                    border_thickness,
                                    chrome,
                                    tile_max_w,
                                    fx_max_h,
                                    &mut raster_remaining,
                                    &mut needs_more,
                                    theme,
                                );
                                chrome_items.push(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap(px(4.0))
                                        .child(compact_stage_pair(
                                            dark_el,
                                            light_el,
                                            CHROME_STAGE_H,
                                        ))
                                        .child(
                                            div()
                                                .text_size(px(11.0))
                                                .text_color(rgba(theme.text_secondary))
                                                .child(chrome_label(chrome)),
                                        )
                                        .into_any_element(),
                                );
                            }
                            while chrome_items.len() < variant_cols {
                                chrome_items.push(div().flex_1().min_w_0().into_any_element());
                            }
                            chrome_rows.push(
                                div()
                                    .flex()
                                    .items_start()
                                    .gap(px(8.0))
                                    .children(chrome_items)
                                    .into_any_element(),
                            );
                        }

                        // 3. Sizes / scales strip (selected variant at true relative sizes)
                        let mut scale_rows = Vec::new();
                        for scale in PREVIEW_SCALES {
                            let row_h = (selected_dark.live.height * scale + 10.0).max(46.0);
                            let max_w = (selected_dark.live.width * scale).max(240.0);
                            let max_h = (selected_dark.live.height * scale).max(40.0);
                            let dark_key = self.cache_key_with(
                                &selected_dark.widget,
                                selected_dark.look,
                                true,
                                scale,
                                ChipChrome::Card,
                                self.interaction as u8,
                            );
                            let light_key = self.cache_key_with(
                                &selected_light.widget,
                                selected_light.look,
                                false,
                                scale,
                                ChipChrome::Card,
                                self.interaction as u8,
                            );
                            let dark_el = Self::render_widget_stage_image(
                                &mut self.cache,
                                renderer.as_ref(),
                                dark_key,
                                &selected_dark.live,
                                scale,
                                true,
                                self.interaction,
                                border_color,
                                border_thickness,
                                ChipChrome::Card,
                                max_w,
                                max_h,
                                &mut raster_remaining,
                                &mut needs_more,
                                theme,
                            );
                            let light_el = Self::render_widget_stage_image(
                                &mut self.cache,
                                renderer.as_ref(),
                                light_key,
                                &selected_light.live,
                                scale,
                                false,
                                self.interaction,
                                border_color,
                                border_thickness,
                                ChipChrome::Card,
                                max_w,
                                max_h,
                                &mut raster_remaining,
                                &mut needs_more,
                                theme,
                            );
                            scale_rows.push(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .w(px(SCALE_LABEL_W))
                                            .flex_shrink_0()
                                            .text_size(px(11.0))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(rgba(theme.text_secondary))
                                            .child(format!("{scale:.1}x")),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .child(compact_stage_pair(dark_el, light_el, row_h)),
                                    )
                                    .into_any_element(),
                            );
                        }

                        cards.push(
                            div()
                                .id(SharedString::from(format!("widget-card-{widget_id}")))
                                .w_full()
                                .p(px(14.0))
                                .rounded(px(10.0))
                                .bg(rgba(theme.surface))
                                .border_1()
                                .border_color(rgba(theme.border))
                                .flex()
                                .flex_col()
                                .gap(px(10.0))
                                .child(
                                    div()
                                        .flex()
                                        .items_baseline()
                                        .justify_between()
                                        .gap(px(12.0))
                                        .child(
                                            div()
                                                .flex()
                                                .items_baseline()
                                                .gap(px(8.0))
                                                .min_w_0()
                                                .child(
                                                    div()
                                                        .text_size(px(14.0))
                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                        .text_color(rgba(theme.text_primary))
                                                        .child(display_title),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(11.0))
                                                        .text_color(rgba(theme.text_secondary))
                                                        .child(variant_count.to_string()),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.0))
                                                .text_color(rgba(theme.text_secondary))
                                                .child(selected_look_title),
                                        ),
                                )
                                .children((widget_id == "battery").then(|| {
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(4.0))
                                        .children(
                                            opentaskbar_widgets_ui::BatteryPreviewState::ALL
                                                .into_iter()
                                                .map(|state| {
                                                    let active =
                                                        self.preview_battery_state == state;
                                                    button(
                                                        SharedString::from(format!(
                                                            "battery-state-w-{}",
                                                            state.short_label()
                                                        )),
                                                        theme,
                                                        state.short_label(),
                                                        if active {
                                                            ButtonVariant::Primary
                                                        } else {
                                                            ButtonVariant::Secondary
                                                        },
                                                        cx.listener(move |this, _, _, cx| {
                                                            this.preview_battery_state = state;
                                                            this.widget_samples_cache = None;
                                                            cx.notify();
                                                        }),
                                                    )
                                                }),
                                        )
                                        .into_any_element()
                                }))
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(6.0))
                                        .child(spec_strip_label(loc::t("Appearance"), theme))
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap(px(8.0))
                                                .children(variant_rows),
                                        ),
                                )
                                .child(
                                    div()
                                        .pt(px(8.0))
                                        .border_t_1()
                                        .border_color(rgba(theme.separator))
                                        .flex()
                                        .flex_col()
                                        .gap(px(6.0))
                                        .child(spec_strip_label(
                                            loc::t("ThemeCategoryEffects"),
                                            theme,
                                        ))
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap(px(8.0))
                                                .children(chrome_rows),
                                        ),
                                )
                                .child(
                                    div()
                                        .pt(px(8.0))
                                        .border_t_1()
                                        .border_color(rgba(theme.separator))
                                        .flex()
                                        .flex_col()
                                        .gap(px(6.0))
                                        .child(spec_strip_label(
                                            loc::t("SectionDockSizeScale"),
                                            theme,
                                        ))
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap(px(5.0))
                                                .children(scale_rows),
                                        ),
                                )
                                .into_any_element(),
                        );
                    } else {
                        cards.push(div().w_full().h(px(card_h)).into_any_element());
                    }
                    y_cursor += card_h + WIDGET_CARD_GAP;
                }
                y_cursor += WIDGET_SECTIONS_SPACING;
                sections.push(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(12.0))
                        .child(
                            div()
                                .h(px(WIDGET_SECTION_HEADER_H))
                                .px(px(2.0))
                                .border_b_1()
                                .border_color(rgba(theme.border))
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .child(
                                            div()
                                                .text_size(px(12.0))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(rgba(theme.text_primary))
                                                .child(category.label()),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.0))
                                                .text_color(rgba(theme.text_secondary))
                                                .child(section_count.to_string()),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(rgba(theme.text_secondary))
                                        .child(format!("{} / {}", loc::t("Dark"), loc::t("Light"))),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(WIDGET_CARD_GAP))
                                .children(cards),
                        )
                        .into_any_element(),
                );
            }
        }
        self.widget_samples_cache = samples_bundle;
        if needs_more {
            self.schedule_next_raster(cx);
        }

        let mut category_tabs = Vec::new();
        category_tabs.push(category_tab_item(
            "cat-all",
            loc::t("WidgetCategoryAll"),
            total_matching,
            self.selected_category.is_none(),
            theme,
            cx.listener(|this, _, _, cx| this.set_category(None, cx)),
        ));
        for (idx, category) in WidgetCategory::ALL.into_iter().enumerate() {
            let count = category_counts[idx];
            if count == 0 && self.selected_category != Some(category) {
                continue;
            }
            category_tabs.push(category_tab_item(
                SharedString::from(format!("cat-{category:?}")),
                category.label(),
                count,
                self.selected_category == Some(category),
                theme,
                cx.listener(move |this, _, _, cx| this.set_category(Some(category), cx)),
            ));
        }

        div()
            .flex()
            .flex_col()
            .gap(px(18.0))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(16.0))
                    .border_b_1()
                    .border_color(rgba(theme.separator))
                    .children(category_tabs),
            )
            .child(if sections.is_empty() {
                empty_filter_state(theme)
            } else {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(WIDGET_SECTIONS_SPACING))
                    .children(sections)
                    .into_any_element()
            })
            .into_any_element()
    }

    fn render_scrollbar_thumb(&self, cx: &mut Context<Self>) -> AnyElement {
        let viewport_h = f32::from(self.scroll.bounds().size.height);
        let max_scroll = f32::from(self.scroll.max_offset().y).max(0.0);
        if viewport_h <= 1.0 || max_scroll <= 1.0 {
            return div().size_full().into_any_element();
        }
        let content_h = viewport_h + max_scroll;
        let track_h = (viewport_h - 12.0).max(1.0);
        let thumb_h = (track_h * (viewport_h / content_h)).clamp(36.0, track_h);
        let scroll_y = (-f32::from(self.scroll.offset().y)).clamp(0.0, max_scroll);
        let ratio = scroll_y / max_scroll;
        let thumb_top = (track_h - thumb_h) * ratio;
        let thumb_color = if self.shell_is_dark {
            0x7178_88cc
        } else {
            0x7b82_90bb
        };
        let track_bg = if self.shell_is_dark {
            0xffff_ff0c
        } else {
            0x0000_000a
        };
        div()
            .id("preview-studio-scrollbar-track")
            .relative()
            .w(px(8.0))
            .h_full()
            .rounded(px(999.0))
            .bg(rgba(track_bg))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                    let top = f32::from(this.scroll.bounds().origin.y) + 6.0;
                    let rel = (f32::from(event.position.y) - top).clamp(0.0, track_h);
                    let frac = (rel / track_h).clamp(0.0, 1.0);
                    this.scroll
                        .set_offset(gpui::point(px(0.0), px(-max_scroll * frac)));
                    this.schedule_scroll_sync(cx);
                    cx.notify();
                }),
            )
            .child(
                div()
                    .absolute()
                    .top(px(thumb_top))
                    .left_0()
                    .right_0()
                    .h(px(thumb_h))
                    .rounded(px(999.0))
                    .bg(rgba(thumb_color)),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_flyout_stage_image(
        cache: &mut SurfaceCache,
        key: RenderCacheKey,
        spec: &FlyoutSpec,
        is_dark: bool,
        scale: f32,
        raster_remaining: &mut usize,
        needs_more: &mut bool,
        theme: &UiTheme,
    ) -> (Option<String>, AnyElement) {
        if let Some(existing) = cache.get(&key) {
            return (
                Some(format!(
                    "{}x{}px",
                    existing.width as u32, existing.height as u32
                )),
                surface_image_element(existing, 460.0, 340.0, theme),
            );
        }
        if *raster_remaining == 0 {
            *needs_more = true;
            return (None, loading_surface_element(240.0, 150.0, is_dark));
        }
        *raster_remaining -= 1;
        let rendered =
            render_flyout_spec_offscreen(spec, is_dark, scale).and_then(|(w, h, bgra)| {
                let image = unpremultiply_bgra(w, h, bgra)?;
                Some((
                    w as f32,
                    h as f32,
                    Arc::new(RenderImage::new(vec![image::Frame::new(image)])),
                ))
            });
        let entry = match rendered {
            Some((width, height, image)) => CachedSurface {
                width,
                height,
                image: Some(image),
            },
            None => CachedSurface {
                width: 240.0,
                height: 80.0,
                image: None,
            },
        };
        cache.insert(key.clone(), entry);
        match cache.get(&key) {
            Some(surface) => (
                Some(format!(
                    "{}x{}px",
                    surface.width as u32, surface.height as u32
                )),
                surface_image_element(surface, 460.0, 340.0, theme),
            ),
            None => (None, loading_surface_element(240.0, 150.0, is_dark)),
        }
    }

    fn render_flyouts_tab(&mut self, theme: &UiTheme, cx: &mut Context<Self>) -> AnyElement {
        self.ensure_flyout_catalog();
        let mut raster_remaining = LARGE_FRAME_RASTER_BUDGET;
        let mut needs_more = false;
        let mut cards = Vec::new();
        let flyout_bundle = self.flyout_catalog_cache.take();
        if let Some(ref bundle) = flyout_bundle {
            for group in group_flyout_items(&bundle.dark) {
                let matches = matches_filter(&self.filter, &[&group.id, &group.title])
                    || group.items.iter().any(|(idx, variant_label)| {
                        let item = &bundle.dark[*idx];
                        matches_filter(&self.filter, &[item.id, &item.title, variant_label])
                    });
                if !matches {
                    continue;
                }
                let variant_count = group.items.len();
                let selected_pos = self
                    .selected_flyout_variants
                    .get(&group.id)
                    .copied()
                    .unwrap_or(0)
                    .min(variant_count.saturating_sub(1));
                let (selected_idx, selected_label) = &group.items[selected_pos];
                let dark_item = &bundle.dark[*selected_idx];
                let Some(light_item) = bundle.light.get(*selected_idx) else {
                    continue;
                };
                let item_id = dark_item.id;
                let dark_key = self.cache_key(item_id, "flyout", true, 0);
                let light_key = self.cache_key(item_id, "flyout", false, 0);
                let (dim_label, dark_el) = Self::render_flyout_stage_image(
                    &mut self.cache,
                    dark_key,
                    &dark_item.spec,
                    true,
                    self.scale,
                    &mut raster_remaining,
                    &mut needs_more,
                    theme,
                );
                let (_, light_el) = Self::render_flyout_stage_image(
                    &mut self.cache,
                    light_key,
                    &light_item.spec,
                    false,
                    self.scale,
                    &mut raster_remaining,
                    &mut needs_more,
                    theme,
                );
                let open_dark_btn = button(
                    SharedString::from(format!("open-flyout-dark-{item_id}")),
                    theme,
                    loc::t("Dark"),
                    ButtonVariant::Secondary,
                    cx.listener(move |this, _, _, cx| this.open_live_flyout(item_id, true, cx)),
                );
                let open_light_btn = button(
                    SharedString::from(format!("open-flyout-light-{item_id}")),
                    theme,
                    loc::t("Light"),
                    ButtonVariant::Secondary,
                    cx.listener(move |this, _, _, cx| this.open_live_flyout(item_id, false, cx)),
                );
                let variant_bar = (variant_count > 1).then(|| {
                    let tabs: Vec<AnyElement> = group
                        .items
                        .iter()
                        .enumerate()
                        .map(|(pos, (_, label))| {
                            let active = pos == selected_pos;
                            let group_key = group.id.clone();
                            div()
                                .id(SharedString::from(format!(
                                    "flyout-variant-{group_key}-{pos}"
                                )))
                                .cursor_pointer()
                                .pb(px(5.0))
                                .border_b_2()
                                .border_color(rgba(if active { theme.accent } else { 0x0000_0000 }))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        this.selected_flyout_variants
                                            .insert(group_key.clone(), pos);
                                        cx.notify();
                                    }),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .font_weight(if active {
                                            gpui::FontWeight::MEDIUM
                                        } else {
                                            gpui::FontWeight::NORMAL
                                        })
                                        .text_color(rgba(if active {
                                            theme.text_primary
                                        } else {
                                            theme.text_secondary
                                        }))
                                        .child(label.clone()),
                                )
                                .into_any_element()
                        })
                        .collect();
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(16.0))
                        .border_b_1()
                        .border_color(rgba(theme.separator))
                        .children(tabs)
                });
                cards.push(
                    div()
                        .id(SharedString::from(format!("flyout-card-{}", group.id)))
                        .w_full()
                        .p(px(14.0))
                        .rounded(px(10.0))
                        .bg(rgba(theme.surface))
                        .border_1()
                        .border_color(rgba(theme.border))
                        .flex()
                        .flex_col()
                        .gap(px(10.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(12.0))
                                .child(
                                    div()
                                        .flex()
                                        .items_baseline()
                                        .gap(px(8.0))
                                        .child(
                                            div()
                                                .text_size(px(14.0))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(rgba(theme.text_primary))
                                                .child(group.title.clone()),
                                        )
                                        .when(variant_count > 1, |row| {
                                            row.child(
                                                div()
                                                    .text_size(px(11.0))
                                                    .text_color(rgba(theme.text_secondary))
                                                    .child(variant_count.to_string()),
                                            )
                                        })
                                        .when(variant_count > 1, |row| {
                                            row.child(
                                                div()
                                                    .text_size(px(11.0))
                                                    .text_color(rgba(theme.text_secondary))
                                                    .child(selected_label.clone()),
                                            )
                                        })
                                        .when_some(dim_label, |row, dim| {
                                            row.child(
                                                div()
                                                    .text_size(px(11.0))
                                                    .text_color(rgba(theme.text_secondary))
                                                    .child(dim),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.0))
                                        .child(open_dark_btn)
                                        .child(open_light_btn),
                                ),
                        )
                        .when_some(variant_bar, gpui::ParentElement::child)
                        .child(flush_dual_stage(
                            div()
                                .id(SharedString::from(format!("flyout-dark-{item_id}")))
                                .cursor_pointer()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        this.open_live_flyout(item_id, true, cx);
                                    }),
                                )
                                .child(dark_el)
                                .into_any_element(),
                            div()
                                .id(SharedString::from(format!("flyout-light-{item_id}")))
                                .cursor_pointer()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        this.open_live_flyout(item_id, false, cx);
                                    }),
                                )
                                .child(light_el)
                                .into_any_element(),
                            220.0,
                            18.0,
                        ))
                        .into_any_element(),
                );
            }
        }
        self.flyout_catalog_cache = flyout_bundle;
        if needs_more {
            self.schedule_next_raster(cx);
        }
        if cards.is_empty() {
            return empty_filter_state(theme);
        }
        div()
            .flex()
            .flex_col()
            .gap(px(WIDGET_CARD_GAP))
            .child(polarity_column_legend(theme))
            .children(cards)
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_island_surface(
        cache: &mut SurfaceCache,
        renderer: Option<&std::sync::Arc<dyn crate::PreviewStudioRenderer>>,
        key: RenderCacheKey,
        id: &str,
        settings: &DockSettings,
        is_card: bool,
        is_dark: bool,
        scale: f32,
        max_w: f32,
        max_h: f32,
        battery_state: opentaskbar_widgets_ui::BatteryPreviewState,
        raster_remaining: &mut usize,
        needs_more: &mut bool,
        theme: &UiTheme,
    ) -> AnyElement {
        let (logical_w, logical_h) = if is_card {
            (ISLAND_CARD_W, ISLAND_CARD_H)
        } else {
            (ISLAND_PILL_W, ISLAND_PILL_H)
        };
        if let Some(existing) = cache.get(&key) {
            return surface_image_element(existing, max_w, max_h, theme);
        }
        if *raster_remaining == 0 {
            *needs_more = true;
            return loading_surface_element(
                (logical_w * scale).clamp(96.0, max_w),
                (logical_h * scale).clamp(28.0, max_h),
                is_dark,
            );
        }
        *raster_remaining -= 1;
        let rendered = renderer.and_then(|r| {
            let result = if is_card {
                r.paint_island_card_with_battery(
                    id,
                    settings,
                    logical_w,
                    logical_h,
                    scale,
                    is_dark,
                    battery_state,
                )
            } else {
                r.paint_island_pill_with_battery(
                    id,
                    settings,
                    logical_w,
                    logical_h,
                    scale,
                    is_dark,
                    battery_state,
                )
            };
            result.ok().map(|pixels| {
                let width = pixels.width() as f32;
                let height = pixels.height() as f32;
                (
                    width,
                    height,
                    Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])),
                )
            })
        });
        let entry = match rendered {
            Some((width, height, image)) => CachedSurface {
                width,
                height,
                image: Some(image),
            },
            None => CachedSurface {
                width: logical_w * scale,
                height: logical_h * scale,
                image: None,
            },
        };
        cache.insert(key.clone(), entry);
        match cache.get(&key) {
            Some(surface) => surface_image_element(surface, max_w, max_h, theme),
            None => loading_surface_element(
                (logical_w * scale).clamp(96.0, max_w),
                (logical_h * scale).clamp(28.0, max_h),
                is_dark,
            ),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_style_frame_surface(
        cache: &mut SurfaceCache,
        renderer: Option<&std::sync::Arc<dyn crate::PreviewStudioRenderer>>,
        key: RenderCacheKey,
        style: opentaskbar_core::settings::DynamicIslandStyle,
        settings: &DockSettings,
        logical_w: f32,
        logical_h: f32,
        is_dark: bool,
        scale: f32,
        max_w: f32,
        max_h: f32,
        raster_remaining: &mut usize,
        needs_more: &mut bool,
        theme: &UiTheme,
    ) -> AnyElement {
        if let Some(existing) = cache.get(&key) {
            return surface_image_element(existing, max_w, max_h, theme);
        }
        if *raster_remaining == 0 {
            *needs_more = true;
            return loading_surface_element(
                (logical_w * scale).clamp(96.0, max_w),
                (logical_h * scale).clamp(28.0, max_h),
                is_dark,
            );
        }
        *raster_remaining -= 1;
        let rendered = renderer.and_then(|r| {
            r.paint_island_style_frame(style, settings, logical_w, logical_h, scale, is_dark)?
                .ok()
                .map(|pixels| {
                    let width = pixels.width() as f32;
                    let height = pixels.height() as f32;
                    (
                        width,
                        height,
                        Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])),
                    )
                })
        });
        let entry = match rendered {
            Some((width, height, image)) => CachedSurface {
                width,
                height,
                image: Some(image),
            },
            None => CachedSurface {
                width: logical_w * scale,
                height: logical_h * scale,
                image: None,
            },
        };
        cache.insert(key.clone(), entry);
        match cache.get(&key) {
            Some(surface) => surface_image_element(surface, max_w, max_h, theme),
            None => loading_surface_element(
                (logical_w * scale).clamp(96.0, max_w),
                (logical_h * scale).clamp(28.0, max_h),
                is_dark,
            ),
        }
    }

    fn render_island_tab(&mut self, theme: &UiTheme, cx: &mut Context<Self>) -> AnyElement {
        use opentaskbar_core::settings::DynamicIslandStyle;
        let renderer = crate::preview_studio_renderer();
        let mut raster_remaining = LARGE_FRAME_RASTER_BUDGET;
        let mut needs_more = false;
        let mut cards = Vec::new();
        // Isolated style comparison banner: renders the actual Attached vs Floating
        // Direct2D chrome silhouettes in Dark & Light without mutating user settings.
        let mut isolated_settings = self.settings.clone();
        isolated_settings.set_dynamic_island_style(self.preview_island_style);
        let style_choices = [
            (
                "island-style-attached",
                loc::t(loc::Key::DynamicIslandStyleAttached),
                DynamicIslandStyle::Attached,
                "attached",
            ),
            (
                "island-style-floating",
                loc::t(loc::Key::DynamicIslandStyleFloating),
                DynamicIslandStyle::Floating,
                "floating",
            ),
        ];
        let mut style_rows = Vec::new();
        for (_id, label, style, tag) in style_choices {
            let cd_key = self.cache_key_with(tag, "style-compact", true, 1.0, ChipChrome::Card, 0);
            let cl_key = self.cache_key_with(tag, "style-compact", false, 1.0, ChipChrome::Card, 0);
            let ed_key = self.cache_key_with(tag, "style-expanded", true, 1.0, ChipChrome::Card, 0);
            let el_key =
                self.cache_key_with(tag, "style-expanded", false, 1.0, ChipChrome::Card, 0);
            let compact_dark = Self::render_style_frame_surface(
                &mut self.cache,
                renderer.as_ref(),
                cd_key,
                style,
                &isolated_settings,
                200.0,
                40.0,
                true,
                1.0,
                260.0,
                52.0,
                &mut raster_remaining,
                &mut needs_more,
                theme,
            );
            let compact_light = Self::render_style_frame_surface(
                &mut self.cache,
                renderer.as_ref(),
                cl_key,
                style,
                &isolated_settings,
                200.0,
                40.0,
                false,
                1.0,
                260.0,
                52.0,
                &mut raster_remaining,
                &mut needs_more,
                theme,
            );
            let expanded_dark = Self::render_style_frame_surface(
                &mut self.cache,
                renderer.as_ref(),
                ed_key,
                style,
                &isolated_settings,
                260.0,
                110.0,
                true,
                1.0,
                320.0,
                124.0,
                &mut raster_remaining,
                &mut needs_more,
                theme,
            );
            let expanded_light = Self::render_style_frame_surface(
                &mut self.cache,
                renderer.as_ref(),
                el_key,
                style,
                &isolated_settings,
                260.0,
                110.0,
                false,
                1.0,
                320.0,
                124.0,
                &mut raster_remaining,
                &mut needs_more,
                theme,
            );
            style_rows.push(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgba(theme.text_primary))
                            .child(label),
                    )
                    .child(if style == DynamicIslandStyle::Attached {
                        top_stage_pair(compact_dark, compact_light, 50.0)
                    } else {
                        compact_stage_pair(compact_dark, compact_light, 58.0)
                    })
                    .child(if style == DynamicIslandStyle::Attached {
                        top_stage_pair(expanded_dark, expanded_light, 120.0)
                    } else {
                        compact_stage_pair(expanded_dark, expanded_light, 128.0)
                    }),
            );
        }
        cards.push(
            div()
                .id("island-style-comparison")
                .w_full()
                .p(px(14.0))
                .rounded(px(10.0))
                .bg(rgba(theme.surface))
                .border_1()
                .border_color(rgba(theme.border))
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .text_size(px(14.0))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rgba(theme.text_primary))
                                .child(loc::t(loc::Key::DynamicIslandStyleLabel)),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(button(
                                    "toggle-preview-attached",
                                    theme,
                                    loc::t(loc::Key::DynamicIslandStyleAttached),
                                    if self.preview_island_style == DynamicIslandStyle::Attached {
                                        ButtonVariant::Primary
                                    } else {
                                        ButtonVariant::Secondary
                                    },
                                    cx.listener(|this, _, _, cx| {
                                        this.preview_island_style = DynamicIslandStyle::Attached;
                                        cx.notify();
                                    }),
                                ))
                                .child(button(
                                    "toggle-preview-floating",
                                    theme,
                                    loc::t(loc::Key::DynamicIslandStyleFloating),
                                    if self.preview_island_style == DynamicIslandStyle::Floating {
                                        ButtonVariant::Primary
                                    } else {
                                        ButtonVariant::Secondary
                                    },
                                    cx.listener(|this, _, _, cx| {
                                        this.preview_island_style = DynamicIslandStyle::Floating;
                                        cx.notify();
                                    }),
                                )),
                        ),
                )
                .children(style_rows)
                .into_any_element(),
        );
        for id in island_preview_ids() {
            let display_title = format_display_label(id);
            if !matches_filter(&self.filter, &[id, &display_title]) {
                continue;
            }
            let card_dark_key = self.cache_key_with(id, "card", true, 1.0, ChipChrome::Card, 0);
            let card_light_key = self.cache_key_with(id, "card", false, 1.0, ChipChrome::Card, 0);
            let card_dark = Self::render_island_surface(
                &mut self.cache,
                renderer.as_ref(),
                card_dark_key,
                id,
                &isolated_settings,
                true,
                true,
                1.0,
                440.0,
                320.0,
                self.preview_battery_state,
                &mut raster_remaining,
                &mut needs_more,
                theme,
            );
            let card_light = Self::render_island_surface(
                &mut self.cache,
                renderer.as_ref(),
                card_light_key,
                id,
                &isolated_settings,
                true,
                false,
                1.0,
                440.0,
                320.0,
                self.preview_battery_state,
                &mut raster_remaining,
                &mut needs_more,
                theme,
            );

            let mut scale_rows = Vec::new();
            for scale in PREVIEW_SCALES {
                let row_h = (ISLAND_PILL_H * scale + 10.0).max(46.0);
                let max_w = (ISLAND_PILL_W * scale).max(240.0);
                let max_h = (ISLAND_PILL_H * scale).max(38.0);
                let pill_dark_key =
                    self.cache_key_with(id, "pill", true, scale, ChipChrome::Card, 0);
                let pill_light_key =
                    self.cache_key_with(id, "pill", false, scale, ChipChrome::Card, 0);
                let pill_dark = Self::render_island_surface(
                    &mut self.cache,
                    renderer.as_ref(),
                    pill_dark_key,
                    id,
                    &isolated_settings,
                    false,
                    true,
                    scale,
                    max_w,
                    max_h,
                    self.preview_battery_state,
                    &mut raster_remaining,
                    &mut needs_more,
                    theme,
                );
                let pill_light = Self::render_island_surface(
                    &mut self.cache,
                    renderer.as_ref(),
                    pill_light_key,
                    id,
                    &isolated_settings,
                    false,
                    false,
                    scale,
                    max_w,
                    max_h,
                    self.preview_battery_state,
                    &mut raster_remaining,
                    &mut needs_more,
                    theme,
                );
                scale_rows.push(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .w(px(SCALE_LABEL_W))
                                .flex_shrink_0()
                                .text_size(px(11.0))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(rgba(theme.text_secondary))
                                .child(format!("{scale:.1}x")),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(compact_stage_pair(pill_dark, pill_light, row_h)),
                        )
                        .into_any_element(),
                );
            }

            let is_active = self.live_island_active.as_deref() == Some(id);
            let actions = if is_active {
                button(
                    SharedString::from(format!("close-island-{id}")),
                    theme,
                    loc::t("Close"),
                    ButtonVariant::Secondary,
                    cx.listener(|this, _, _, cx| this.close_live_island(cx)),
                )
                .into_any_element()
            } else {
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(button(
                        SharedString::from(format!("open-island-dark-{id}")),
                        theme,
                        loc::t("Dark"),
                        ButtonVariant::Secondary,
                        cx.listener(move |this, _, _, cx| this.open_live_island(id, true, cx)),
                    ))
                    .child(button(
                        SharedString::from(format!("open-island-light-{id}")),
                        theme,
                        loc::t("Light"),
                        ButtonVariant::Secondary,
                        cx.listener(move |this, _, _, cx| this.open_live_island(id, false, cx)),
                    ))
                    .into_any_element()
            };

            cards.push(
                div()
                    .id(SharedString::from(format!("island-card-{id}")))
                    .w_full()
                    .p(px(14.0))
                    .rounded(px(10.0))
                    .bg(rgba(theme.surface))
                    .border_1()
                    .border_color(rgba(theme.border))
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .text_size(px(14.0))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgba(theme.text_primary))
                                            .child(display_title),
                                    )
                                    .when(is_active, |row| {
                                        row.child(
                                            div()
                                                .text_size(px(11.0))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(rgba(theme.accent))
                                                .child("Live"),
                                        )
                                    }),
                            )
                            .child(actions),
                    )
                    .children((id == "battery").then(|| {
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(4.0))
                            .children(
                                opentaskbar_widgets_ui::BatteryPreviewState::ALL
                                    .into_iter()
                                    .map(|state| {
                                        let active = self.preview_battery_state == state;
                                        button(
                                            SharedString::from(format!(
                                                "battery-state-i-{}",
                                                state.short_label()
                                            )),
                                            theme,
                                            state.short_label(),
                                            if active {
                                                ButtonVariant::Primary
                                            } else {
                                                ButtonVariant::Secondary
                                            },
                                            cx.listener(move |this, _, _, cx| {
                                                this.preview_battery_state = state;
                                                this.widget_samples_cache = None;
                                                cx.notify();
                                            }),
                                        )
                                    }),
                            )
                            .into_any_element()
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            .child(spec_strip_label(loc::t("Appearance"), theme))
                            .child(flush_dual_stage(card_dark, card_light, 260.0, 14.0)),
                    )
                    .child(
                        div()
                            .pt(px(8.0))
                            .border_t_1()
                            .border_color(rgba(theme.separator))
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            .child(spec_strip_label(loc::t("SectionDockSizeScale"), theme))
                            .child(div().flex().flex_col().gap(px(5.0)).children(scale_rows)),
                    )
                    .into_any_element(),
            );
        }
        if needs_more {
            self.schedule_next_raster(cx);
        }
        if cards.is_empty() {
            return empty_filter_state(theme);
        }
        div()
            .flex()
            .flex_col()
            .gap(px(WIDGET_CARD_GAP))
            .child(polarity_column_legend(theme))
            .children(cards)
            .into_any_element()
    }

    fn render_settings_tab(&self, theme: &UiTheme, cx: &mut Context<Self>) -> AnyElement {
        let mut cards = Vec::new();
        for page in SettingsPage::TOP.into_iter().chain(SettingsPage::BOTTOM) {
            let title = page.title();
            let desc = page.description();
            if !matches_filter(&self.filter, &[&title, &desc]) {
                continue;
            }
            let open_btn = button(
                SharedString::from(format!("open-settings-{page:?}")),
                theme,
                loc::t("Open"),
                ButtonVariant::Secondary,
                cx.listener(move |this, _, _, cx| this.open_isolated_settings(page, cx)),
            );
            cards.push(
                div()
                    .flex_1()
                    .min_w_0()
                    .p(px(14.0))
                    .rounded(px(10.0))
                    .bg(rgba(theme.surface))
                    .border_1()
                    .border_color(rgba(theme.border))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(14.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(12.0))
                            .min_w_0()
                            .child(icon_glyph(page.glyph(), 16.0, theme.text_secondary))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_size(px(13.0))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgba(theme.text_primary))
                                            .child(title),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.0))
                                            .text_color(rgba(theme.text_secondary))
                                            .child(desc),
                                    ),
                            ),
                    )
                    .child(open_btn)
                    .into_any_element(),
            );
        }
        if cards.is_empty() {
            return empty_filter_state(theme);
        }
        let mut rows = Vec::new();
        let mut iter = cards.into_iter();
        while let Some(first) = iter.next() {
            let second = iter
                .next()
                .unwrap_or_else(|| div().flex_1().min_w_0().into_any_element());
            rows.push(
                div()
                    .flex()
                    .items_stretch()
                    .gap(px(12.0))
                    .child(first)
                    .child(second)
                    .into_any_element(),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .children(rows)
            .into_any_element()
    }

    fn render_menu_popup(
        &self,
        menu: &ContextMenuPreviewItem,
        popup_theme: &UiTheme,
        id_prefix: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let menu_id = menu.id;
        let mut rows = Vec::new();
        for (index, entry) in menu.entries.iter().enumerate() {
            match entry {
                MenuEntry::Separator => {
                    rows.push(
                        div()
                            .my(px(4.0))
                            .mx(px(8.0))
                            .h(px(1.0))
                            .bg(rgba(popup_theme.separator))
                            .into_any_element(),
                    );
                }
                MenuEntry::Item {
                    icon,
                    label,
                    shortcut,
                    destructive,
                    ..
                } => {
                    let hovered = self.hovered_menu_row == Some((menu_id, index));
                    let fg = if *destructive {
                        popup_theme.destructive
                    } else {
                        popup_theme.text_primary
                    };
                    let bg = if hovered {
                        if *destructive {
                            popup_theme.destructive_soft
                        } else {
                            popup_theme.surface_hover
                        }
                    } else {
                        0x0000_0000
                    };
                    let glyph = to_app_icon(*icon).map(glyph_for_icon);
                    let row = div()
                        .id(SharedString::from(format!(
                            "menu-{id_prefix}-{menu_id}-{index}"
                        )))
                        .px(px(10.0))
                        .py(px(6.0))
                        .rounded(px(6.0))
                        .bg(rgba(bg))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(14.0))
                        .on_hover(cx.listener(move |this, is_hovered: &bool, _, cx| {
                            if *is_hovered {
                                this.hovered_menu_row = Some((menu_id, index));
                            } else if this.hovered_menu_row == Some((menu_id, index)) {
                                this.hovered_menu_row = None;
                            }
                            cx.notify();
                        }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.0))
                                .child(
                                    div()
                                        .w(px(16.0))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .when_some(glyph, |slot, g| {
                                            slot.child(icon_glyph(g, 13.0, fg))
                                        }),
                                )
                                .child(
                                    div()
                                        .text_size(px(13.0))
                                        .text_color(rgba(fg))
                                        .child(label.to_string()),
                                ),
                        )
                        .when_some(shortcut.as_ref(), |r, sc| {
                            r.child(
                                div()
                                    .px(px(5.0))
                                    .py(px(1.0))
                                    .rounded(px(4.0))
                                    .bg(rgba(popup_theme.surface_muted))
                                    .text_size(px(11.0))
                                    .text_color(rgba(popup_theme.text_secondary))
                                    .child(sc.to_string()),
                            )
                        });
                    rows.push(row.into_any_element());
                }
                MenuEntry::Submenu { icon, label, .. } => {
                    let hovered = self.hovered_menu_row == Some((menu_id, index));
                    let bg = if hovered {
                        popup_theme.surface_hover
                    } else {
                        0x0000_0000
                    };
                    let glyph = to_app_icon(*icon).map(glyph_for_icon);
                    rows.push(
                        div()
                            .id(SharedString::from(format!(
                                "menu-{id_prefix}-{menu_id}-{index}"
                            )))
                            .px(px(10.0))
                            .py(px(6.0))
                            .rounded(px(6.0))
                            .bg(rgba(bg))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(14.0))
                            .on_hover(cx.listener(move |this, is_hovered: &bool, _, cx| {
                                if *is_hovered {
                                    this.hovered_menu_row = Some((menu_id, index));
                                } else if this.hovered_menu_row == Some((menu_id, index)) {
                                    this.hovered_menu_row = None;
                                }
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(10.0))
                                    .child(
                                        div()
                                            .w(px(16.0))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .when_some(glyph, |slot, g| {
                                                slot.child(icon_glyph(
                                                    g,
                                                    13.0,
                                                    popup_theme.text_primary,
                                                ))
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(13.0))
                                            .text_color(rgba(popup_theme.text_primary))
                                            .child(label.to_string()),
                                    ),
                            )
                            .child(icon_glyph("\u{E76C}", 11.0, popup_theme.text_secondary))
                            .into_any_element(),
                    );
                }
            }
        }
        div()
            .w(px(268.0))
            .p(px(6.0))
            .rounded(px(10.0))
            .bg(rgba(popup_theme.popover_bg))
            .border_1()
            .border_color(rgba(popup_theme.border))
            .flex()
            .flex_col()
            .gap(px(2.0))
            .children(rows)
            .into_any_element()
    }

    fn render_menus_tab(&mut self, theme: &UiTheme, cx: &mut Context<Self>) -> AnyElement {
        self.ensure_menu_catalog();
        let dark_theme = UiTheme::new(true);
        let light_theme = UiTheme::new(false);
        let mut cards = Vec::new();
        let menu_bundle = self.menu_catalog_cache.take();
        if let Some((_, ref menus)) = menu_bundle {
            for menu in menus {
                if !matches_filter(&self.filter, &[menu.id, &menu.title]) {
                    continue;
                }
                let menu_id = menu.id;
                let dark_popup = self.render_menu_popup(menu, &dark_theme, "dark", cx);
                let light_popup = self.render_menu_popup(menu, &light_theme, "light", cx);
                let open_dark = button(
                    SharedString::from(format!("open-menu-dark-{menu_id}")),
                    theme,
                    loc::t("Dark"),
                    ButtonVariant::Secondary,
                    cx.listener(move |this, _, _, cx| this.open_live_menu(menu_id, true, cx)),
                );
                let open_light = button(
                    SharedString::from(format!("open-menu-light-{menu_id}")),
                    theme,
                    loc::t("Light"),
                    ButtonVariant::Secondary,
                    cx.listener(move |this, _, _, cx| this.open_live_menu(menu_id, false, cx)),
                );
                let item_count = menu
                    .entries
                    .iter()
                    .filter(|entry| !matches!(entry, MenuEntry::Separator))
                    .count();
                cards.push(
                    div()
                        .id(SharedString::from(format!("menu-card-{menu_id}")))
                        .w_full()
                        .p(px(14.0))
                        .rounded(px(10.0))
                        .bg(rgba(theme.surface))
                        .border_1()
                        .border_color(rgba(theme.border))
                        .flex()
                        .flex_col()
                        .gap(px(10.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .flex()
                                        .items_baseline()
                                        .gap(px(8.0))
                                        .child(
                                            div()
                                                .text_size(px(14.0))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(rgba(theme.text_primary))
                                                .child(menu.title.clone()),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.0))
                                                .text_color(rgba(theme.text_secondary))
                                                .child(item_count.to_string()),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.0))
                                        .child(open_dark)
                                        .child(open_light),
                                ),
                        )
                        .child(flush_dual_stage(dark_popup, light_popup, 140.0, 18.0))
                        .into_any_element(),
                );
            }
        }
        self.menu_catalog_cache = menu_bundle;
        if cards.is_empty() {
            return empty_filter_state(theme);
        }
        div()
            .flex()
            .flex_col()
            .gap(px(WIDGET_CARD_GAP))
            .child(polarity_column_legend(theme))
            .children(cards)
            .into_any_element()
    }
}

impl gpui::Render for PreviewStudioView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = UiTheme::new(self.shell_is_dark);
        let counts = self.tab_counts();
        let active_idx = PreviewTab::ALL
            .iter()
            .position(|tab| *tab == self.tab)
            .unwrap_or(0);
        let active_count = counts[active_idx];
        let nav_items: Vec<AnyElement> = PreviewTab::ALL
            .into_iter()
            .enumerate()
            .map(|(idx, tab)| {
                let active = self.tab == tab;
                let count = counts[idx];
                div()
                    .id(SharedString::from(tab.id()))
                    .cursor_pointer()
                    .h(px(34.0))
                    .px(px(10.0))
                    .rounded(px(6.0))
                    .bg(rgba(if active {
                        theme.surface_hover
                    } else {
                        0x0000_0000
                    }))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.tab = tab;
                            this.scroll.set_offset(gpui::point(px(0.0), px(0.0)));
                            cx.notify();
                        }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .child(icon_glyph(
                                tab.glyph(),
                                13.0,
                                if active {
                                    theme.text_primary
                                } else {
                                    theme.text_secondary
                                },
                            ))
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .font_weight(if active {
                                        gpui::FontWeight::MEDIUM
                                    } else {
                                        gpui::FontWeight::NORMAL
                                    })
                                    .text_color(rgba(if active {
                                        theme.text_primary
                                    } else {
                                        theme.text_secondary
                                    }))
                                    .child(tab.label()),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgba(theme.text_secondary))
                            .child(count.to_string()),
                    )
                    .into_any_element()
            })
            .collect();

        let scale_owner = cx.entity().downgrade();
        let scale_switch = segmented_track(
            &theme,
            vec![
                segmented_item(
                    &theme,
                    self.shell_is_dark,
                    loc::t("DockScale"),
                    self.scale_focus.clone(),
                    scale_index(self.scale),
                    [
                        ("scale-1", "1.0x"),
                        ("scale-15", "1.5x"),
                        ("scale-2", "2.0x"),
                    ],
                    move |idx, _, cx| {
                        let _ = scale_owner.update(cx, |this, cx| {
                            this.set_scale(PREVIEW_SCALES[idx.min(PREVIEW_SCALES.len() - 1)], cx);
                        });
                    },
                )
                .into_any_element(),
            ],
        );
        let locale_buttons: Vec<AnyElement> = PREVIEW_LOCALES
            .into_iter()
            .map(|code| {
                let active = self.locale.eq_ignore_ascii_case(code);
                div()
                    .id(SharedString::from(format!("locale-{code}")))
                    .cursor_pointer()
                    .h(px(28.0))
                    .px(px(8.0))
                    .rounded(px(6.0))
                    .bg(rgba(if active {
                        theme.surface_hover
                    } else {
                        0x0000_0000
                    }))
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| this.set_locale(code, cx)),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .font_weight(if active {
                                gpui::FontWeight::MEDIUM
                            } else {
                                gpui::FontWeight::NORMAL
                            })
                            .text_color(rgba(if active {
                                theme.text_primary
                            } else {
                                theme.text_secondary
                            }))
                            .child(code),
                    )
                    .into_any_element()
            })
            .collect();

        let filter_focused = self.filter_focus.is_focused(window);
        let filter_box = div()
            .id("preview-filter")
            .track_focus(&self.filter_focus)
            .w(px(260.0))
            .h(px(34.0))
            .px(px(10.0))
            .rounded(px(8.0))
            .bg(rgba(theme.surface))
            .border_1()
            .border_color(rgba(if filter_focused {
                theme.accent
            } else {
                theme.border
            }))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.filter_focus.focus(window, cx);
                }),
            )
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                this.handle_filter_key(event, cx);
            }))
            .child(icon_glyph("\u{E721}", 12.0, theme.text_secondary))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_size(px(12.0))
                    .text_color(rgba(if self.filter.is_empty() {
                        theme.text_secondary
                    } else {
                        theme.text_primary
                    }))
                    .child(if self.filter.is_empty() {
                        loc::t("DropdownSearchPlaceholder").to_owned()
                    } else {
                        self.filter.clone()
                    }),
            )
            .when(!self.filter.is_empty(), |box_el| {
                box_el.child(
                    div()
                        .id("preview-filter-clear")
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.filter.clear();
                                cx.notify();
                            }),
                        )
                        .child(icon_glyph("\u{E711}", 10.0, theme.text_secondary)),
                )
            });

        let show_scale_switch = self.tab == PreviewTab::Flyouts;
        let widget_controls = (self.tab == PreviewTab::Widgets).then(|| {
            let state_owner = cx.entity().downgrade();
            let state_switch = segmented_track(
                &theme,
                vec![
                    segmented_item(
                        &theme,
                        self.shell_is_dark,
                        loc::t("WidgetDetailState"),
                        self.state_focus.clone(),
                        self.interaction as usize,
                        PreviewStateKind::ALL
                            .into_iter()
                            .enumerate()
                            .map(|(idx, st)| (format!("state-{idx}"), st.label())),
                        move |idx, _, cx| {
                            let _ = state_owner.update(cx, |this, cx| {
                                this.set_interaction(
                                    PreviewStateKind::ALL[idx.min(PreviewStateKind::ALL.len() - 1)],
                                    cx,
                                );
                            });
                        },
                    )
                    .into_any_element(),
                ],
            );
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(10.0))
                .child(toolbar_divider(&theme))
                .child(state_switch)
        });

        let body = match self.tab {
            PreviewTab::Widgets => self.render_widgets_tab(&theme, window, cx),
            PreviewTab::Flyouts => self.render_flyouts_tab(&theme, cx),
            PreviewTab::DynamicIsland => self.render_island_tab(&theme, cx),
            PreviewTab::Settings => self.render_settings_tab(&theme, cx),
            PreviewTab::ContextMenus => self.render_menus_tab(&theme, cx),
        };
        let rtl = loc::direction().is_rtl();

        div()
            .size_full()
            .bg(rgba(theme.canvas_bg))
            .flex()
            .child(
                div()
                    .w(px(SIDEBAR_W))
                    .flex_shrink_0()
                    .h_full()
                    .bg(rgba(theme.sidebar_bg))
                    .border_r_1()
                    .border_color(rgba(theme.border))
                    .p(px(14.0))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
                            .px(px(10.0))
                            .py(px(6.0))
                            .text_size(px(13.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgba(theme.text_primary))
                            .child("Preview Studio"),
                    )
                    .child(div().h(px(1.0)).my(px(4.0)).bg(rgba(theme.separator)))
                    .child(div().flex().flex_col().gap(px(3.0)).children(nav_items))
                    .when(!self.status.is_empty(), |side| {
                        side.child(
                            div()
                                .mt_auto()
                                .p(px(9.0))
                                .rounded(px(9.0))
                                .bg(rgba(theme.destructive_soft))
                                .border_1()
                                .border_color(rgba(theme.destructive))
                                .text_size(px(11.0))
                                .text_color(rgba(theme.destructive))
                                .child(self.status.clone()),
                        )
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .px(px(22.0))
                            .py(px(14.0))
                            .bg(rgba(theme.sidebar_bg))
                            .border_b_1()
                            .border_color(rgba(theme.border))
                            .flex()
                            .flex_col()
                            .gap(px(12.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(12.0))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(8.0))
                                            .child(
                                                div()
                                                    .text_size(px(16.0))
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(rgba(theme.text_primary))
                                                    .child(self.tab.label()),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(12.0))
                                                    .text_color(rgba(theme.text_secondary))
                                                    .child(active_count.to_string()),
                                            ),
                                    )
                                    .child(filter_box),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(10.0))
                                    .when(show_scale_switch, |row| {
                                        row.child(scale_switch).child(toolbar_divider(&theme))
                                    })
                                    .child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .items_center()
                                            .gap(px(6.0))
                                            .children(locale_buttons),
                                    )
                                    .when_some(widget_controls, gpui::ParentElement::child),
                            ),
                    )
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .child(
                                div()
                                    .id("preview-studio-scroll")
                                    .size_full()
                                    .overflow_y_scroll()
                                    .track_scroll(&self.scroll)
                                    .on_scroll(cx.listener(|this, _, _, cx| {
                                        this.schedule_scroll_sync(cx);
                                    }))
                                    .on_mouse_up(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            this.schedule_scroll_sync(cx);
                                        }),
                                    )
                                    .p(px(22.0))
                                    .pr(px(30.0))
                                    .child(body),
                            )
                            .child(
                                div()
                                    .id("preview-studio-scrollbar")
                                    .absolute()
                                    .top(px(6.0))
                                    .bottom(px(6.0))
                                    .w(px(12.0))
                                    .when(!rtl, |el| el.right(px(2.0)))
                                    .when(rtl, |el| el.left(px(2.0)))
                                    .flex()
                                    .justify_center()
                                    .child(self.render_scrollbar_thumb(cx)),
                            ),
                    ),
            )
    }
}

fn row_is_visible(row_top: f32, row_height: f32, view_top: f32, view_bottom: f32) -> bool {
    row_top + row_height >= view_top && row_top <= view_bottom
}

fn compact_stage_pair(
    dark_content: AnyElement,
    light_content: AnyElement,
    height: f32,
) -> AnyElement {
    div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(2.0))
        .rounded(px(6.0))
        .overflow_hidden()
        .child(flat_stage_cell(DARK_STAGE_BG, height, 6.0, dark_content))
        .child(flat_stage_cell(LIGHT_STAGE_BG, height, 6.0, light_content))
        .into_any_element()
}

fn top_stage_pair(dark_content: AnyElement, light_content: AnyElement, height: f32) -> AnyElement {
    div()
        .w_full()
        .flex()
        .items_start()
        .gap(px(2.0))
        .rounded(px(6.0))
        .overflow_hidden()
        .child(top_stage_cell(DARK_STAGE_BG, height, 6.0, dark_content))
        .child(top_stage_cell(LIGHT_STAGE_BG, height, 6.0, light_content))
        .into_any_element()
}

fn top_stage_cell(bg: u32, height: f32, pad: f32, content: AnyElement) -> AnyElement {
    div()
        .flex_1()
        .min_w_0()
        .h(px(height))
        .px(px(pad))
        .bg(rgba(bg))
        .flex()
        .items_start()
        .justify_center()
        .overflow_hidden()
        .child(content)
        .into_any_element()
}

fn spec_strip_label(label: &'static str, theme: &UiTheme) -> AnyElement {
    div()
        .text_size(px(11.0))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(rgba(theme.text_secondary))
        .child(label)
        .into_any_element()
}

fn flat_stage_cell(bg: u32, height: f32, pad: f32, content: AnyElement) -> AnyElement {
    div()
        .flex_1()
        .min_w_0()
        .h(px(height))
        .px(px(pad))
        .bg(rgba(bg))
        .flex()
        .items_center()
        .justify_center()
        .overflow_hidden()
        .child(content)
        .into_any_element()
}

fn flush_dual_stage(
    dark_content: AnyElement,
    light_content: AnyElement,
    min_h: f32,
    pad: f32,
) -> AnyElement {
    div()
        .w_full()
        .flex()
        .items_stretch()
        .gap(px(2.0))
        .rounded(px(6.0))
        .overflow_hidden()
        .child(stage_pane(DARK_STAGE_BG, min_h, pad, dark_content))
        .child(stage_pane(LIGHT_STAGE_BG, min_h, pad, light_content))
        .into_any_element()
}

fn polarity_column_legend(theme: &UiTheme) -> AnyElement {
    div()
        .w_full()
        .px(px(2.0))
        .flex()
        .items_center()
        .justify_end()
        .child(
            div()
                .text_size(px(11.0))
                .text_color(rgba(theme.text_secondary))
                .child(format!("{} / {}", loc::t("Dark"), loc::t("Light"))),
        )
        .into_any_element()
}

fn stage_pane(bg: u32, min_h: f32, pad: f32, content: AnyElement) -> AnyElement {
    div()
        .flex_1()
        .min_w_0()
        .min_h(px(min_h))
        .p(px(pad))
        .overflow_hidden()
        .bg(rgba(bg))
        .flex()
        .items_center()
        .justify_center()
        .child(content)
        .into_any_element()
}

fn category_tab_item(
    id: impl Into<SharedString>,
    label: &'static str,
    count: usize,
    active: bool,
    theme: &UiTheme,
    on_click: impl Fn(&gpui::MouseDownEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    div()
        .id(id.into())
        .cursor_pointer()
        .pb(px(8.0))
        .border_b_2()
        .border_color(rgba(if active { theme.accent } else { 0x0000_0000 }))
        .flex()
        .items_center()
        .gap(px(5.0))
        .on_mouse_down(MouseButton::Left, on_click)
        .child(
            div()
                .text_size(px(12.0))
                .font_weight(if active {
                    gpui::FontWeight::MEDIUM
                } else {
                    gpui::FontWeight::NORMAL
                })
                .text_color(rgba(if active {
                    theme.text_primary
                } else {
                    theme.text_secondary
                }))
                .child(label),
        )
        .child(
            div()
                .text_size(px(11.0))
                .text_color(rgba(theme.text_secondary))
                .child(count.to_string()),
        )
        .into_any_element()
}

fn toolbar_divider(theme: &UiTheme) -> AnyElement {
    div()
        .w(px(1.0))
        .h(px(20.0))
        .bg(rgba(theme.separator))
        .into_any_element()
}

fn loading_surface_element(width: f32, height: f32, is_dark: bool) -> AnyElement {
    let (bg, border) = if is_dark {
        (0x1b1e_28ff, 0x2a2f_3cff)
    } else {
        (0xe2e5_ecff, 0xcfd4_dfff)
    };
    div()
        .w(px(width))
        .h(px(height))
        .rounded(px(8.0))
        .bg(rgba(bg))
        .border_1()
        .border_color(rgba(border))
        .into_any_element()
}

fn empty_filter_state(theme: &UiTheme) -> AnyElement {
    div()
        .p(px(32.0))
        .rounded(px(12.0))
        .bg(rgba(theme.surface))
        .border_1()
        .border_color(rgba(theme.border))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(8.0))
        .child(icon_glyph("\u{E721}", 20.0, theme.text_secondary))
        .child(
            div()
                .text_size(px(13.0))
                .text_color(rgba(theme.text_secondary))
                .child(loc::t("SettingsSearchEmpty")),
        )
        .into_any_element()
}

/// Uniformly fits a `(src_w, src_h)` raster buffer inside `(max_w, max_h)` without
/// upscaling or distorting its aspect ratio (`scaleX == scaleY`).
fn fit_size_uniform(src_w: f32, src_h: f32, max_w: f32, max_h: f32) -> (f32, f32) {
    let sw = src_w.max(1.0);
    let sh = src_h.max(1.0);
    let mw = max_w.max(1.0);
    let mh = max_h.max(1.0);
    let fit = (mw / sw).min(mh / sh).min(1.0);
    ((sw * fit).max(1.0), (sh * fit).max(1.0))
}

fn surface_image_element(
    cached: &CachedSurface,
    max_w: f32,
    max_h: f32,
    theme: &UiTheme,
) -> AnyElement {
    match &cached.image {
        Some(image) => {
            let (w, h) = fit_size_uniform(cached.width, cached.height, max_w, max_h);
            let src_w = cached.width;
            let src_h = cached.height;
            let img = image.clone();
            gpui::canvas(
                |_, _, _| (),
                move |bounds, (), window, _| {
                    // Also clamp uniformly to laid-out bounds so wide 2.0x chips
                    // (such as OpenCode) shrink proportionally instead of clipping.
                    let (pw, ph) = fit_size_uniform(
                        src_w,
                        src_h,
                        f32::from(bounds.size.width).min(w),
                        f32::from(bounds.size.height).min(h),
                    );
                    let rect = Bounds::centered_at(bounds.center(), size(px(pw), px(ph)));
                    let _ = window.paint_image(
                        rect,
                        rect,
                        gpui::Corners::default(),
                        img.clone(),
                        0,
                        false,
                    );
                },
            )
            .w(px(w))
            .max_w_full()
            .h(px(h))
            .max_h_full()
            .into_any_element()
        }
        None => div()
            .text_size(px(12.0))
            .text_color(rgba(theme.text_secondary))
            .child(loc::t("PreviewUnavailable"))
            .into_any_element(),
    }
}

fn active_monitor_anchor() -> (i32, i32) {
    let monitors = opentaskbar_platform::monitors::enumerate_display_monitors();
    let Some(monitor) = monitors
        .iter()
        .find(|m| m.is_primary)
        .or_else(|| monitors.first())
    else {
        return (640, 680);
    };
    let cx = (monitor.left + monitor.right) / 2;
    let cy = monitor.bottom - 120;
    (cx, cy)
}

/// Launches the standalone GPUI Preview Studio window.
pub fn run_preview_studio(initial: DockSettings, options: PreviewStudioOptions) {
    let _teardown_guard = SettingsTeardownGuard;
    opentaskbar_core::log::info("PreviewStudio: startup requested");
    let platform = match gpui_platform_windows::WindowsPlatform::new(false) {
        Ok(platform) => platform,
        Err(error) => {
            opentaskbar_core::log::error(format!(
                "PreviewStudio: failed to initialize Windows platform: {error:#}"
            ));
            return;
        }
    };
    gpui::Application::with_platform(std::rc::Rc::new(platform))
        .with_assets(fonts::EmbeddedAssets)
        .run(move |cx: &mut App| {
            let _ = fonts::load_bundled_fonts(cx);
            plainui::components::text_input::bind_keys(cx);
            let display_bounds: Vec<Bounds<gpui::Pixels>> =
                cx.displays().into_iter().map(|d| d.bounds()).collect();
            let primary_bounds = cx.primary_display().map(|d| d.bounds());
            let work = crate::window_chrome::active_work_area(&display_bounds, primary_bounds);
            let desired = match work {
                Some(work) => size(
                    work.size.width.min(px(STUDIO_DEFAULT_W)),
                    work.size.height.min(px(STUDIO_DEFAULT_H)),
                ),
                None => size(px(STUDIO_DEFAULT_W), px(STUDIO_DEFAULT_H)),
            };
            let bounds = match work {
                Some(work) => Bounds::centered_at(work.center(), desired),
                None => Bounds::centered(None, desired, cx),
            };
            let window_options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(STUDIO_MIN_W), px(STUDIO_MIN_H))),
                window_background: WindowBackgroundAppearance::Opaque,
                is_resizable: true,
                titlebar: Some(TitlebarOptions {
                    title: Some("OpenTaskbar Preview Studio".into()),
                    appears_transparent: false,
                    traffic_light_position: None,
                }),
                ..Default::default()
            };
            let opened = cx.open_window(window_options, move |_window, cx| {
                cx.new(|cx| PreviewStudioView::new(initial.clone(), options.clone(), cx))
            });
            cx.spawn(async move |cx| {
                let result = opened.await;
                cx.update(|cx| match result {
                    Ok(_) => {
                        opentaskbar_core::log::info("PreviewStudio: window created");
                        cx.activate(true);
                    }
                    Err(error) => {
                        opentaskbar_core::log::error(format!(
                            "PreviewStudio: window creation failed: {error}"
                        ));
                        cx.quit();
                    }
                });
            })
            .detach();
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_preview_tab_accepts_known_names_and_defaults_to_widgets() {
        assert_eq!(PreviewTab::from_cli(None), PreviewTab::Widgets);
        assert_eq!(PreviewTab::from_cli(Some("widgets")), PreviewTab::Widgets);
        assert_eq!(PreviewTab::from_cli(Some("flyouts")), PreviewTab::Flyouts);
        assert_eq!(
            PreviewTab::from_cli(Some("dynamic-island")),
            PreviewTab::DynamicIsland
        );
        assert_eq!(
            PreviewTab::from_cli(Some("island")),
            PreviewTab::DynamicIsland
        );
        assert_eq!(PreviewTab::from_cli(Some("settings")), PreviewTab::Settings);
        assert_eq!(
            PreviewTab::from_cli(Some("context-menus")),
            PreviewTab::ContextMenus
        );
        assert_eq!(PreviewTab::from_cli(Some("unknown")), PreviewTab::Widgets);
    }

    #[test]
    fn unpremultiply_bgra_restores_straight_alpha_channels() {
        // 50% alpha white premultiplied -> B=128, G=128, R=128, A=128
        let img = unpremultiply_bgra(1, 1, vec![128, 128, 128, 128]).expect("valid buffer");
        assert_eq!(img.get_pixel(0, 0).0, [255, 255, 255, 128]);
        assert!(unpremultiply_bgra(2, 2, vec![0; 4]).is_none());
    }

    #[test]
    fn flyout_catalog_builds_non_empty_specs_for_both_themes() {
        let settings = DockSettings::default();
        for is_dark in [true, false] {
            let items = deterministic_flyout_catalog(&settings, is_dark);
            assert!(items.len() >= 12);
            for item in items {
                assert!(
                    !item.spec.blocks.is_empty(),
                    "flyout {} had no blocks (dark={is_dark})",
                    item.id
                );
            }
        }
    }

    #[test]
    fn context_menu_catalog_covers_all_surfaces_with_entries() {
        let menus = context_menu_catalog();
        assert_eq!(menus.len(), 6);
        for menu in menus {
            assert!(
                !menu.entries.is_empty(),
                "context menu {} had no entries",
                menu.id
            );
        }
    }

    #[test]
    fn cache_key_distinguishes_theme_scale_locale_chrome_and_state() {
        let base = RenderCacheKey {
            surface: PreviewTab::Widgets,
            id: "clock".to_owned(),
            variant: "Original".to_owned(),
            is_dark: true,
            scale_bits: 1.0_f32.to_bits(),
            locale: "en-US".to_owned(),
            chrome: 0,
            interaction: 0,
        };
        let mut light = base.clone();
        light.is_dark = false;
        let mut scaled = base.clone();
        scaled.scale_bits = 2.0_f32.to_bits();
        let mut localized = base.clone();
        localized.locale = "tr-TR".to_owned();
        let mut chrome = base.clone();
        chrome.chrome = 1;
        let mut hovered = base.clone();
        hovered.interaction = 1;
        assert_ne!(base, light);
        assert_ne!(base, scaled);
        assert_ne!(base, localized);
        assert_ne!(base, chrome);
        assert_ne!(base, hovered);
    }

    #[test]
    fn filter_matches_case_insensitively_on_label_and_id() {
        assert!(matches_filter("", &["clock", "Original"]));
        assert!(matches_filter("CLK", &["clk_widget", "Original"]));
        assert!(matches_filter("orig", &["clock", "Original"]));
        assert!(!matches_filter("weather", &["clock", "Original"]));
    }

    #[test]
    fn widget_categories_classify_known_widgets() {
        assert_eq!(
            WidgetCategory::for_widget("clock"),
            WidgetCategory::TimeWeather
        );
        assert_eq!(
            WidgetCategory::for_widget("weather"),
            WidgetCategory::TimeWeather
        );
        assert_eq!(
            WidgetCategory::for_widget("dayprogress"),
            WidgetCategory::TimeWeather
        );
        assert_eq!(WidgetCategory::for_widget("stats"), WidgetCategory::System);
        assert_eq!(
            WidgetCategory::for_widget("media"),
            WidgetCategory::MediaControls
        );
        assert_eq!(
            WidgetCategory::for_widget("aiusage_claude"),
            WidgetCategory::Ai
        );
        assert_eq!(
            WidgetCategory::for_widget("dev_github_activity"),
            WidgetCategory::Developer
        );
        assert_eq!(
            WidgetCategory::for_widget("crypto"),
            WidgetCategory::Finance
        );
        assert_eq!(
            WidgetCategory::for_widget("todo"),
            WidgetCategory::Productivity
        );
        assert_eq!(
            WidgetCategory::for_widget("custom:preview-test"),
            WidgetCategory::Custom
        );
    }

    #[test]
    fn display_labels_expand_compact_identifiers() {
        assert_eq!(format_display_label("quicksettings"), "Quick Settings");
        assert_eq!(
            format_display_label("bluetoothbattery"),
            "Bluetooth Battery"
        );
        assert_eq!(format_display_label("dayprogress"), "Day Progress");
        assert_eq!(format_display_label("aiusage_claude"), "AI Claude");
        assert_eq!(format_display_label("custom:preview-test"), "Custom Widget");
    }

    #[test]
    fn display_labels_preserve_official_brand_casing() {
        assert_eq!(format_display_label("social_youtube"), "YouTube");
        assert_eq!(format_display_label("dev_datafast"), "DataFast");
        assert_eq!(format_display_label("dev_leetcode"), "LeetCode");
        assert_eq!(
            format_display_label("dev_github_notifications"),
            "GitHub Notifications"
        );
        assert_eq!(
            format_display_label("dev_github_overview"),
            "GitHub Overview"
        );
        assert_eq!(format_display_label("aiusage_opencode"), "AI OpenCode");
        assert_eq!(format_display_label("aiusage_openrouter"), "AI OpenRouter");
        assert_eq!(format_display_label("aiusage_deepseek"), "AI DeepSeek");
    }

    #[test]
    fn island_preview_catalog_matches_builtin_registry() {
        let preview_ids = island_preview_ids();
        let registry_ids: Vec<&'static str> = widgets::registry::builtin_catalog_ids().collect();
        assert_eq!(preview_ids, registry_ids);
        assert_eq!(preview_ids.len(), 62);
    }

    #[test]
    fn fit_size_uniform_preserves_aspect_ratio_and_prevents_clipping() {
        let cases = [
            ("horizontal_card", 420.0, 180.0, 440.0, 320.0),
            ("vertical_card", 220.0, 480.0, 440.0, 320.0),
            ("square_card", 260.0, 260.0, 200.0, 150.0),
            ("wide_pill", 320.0, 38.0, 180.0, 44.0),
            ("narrow_widget", 44.0, 38.0, 240.0, 40.0),
            ("opencode_2x_in_narrow_cell", 432.0, 76.0, 360.0, 90.0),
            ("scaled_1_5x", 270.0, 57.0, 240.0, 80.0),
        ];
        for (name, sw, sh, mw, mh) in cases {
            let (fw, fh) = fit_size_uniform(sw, sh, mw, mh);
            assert!(fw <= mw + 0.001, "{name}: width {fw} exceeds {mw}");
            assert!(fh <= mh + 0.001, "{name}: height {fh} exceeds {mh}");
            let src_ratio = sw / sh;
            let dst_ratio = fw / fh;
            assert!(
                (src_ratio - dst_ratio).abs() < 0.01,
                "{name}: aspect ratio distorted ({src_ratio} vs {dst_ratio})"
            );
        }
        // Small surfaces must never be upscaled.
        assert_eq!(fit_size_uniform(120.0, 38.0, 400.0, 200.0), (120.0, 38.0));
    }

    #[test]
    fn surface_cache_evicts_oldest_entries_beyond_capacity() {
        let mut cache = SurfaceCache::new(2);
        let make_key = |id: &str| RenderCacheKey {
            surface: PreviewTab::Widgets,
            id: id.to_owned(),
            variant: "Original".to_owned(),
            is_dark: true,
            scale_bits: 1.0_f32.to_bits(),
            locale: "en-US".to_owned(),
            chrome: 0,
            interaction: 0,
        };
        let make_surface = |w: f32| CachedSurface {
            width: w,
            height: 32.0,
            image: None,
        };
        let k1 = make_key("a");
        let k2 = make_key("b");
        let k3 = make_key("c");
        cache.insert(k1.clone(), make_surface(10.0));
        cache.insert(k2.clone(), make_surface(20.0));
        assert_eq!(cache.len(), 2);
        cache.insert(k3.clone(), make_surface(30.0));
        assert_eq!(cache.len(), 2);
        assert!(cache.get(&k1).is_none());
        assert!(cache.get(&k2).is_some());
        assert!(cache.get(&k3).is_some());
    }

    #[test]
    fn row_is_visible_respects_overscan_window() {
        assert!(!row_is_visible(0.0, 84.0, 200.0, 800.0));
        assert!(row_is_visible(140.0, 84.0, 200.0, 800.0));
        assert!(row_is_visible(750.0, 84.0, 200.0, 800.0));
        assert!(!row_is_visible(850.0, 84.0, 200.0, 800.0));
    }

    #[test]
    fn group_widget_samples_deduplicates_and_preserves_order() {
        let settings = DockSettings::default();
        let samples = crate::appearance_samples(&settings, true);
        let groups = group_widget_samples(&samples);
        assert!(!groups.is_empty());
        assert!(groups.len() < samples.len());
        let total_variants: usize = groups.iter().map(|g| g.sample_indices.len()).sum();
        assert_eq!(total_variants, samples.len());
        let unique_ids: std::collections::HashSet<&str> =
            groups.iter().map(|g| g.widget.as_str()).collect();
        assert_eq!(unique_ids.len(), groups.len());
        for group in &groups {
            assert_ne!(group.sample_indices, [] as [usize; 0]);
            for &idx in &group.sample_indices {
                assert_eq!(samples[idx].widget, group.widget);
            }
        }
    }

    #[test]
    fn estimate_widget_card_height_grows_with_variant_rows() {
        let h1 = estimate_widget_card_height(1, 4);
        let h4 = estimate_widget_card_height(4, 4);
        let h5 = estimate_widget_card_height(5, 4);
        let h9 = estimate_widget_card_height(9, 4);
        assert!((h1 - h4).abs() < f32::EPSILON);
        assert!(h5 > h4);
        assert!(h9 > h5);
        assert_eq!(variant_columns_for_width(120.0), 4);
        assert_eq!(variant_columns_for_width(160.0), 4);
        assert_eq!(variant_columns_for_width(161.0), 2);
        assert!(estimate_widget_card_height(4, 2) > estimate_widget_card_height(4, 4));
    }

    #[test]
    fn group_flyout_items_groups_related_variants_and_preserves_order() {
        let settings = DockSettings::default();
        let items = deterministic_flyout_catalog(&settings, true);
        assert_eq!(items.len(), 50);
        for required in [
            "quicksettings",
            "currency",
            "crypto",
            "stockmarket",
            "keyboard",
            "quicknotes",
            "todo",
            "filedrop",
            "clipboardhistory",
            "stickynotes",
            "gitstatus",
            "githubactivity",
            "email",
            "social_youtube",
            "dev_linear",
            "dev_github_activity",
            "dev_github_overview",
            "dev_leetcode",
        ] {
            assert!(
                items.iter().any(|item| item.id == required),
                "missing flyout preview {required}"
            );
        }
        let groups = group_flyout_items(&items);
        assert!(groups.len() < items.len());
        let total: usize = groups.iter().map(|g| g.items.len()).sum();
        assert_eq!(total, items.len());
        let wireless = groups
            .iter()
            .find(|g| g.id == "wireless-battery")
            .expect("wireless battery group");
        assert_eq!(wireless.items.len(), 2);
        let period = groups
            .iter()
            .find(|g| g.id == "period-progress")
            .expect("period progress group");
        assert_eq!(period.items.len(), 4);
    }

    #[test]
    fn clock_filter_excludes_unrelated_widgets() {
        let settings = DockSettings::default();
        let samples = crate::appearance_samples(&settings, true);
        let matching_widgets: std::collections::BTreeSet<&str> = samples
            .iter()
            .filter(|sample| {
                let look_title = loc::t(sample.look);
                let display_title = format_display_label(&sample.widget);
                let category_label = WidgetCategory::for_widget(&sample.widget).label();
                let descriptor = widgets::registry::widget_descriptor(&sample.widget);
                let english_name = descriptor.as_ref().map_or("", |d| d.name.as_ref());
                matches_filter(
                    "clock",
                    &[
                        &sample.widget,
                        &display_title,
                        english_name,
                        look_title,
                        category_label,
                    ],
                )
            })
            .map(|s| s.widget.as_str())
            .collect();
        assert!(matching_widgets.contains("clock"));
        assert!(!matching_widgets.contains("crypto"));
        assert!(!matching_widgets.contains("aiusage_opencode"));
        assert!(!matching_widgets.contains("dev_linear"));
        assert!(
            matching_widgets.len() <= 3,
            "clock filter over-matched: {matching_widgets:?}"
        );
    }
}
