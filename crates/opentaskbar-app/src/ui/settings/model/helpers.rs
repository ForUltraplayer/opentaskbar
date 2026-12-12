// Legacy lint debt in this module; new code must satisfy the workspace lints.
#![allow(clippy::ref_as_ptr)]
// Legacy Win32/DirectComposition/GPUI FFI glue; new unsafe blocks must carry SAFETY comments.
#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
// Legacy lint debt in this module; new code must satisfy the workspace lints.
#![allow(
    clippy::map_unwrap_or,
    clippy::redundant_closure_for_method_calls,
    clippy::struct_excessive_bools
)]
use crate::ui::settings::*;

pub const SETTINGS_ARG: &str = "--settings";
pub const RELOAD_MSG_NAME: &str = "OpenTaskBarReloadSettings";

/// The settings window is a fixed-size dialog: both bounds and minimum size use these values,
/// and `WindowOptions::is_resizable` is false, so no resize handle is rendered.
pub const WIN_W: f32 = 1040.0;
pub const WIN_H: f32 = 740.0;
pub const SIDEBAR_BREAKPOINT: f32 = 900.0;
pub const SETTINGS_COMPACT_CONTENT_BREAKPOINT: f32 = 720.0;
pub const SIDEBAR_WIDTH: f32 = 244.0;
pub const SIDEBAR_ICON_RAIL_WIDTH: f32 = 56.0;
pub const WIDGET_COLUMNS_BREAKPOINT: f32 = 520.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SettingsLayoutMode {
    FullSidebar,
    IconRail,
    CompactIconRail,
}

pub(crate) fn settings_layout_mode(width: f32) -> SettingsLayoutMode {
    if !width.is_finite() || width >= SIDEBAR_BREAKPOINT {
        SettingsLayoutMode::FullSidebar
    } else if width >= SETTINGS_COMPACT_CONTENT_BREAKPOINT {
        SettingsLayoutMode::IconRail
    } else {
        SettingsLayoutMode::CompactIconRail
    }
}

/// Focus timer bounds exposed for the Widgets page steppers and their regression tests.
pub const FOCUS_MINUTES_MAX: i32 = 90;
pub const FOCUS_BREAK_MINUTES_MAX: i32 = 30;
pub const FOCUS_SESSIONS_MAX: i32 = 8;

actions!(settings_navigation, [TabNext, TabPrevious]);
actions!(settings_panels, [CloseWidgetPanel]);

pub fn preview_meter_fill_width(ratio: f32, width: f32) -> Option<f32> {
    (ratio.is_finite() && width.is_finite() && width >= 0.0).then(|| ratio.clamp(0.0, 1.0) * width)
}

pub fn set_border_thickness(settings: &mut DockSettings, surface: usize, value: f64) {
    let value = value.clamp(0.0, 8.0);
    match surface {
        0 => settings.dock_border_thickness = value,
        1 => settings.menu_border_thickness = value,
        2 => settings.widget_border_thickness = value,
        _ => settings.settings_border_thickness = value,
    }
}

/// Parses `#RRGGBB` / `RRGGBB` / `#AARRGGBB` / `AARRGGBB` into the `0xRRGGBBAA` `u32`
/// used by GPUI `rgba()`.
pub fn parse_hex_color(value: &str) -> Option<u32> {
    let hex = value.trim().trim_start_matches('#');
    if !matches!(hex.len(), 6 | 8) {
        return None;
    }
    TokenRgba::from_hex(value).map(TokenRgba::to_gpui)
}

/// Settings runs in its own `--settings` process so GPUI memory is released when the window
/// closes. Keep the children so dock shutdown can close them too (`CloseForShutdown` parity).
pub static SETTINGS_CHILDREN: Mutex<Vec<std::process::Child>> = Mutex::new(Vec::new());

pub fn spawn_settings_window() {
    spawn_settings_window_for_section(None);
}

/// Spawns (or focuses) the Settings window, optionally navigating straight to `section`.
pub fn spawn_settings_window_for_section(
    section: Option<opentaskbar_core::external_command::SettingsSection>,
) {
    // Single-instance Settings: focus the live window instead of starting a second process.
    // (The `--settings` process also holds a named mutex, so a racing launch still dedups.)
    if window_chrome::focus_existing_settings_window() {
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        opentaskbar_core::log::error("Cannot open Settings: current_exe failed.");
        return;
    };
    let mut cmd = std::process::Command::new(exe);
    cmd.arg(SETTINGS_ARG);
    if let Some(section) = section {
        cmd.arg(opentaskbar_core::external_command::CLI_SETTINGS_SECTION_ARG)
            .arg(section.slug());
    }
    match cmd.spawn() {
        Ok(child) => {
            if let Ok(mut children) = SETTINGS_CHILDREN.lock() {
                // Drop exited children: a reused PID must never receive our WM_CLOSE.
                children.retain_mut(|existing| matches!(existing.try_wait(), Ok(None)));
                children.push(child);
            }
        }
        Err(error) => opentaskbar_core::log::error(format!("Cannot open Settings: {error}")),
    }
}

/// Maps a parsed external-command [`SettingsSection`] onto the matching Settings UI page.
#[must_use]
pub const fn settings_page_for_section(
    section: opentaskbar_core::external_command::SettingsSection,
) -> SettingsPage {
    use opentaskbar_core::external_command::SettingsSection;
    match section {
        SettingsSection::Dock => SettingsPage::Dock,
        SettingsSection::Animations => SettingsPage::Animations,
        SettingsSection::Widgets => SettingsPage::Widgets,
        SettingsSection::DynamicIsland => SettingsPage::DynamicIsland,
        SettingsSection::Displays => SettingsPage::Displays,
        SettingsSection::Themes => SettingsPage::Themes,
        SettingsSection::AiAccounts => SettingsPage::AiAccounts,
        // Shortcuts is a section inside Preferences now; the `shortcuts` slug
        // stays as a deep-link alias so existing links keep landing somewhere useful.
        SettingsSection::Shortcuts => SettingsPage::Preferences,
        SettingsSection::Preferences => SettingsPage::Preferences,
        SettingsSection::About => SettingsPage::About,
    }
}

/// Posts WM_CLOSE to the Settings windows spawned by this dock. Called after the dock message
/// loop ends, so quitting from the taskbar cannot leave a stray Settings window/process behind.
pub fn close_spawned_settings_windows() {
    let Ok(mut children) = SETTINGS_CHILDREN.lock() else {
        return;
    };
    // Keep the Child handles alive through the enumeration: holding them prevents PID reuse.
    children.retain_mut(|child| matches!(child.try_wait(), Ok(None)));
    let pids: Vec<u32> = children.iter().map(|child| child.id()).collect();
    if pids.is_empty() {
        return;
    }

    struct CloseContext {
        pids: Vec<u32>,
        closed: Vec<bool>,
    }
    unsafe extern "system" fn close_settings_window(hwnd: HWND, lparam: LPARAM) -> i32 {
        // SAFETY: `lparam` points at a live `CloseContext` for the duration of `EnumWindows`.
        unsafe {
            let context = &mut *(lparam as *mut CloseContext);
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if let Some(index) = context.pids.iter().position(|candidate| *candidate == pid)
                && IsWindowVisible(hwnd) != 0
                && PostMessageW(hwnd, WM_CLOSE, 0, 0) != 0
            {
                context.closed[index] = true;
            }
        }
        1
    }

    let closed = vec![false; pids.len()];
    let mut context = CloseContext { pids, closed };
    // SAFETY: the callback only touches `context`, which outlives the enumeration.
    unsafe {
        EnumWindows(
            Some(close_settings_window),
            &mut context as *mut CloseContext as LPARAM,
        );
    }
    // A Settings process with no window yet (opened just before Exit) would otherwise survive
    // and show a window after the dock is gone. No window means nothing to save gracefully.
    for (child, closed) in children.iter_mut().zip(context.closed) {
        if !closed {
            let _ = child.kill();
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsPage {
    Dock,
    Animations,
    Widgets,
    DynamicIsland,
    Displays,
    Themes,
    AiAccounts,
    Preferences,
    About,
}

impl SettingsPage {
    pub(crate) const TOP: [Self; 6] = [
        Self::Dock,
        Self::Animations,
        Self::Widgets,
        Self::DynamicIsland,
        Self::Displays,
        Self::Themes,
    ];
    pub(crate) const BOTTOM: [Self; 3] = [Self::AiAccounts, Self::Preferences, Self::About];

    pub(crate) fn title(self) -> String {
        match self {
            Self::Dock => loc::t("Dock"),
            Self::Animations => loc::t("Animations"),
            Self::Widgets => loc::t("Widgets"),
            Self::DynamicIsland => loc::t("DynamicIslandTitle"),
            Self::Displays => loc::t("SectionDisplays"),
            Self::Themes => loc::t("Themes"),
            Self::AiAccounts => loc::t("AiAccountsHeading"),
            Self::Preferences => loc::t("Preferences"),
            Self::About => loc::t("About"),
        }
    }

    pub(crate) fn icon(self) -> crate::design::icons::AppIcon {
        match self {
            Self::Dock => crate::design::icons::AppIcon::NavDock,
            Self::Animations => crate::design::icons::AppIcon::Activity,
            Self::Widgets => crate::design::icons::AppIcon::NavWidgets,
            Self::DynamicIsland => crate::design::icons::AppIcon::NavDynamicIsland,
            Self::Displays => crate::design::icons::AppIcon::Monitor,
            Self::Themes => crate::design::icons::AppIcon::NavThemes,
            Self::AiAccounts => crate::design::icons::AppIcon::Shield,
            Self::Preferences => crate::design::icons::AppIcon::Settings,
            Self::About => crate::design::icons::AppIcon::NavAbout,
        }
    }

    pub(crate) fn glyph(self) -> &'static str {
        crate::design::icons::glyph_for_icon(self.icon())
    }

    pub(crate) fn description(self) -> String {
        match self {
            Self::Dock => loc::t("SettingsPageDockDescription"),
            Self::Animations => loc::t("SettingsPageAnimationsDescription"),
            Self::Widgets => loc::t("SettingsPageWidgetsDescription"),
            Self::DynamicIsland => loc::t("DynamicIslandEnableDescription"),
            Self::Displays => loc::t("SettingsPageDisplaysDescription"),
            Self::Themes => loc::t("SettingsPageThemesDescription"),
            Self::AiAccounts => loc::t("SettingDescAiUsageAccount"),
            Self::Preferences => loc::t("SettingsPagePreferencesDescription"),
            Self::About => loc::t("SettingsPageAboutDescription"),
        }
    }
}

/// Position of a page in the sidebar order. Used only to pick the direction of the
/// fade/slide transition so moving up and down the navigation feels reversible.
pub(crate) fn settings_page_index(page: SettingsPage) -> usize {
    SettingsPage::TOP
        .iter()
        .chain(SettingsPage::BOTTOM.iter())
        .position(|candidate| *candidate == page)
        .unwrap_or(0)
}

/// `+1` when navigating down the sidebar, `-1` when moving back up.
pub(crate) fn settings_page_slide_direction(from: SettingsPage, to: SettingsPage) -> f32 {
    if settings_page_index(to) >= settings_page_index(from) {
        1.0
    } else {
        -1.0
    }
}

/// Settings page/card transition length. Reduced motion resolves to zero and callers skip
/// creating an animation element entirely.
pub(crate) fn settings_transition_ms(reduced_motion: bool) -> u32 {
    crate::design::tokens::MotionTokens::resolve_ms(
        crate::design::tokens::MotionTokens::DIALOG_MS,
        reduced_motion,
    )
}

/// Vertical offset in DIP for the page transition's initial state.
pub(crate) fn settings_transition_offset(direction: f32, progress: f32) -> f32 {
    direction * 6.0 * (1.0 - progress.clamp(0.0, 1.0))
}

/// Interpolates a card drawer from its currently visible progress to the new target.
pub(crate) fn widget_card_animation_progress(from: f32, target: f32, delta: f32) -> f32 {
    let from = from.clamp(0.0, 1.0);
    let target = target.clamp(0.0, 1.0);
    from + (target - from) * delta.clamp(0.0, 1.0)
}

/// Visible progress of an in-flight card animation at `now`.
pub(crate) fn widget_card_animation_current(
    started: std::time::Instant,
    collapsing: bool,
    from: f32,
    now: std::time::Instant,
    duration_ms: u32,
) -> f32 {
    let elapsed = now
        .saturating_duration_since(started)
        .as_millis()
        .min(u128::from(u32::MAX)) as f32;
    let progress = (elapsed / duration_ms.max(1) as f32).clamp(0.0, 1.0);
    widget_card_animation_progress(from, if collapsing { 0.0 } else { 1.0 }, progress)
}

/// Display label for a widget filter/category value stored in `widget_filter`.
pub fn category_label(category: &str) -> String {
    match category {
        "All" => loc::t("WidgetCategoryAll"),
        "Active" => loc::t("Active"),
        other => loc::t(widgets::category_i18n_key(other)),
    }
}

/// Segoe Fluent Icons: horizontal resize for width, vertical resize for height, and a
/// spacing bar for gaps, so the Dock layout rows no longer repeat one glyph.
pub const DOCK_WIDTH_GLYPH: &str = "\u{E745}";
pub const DOCK_HEIGHT_GLYPH: &str = "\u{E746}";
pub const DOCK_GAP_GLYPH: &str = "\u{E76F}";

/// Width value stepper only makes sense for explicit pixel/percent sizes.
pub fn dock_width_has_value(mode: DockWidthMode) -> bool {
    matches!(mode, DockWidthMode::Pixels | DockWidthMode::Percent)
}

/// Height value stepper only makes sense for explicit pixel/percent sizes.
pub fn dock_height_has_value(mode: DockHeightMode) -> bool {
    matches!(mode, DockHeightMode::Pixels | DockHeightMode::Percent)
}

/// Unit suffix shown on dock size/gap stepper readouts.
pub fn unit_suffix(percent: bool) -> &'static str {
    if percent { "%" } else { " px" }
}

/// A fixed, percentage or fill height overrides the size preset and scale, so
/// using either control hands the height back to them.
pub fn let_size_controls_set_height(settings: &mut DockSettings) {
    settings.dock_height_mode = DockHeightMode::Auto;
}

/// `(min, max, step)` bounds for the dock width stepper, matching `DockSettings::validate`.
pub fn dock_width_stepper_bounds(mode: DockWidthMode) -> (i32, i32, i32) {
    match mode {
        DockWidthMode::Percent => (10, 100, 1),
        _ => (72, 5000, 10),
    }
}

/// `(min, max, step)` bounds for the dock height stepper, matching `DockSettings::validate`.
pub fn dock_height_stepper_bounds(mode: DockHeightMode) -> (i32, i32, i32) {
    match mode {
        DockHeightMode::Percent => (2, 25, 1),
        _ => (20, 400, 2),
    }
}

/// `(min, max, step)` bounds for the dock top gap stepper, matching `DockSettings::validate`.
pub fn dock_top_gap_stepper_bounds(unit: DockGapUnit) -> (i32, i32, i32) {
    match unit {
        DockGapUnit::Percent => (0, 100, 1),
        DockGapUnit::Pixels | DockGapUnit::Unknown => (0, 200, 2),
    }
}

/// Glyph table for built-in widgets. Registry metadata does not carry a glyph
/// field, so the single UI-owned table is the authoritative mapping.
pub const WIDGET_GLYPHS: &[(&str, &str)] = &[
    ("clock", "\u{E823}"),
    ("worldclock", "\u{E774}"),
    ("prayer", "\u{E708}"),
    ("weather", "\u{E753}"),
    ("dayprogress", "\u{E81C}"),
    ("stopwatch", "\u{E916}"),
    ("countdown", "\u{EA8F}"),
    ("stats", "\u{E9D9}"),
    ("netspeed", "\u{E8AB}"),
    ("battery", "\u{E850}"),
    ("bluetoothbattery", "\u{E702}"),
    ("storage", "\u{EDA2}"),
    ("media", "\u{E8D6}"),
    ("audio", "\u{E995}"),
    ("brightness", "\u{E706}"),
    ("privacy", "\u{E720}"),
    ("quicksettings", "\u{E9E9}"),
    ("keyboard", "\u{E765}"),
    ("focus", "\u{E7C8}"),
    ("awake", crate::widgets::awake::AWAKE_GLYPH_STR),
    ("screenshot", "\u{E8FE}"),
    ("twitch", "\u{E990}"),
    ("quicknotes", "\u{E70B}"),
    ("todo", "\u{E8FB}"),
    ("filedrop", "\u{E8B7}"),
    ("clipboardhistory", "\u{E8C8}"),
    ("currency", "\u{E8C7}"),
    ("crypto", "\u{E945}"),
    ("stockmarket", "\u{E825}"),
    ("gitstatus", "\u{E756}"),
    ("githubactivity", "\u{E716}"),
    ("email", "\u{E7F4}"),
    ("dev_plausible", "\u{E9D2}"),
    ("dev_datafast", "\u{E9F9}"),
    ("dev_dub", "\u{E71B}"),
    ("social_youtube", "\u{E714}"),
    ("social_twitch", "\u{E8F2}"),
    ("social_kick", "\u{E898}"),
    ("social_instagram", "\u{E722}"),
    ("social_x", "\u{E8BD}"),
    ("stickynotes", "\u{E70F}"),
    ("markets", "\u{EB05}"),
    ("uptime", "\u{E95E}"),
    ("colorpicker", "\u{EF3C}"),
    ("calendar", "\u{E787}"),
    ("kick", "\u{E93E}"),
];
pub const AI_USAGE_GLYPH: &str = "\u{E99A}";
pub const DEVELOPER_WIDGET_GLYPH: &str = "\u{E943}";
pub const FINANCE_WIDGET_GLYPH: &str = "\u{E8C7}";
pub const FALLBACK_WIDGET_GLYPH: &str = "\u{F246}";

/// Maps every Settings row ID to its localized description key so no setting row
/// renders without a concise explanation.
pub fn setting_description_key(id: &str) -> Option<&'static str> {
    Some(match id {
        "DockAlignment" => "DockAlignmentDescription",
        "ContentAlignment" => "ContentAlignmentDescription",
        "DockWidthMode" => "DockWidthModeDescription",
        "DockWidthValue" => "DockWidthValueDescription",
        "DockHeightMode" => "DockHeightModeDescription",
        "DockHeightValue" => "DockHeightValueDescription",
        "DockTopGap" => "DockTopGapDescription",
        "DockTopGapValue" => "SettingDescDockTopGapValue",
        "DockSize" => "DockSizeDescription",
        "StartPlacement" => "StartPlacementDescription",
        "StartWidgetIndex" => "SettingDescStartWidgetIndex",
        "DockScale" => "SettingDescDockScale",
        "DockBottomGap" => "DockBottomGapDescription",
        "DockIconScale" => "SettingDescDockIconScale",
        "DockIconPadding" => "SettingDescDockIconPadding",
        "AutoHide" => "SettingDescAutoHide",
        "WheelVolumeEnabled" => "SettingDescWheelVolume",
        "FocusMode" => "FocusModeDescription",
        "RevealDockOnWinKey" => "RevealDockOnWinKeyDescription",
        "CurrentDesktopOnly" => "CurrentDesktopOnlyDescription",
        "ShowStartButton" => "SettingDescShowStartButton",
        "ShowSearchButton" => "SettingDescShowSearchButton",
        "ShowTaskViewButton" => "SettingDescShowTaskViewButton",
        "StartButtonColor" => "SettingDescStartButtonColor",
        "SearchButtonColor" => "SettingDescSearchButtonColor",
        "TaskViewButtonColor" => "SettingDescTaskViewButtonColor",
        "TrayApps" => "SettingDescTrayApps",
        "RecycleBin" => "SettingDescRecycleBin",
        "WidgetShowDesktop" => "WidgetShowDesktopDescription",
        "MiddleClickAction" => "SettingDescMiddleClickAction",
        "Theme" => "SettingDescTheme",
        "DockCornerRadius" => "DockCornerRadiusDescription",
        "GlassBlurLabel" => "SettingDescGlassBlur",
        "GlassSaturationLabel" => "SettingDescGlassSaturation",
        "GlassEdgeGlowLabel" => "SettingDescGlassEdgeGlow",
        "GlassReadabilityLabel" => "SettingDescGlassReadability",
        "GlassPointerLightLabel" => "SettingDescGlassPointerLight",
        "SurfaceDock" => "SettingDescSurfaceDock",
        "SurfaceMenu" => "SettingDescSurfaceMenu",
        "SurfaceWidget" => "SettingDescSurfaceWidget",
        "SurfaceSettings" => "SettingDescSurfaceSettings",
        "SurfaceOpacityLabel:Dock" => "SettingDescSurfaceOpacityDock",
        "SurfaceOpacityLabel:Menu" => "SettingDescSurfaceOpacityMenu",
        "SurfaceOpacityLabel:Widget" => "SettingDescSurfaceOpacityWidget",
        "SurfaceOpacityLabel:Settings" => "SettingDescSurfaceOpacitySettings",
        "ThemeBrushPicker" => "SettingDescThemeBrushPicker",
        "Animations" => "AnimationsDescription",
        "Magnification" => "MagnificationDescription",
        "FisheyeIntensity" => "SettingDescFisheyeIntensity",
        "AnimationFps" => "SettingDescAnimationFps",
        "WidgetDensityOverrideClock"
        | "WidgetDensityOverrideWeather"
        | "WidgetDensityOverrideStats" => "SettingDescWidgetDensity",
        "AiUsageRingLabel" => "SettingDescAiUsageRing",
        "ClockFormat24Hour" => "SettingDescClockFormat24Hour",
        "ClockShowSeconds" => "SettingDescClockShowSeconds",
        "DateStyleDayShort" => "SettingDescDateStyleDayShort",
        "ClockDateLayout" => "SettingDescClockDateLayout",
        "ClockDateFormat" => "SettingDescClockDateFormat",
        "WorldClockWatchlist" => "WorldClockWatchlistDesc",
        "PrayerCountryLabel" => "SettingDescWeatherCountry",
        "PrayerCityLabel" => "SettingDescWeatherCity",
        "PrayerMethodLabel" => "WidgetPrayerDescription",
        "PrivacyGuardCompactMode" => "PrivacyGuardCompactModeDescription",
        "PrayerReminders" => "PrayerRemindersDesc",
        "PrayerReminderAtTime" => "PrayerRemindersDesc",
        "SocialYoutubeChannelLabel" => "SettingDescSocialYoutubeChannel",
        "SocialYoutubeApiKeyLabel" => "SettingDescSocialYoutubeApiKey",
        "MarketsPrimarySymbol" => "SettingDescMarketsPrimarySymbol",
        "CalendarShowAllDay" => "CalendarShowAllDayDesc",
        "WeatherUnit" => "SettingDescWeatherUnit",
        "WeatherCompactMode" => "SettingDescWeatherCompactMode",
        "Cpu" => "SettingDescCpu",
        "Memory" => "SettingDescMemory",
        "Gpu" => "SettingDescGpu",
        "WirelessBatteryLowThreshold" => "SettingDescWirelessBatteryLowThreshold",
        "WirelessBatteryPollSeconds" => "SettingDescWirelessBatteryPollSeconds",
        "WirelessBatteryListenOnly" => "SettingDescWirelessBatteryListenOnly",
        "RestoreIgnoredDevices" => "SettingDescRestoreIgnoredDevices",
        "WirelessMultiBrandEnabled" => "SettingDescWirelessMultiBrand",
        "StorageCompactMode" => "SettingDescStorageCompactMode",
        "NetSpeedCompactMode" => "SettingDescNetSpeedCompactMode",
        "NetSpeedPerAppUsage" => "SettingDescNetSpeedPerAppUsage",
        "NetSpeedTestServer" => "SettingDescNetSpeedTestServer",
        "ShowMedia" => "SettingDescShowMedia",
        "MediaWaveformEnabled" => "SettingDescMediaWaveform",
        "MediaLyricsEnabled" => "SettingDescMediaLyrics",
        "MediaLyricsPillEnabled" => "SettingDescMediaLyricsPill",
        "QuickPowerActionsEnabled" => "SettingDescQuickPowerActions",
        "FocusMinutes" => "SettingDescFocusMinutes",
        "FocusBreakMinutes" => "SettingDescFocusBreakMinutes",
        "FocusSessions" => "SettingDescFocusSessions",
        "AwakeKeepDisplay" => "AwakeKeepDisplayDesc",
        "AwakeDefaultMinutes" => "AwakeDefaultDurationDesc",
        "CountdownDefaultMinutes" => "SettingDescCountdownDefaultMinutes",
        "WidgetDensityCompact" => "SettingDescWidgetDensityCompact",
        "DynamicIslandIdleMode" => "SettingDescDynamicIslandIdleMode",
        "DynamicIslandClosedDisplay" => "SettingDescDynamicIslandClosedDisplay",
        "DynamicIslandHoverExpand" => "SettingDescDynamicIslandHoverExpand",
        "DynamicIslandAutoClose" => "SettingDescDynamicIslandAutoClose",
        "DynamicIslandFollowMouse" => "SettingDescDynamicIslandFollowMouse",
        "DynamicIslandScale" => "SettingDescDynamicIslandScale",
        "PrivacyIndicatorsEnabled" => "SettingDescPrivacyIndicators",
        "DynamicIslandStyleLabel" => "SettingDescDynamicIslandStyle",
        "DynamicIslandLayoutLabel" => "SettingDescDynamicIslandLayout",
        "DynamicIslandShowFocusWidgets" => "SettingDescDynamicIslandShowFocusWidgets",
        "HudVolumeEnabled" => "SettingDescHudVolume",
        "HudBrightnessEnabled" => "SettingDescHudBrightness",
        "HudCapsLockEnabled" => "SettingDescHudCapsLock",
        "HudKeyboardLangEnabled" => "SettingDescHudKeyboardLang",
        "HudPowerEnabled" => "SettingDescHudPower",
        "HudNetworkEnabled" => "SettingDescHudNetwork",
        "HudBluetoothEnabled" => "SettingDescHudBluetooth",
        "HudDurationMs" => "SettingDescHudDurationMs",
        "IslandNotificationsDuration" => "SettingDescIslandNotificationsDuration",
        "IslandNotificationsRespectFocus" => "SettingDescIslandNotificationsRespectFocus",
        "LauncherHotkey" => "LauncherHotkeyDescription",
        "DockHotkey" => "DockHotkeyDescription",
        "HotkeyIslandToggle" => "SettingDescHotkeyIslandToggle",
        "CheckUpdatesSetting" => "CheckUpdatesSettingDescription",
        "Startup" => "StartupDescription",
        "SettingsBackup" => "SettingDescSettingsBackup",
        "ResetDefaults" => "SettingDescResetDefaults",
        "Version" => "SettingDescVersion",
        "DataFolder" => "SettingDescDataFolder",
        "OpenLogFile" => "OpenLogFileDescription",
        "WindowsTaskbar" => "SettingDescWindowsTaskbar",
        _ => return None,
    })
}

pub fn widget_glyph(id: &str) -> &'static str {
    if id.starts_with("aiusage_") {
        return AI_USAGE_GLYPH;
    }
    if widgets::telemetry::DeveloperWidget::from_id(id).is_some() {
        return DEVELOPER_WIDGET_GLYPH;
    }
    if widgets::telemetry::FinanceWidget::from_id(id).is_some() {
        return FINANCE_WIDGET_GLYPH;
    }
    WIDGET_GLYPHS
        .iter()
        .find(|(key, _)| *key == id)
        .map_or(FALLBACK_WIDGET_GLYPH, |(_, glyph)| *glyph)
}

/// Every country's flag is bundled as `flags/<ISO-2>.png`, so the picker needs no network.
pub fn country_flag_path(country: &str) -> Option<SharedString> {
    country_city::country_code_for(country).map(|code| SharedString::from(fonts::flag_path(&code)))
}

/// True when the widget's inline drawer renders at least one widget-specific
/// row (see `render_widget_inline_settings` in `widget_cards/drawer.rs`).
/// The shared per-widget density row appended to every drawer does not count
/// on its own: it stays editable from the density card above the widget grid,
/// so a widget with no drawer-specific rows gets no gear button at all.
/// Delegates to the descriptor `has_settings` flag, which is kept aligned
/// with the drawer arms in `widgets::registry`.
pub fn widget_has_card_drawer(id: &str) -> bool {
    widgets::descriptor_has_settings(id)
}

/// Configures the GPUI Settings HWND (`WS_EX_NOREDIRECTIONBITMAP`) for `HostBackdropBrush`
/// strictly in Glass mode so `SpatialGlassHost` renders live Clear Crystal glass underneath.
pub fn configure_settings_glass_hwnd(window: &Window, is_dark: bool, glass_mode: bool) -> usize {
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return 0;
    };
    let RawWindowHandle::Win32(win32_handle) = handle.as_raw() else {
        return 0;
    };
    let hwnd = win32_handle.hwnd.get() as usize;
    configure_host_backdrop_window(hwnd, is_dark, glass_mode);
    hwnd
}

/// Outer corner radius (DIP) of the Settings surface: Windows 11 rounds top-level windows
/// (`DWMWCP_ROUND` = 8 px); Windows 10 has square window corners, so GPUI must not round either.
pub fn settings_corner_radius(is_windows_11: bool) -> f32 {
    if is_windows_11 { 8.0 } else { 0.0 }
}

/// Exactly one crisp outer border: the Clear Crystal glass host already paints a 1 px optical
/// rim when Glass is active and its edge glow is not suppressed (OLED glow reduction / 0 glow),
/// so GPUI only draws its own border when that rim is absent.
pub fn settings_root_draws_border(glass_rim_active: bool) -> bool {
    !glass_rim_active
}

/// Clamps the fixed 1040×740 dialog so it always fits inside the monitor work area (e.g.
/// 1080p at 150% leaves only ~1280×672 DIP of work area). `work` is in DIP.
pub fn fit_settings_size(work: Option<gpui::Size<gpui::Pixels>>) -> gpui::Size<gpui::Pixels> {
    pub(crate) const MARGIN: f32 = 16.0;
    pub(crate) const FLOOR_W: f32 = 360.0;
    pub(crate) const FLOOR_H: f32 = 320.0;
    let Some(work) = work else {
        return size(px(WIN_W), px(WIN_H));
    };
    let work_w = f32::from(work.width);
    let work_h = f32::from(work.height);
    if !(work_w.is_finite() && work_h.is_finite()) || work_w <= 0.0 || work_h <= 0.0 {
        return size(px(WIN_W), px(WIN_H));
    }
    let w = WIN_W.min((work_w - MARGIN * 2.0).max(FLOOR_W.min(work_w)));
    let h = WIN_H.min((work_h - MARGIN * 2.0).max(FLOOR_H.min(work_h)));
    size(px(w.floor()), px(h.floor()))
}

pub fn extra_number(settings: &DockSettings, key: &str, fallback: i32) -> i32 {
    settings
        .extra
        .get(key)
        .and_then(Value::as_i64)
        .map(|v| v as i32)
        .unwrap_or(fallback)
}

pub fn set_extra_number(settings: &mut DockSettings, key: &str, value: i32) {
    settings.extra.insert(key.to_owned(), json!(value));
}

/// Looks up a localized label and uses the supplied fallback if the key is missing.
pub fn t_or(key: &str, fallback: &str) -> String {
    let value = loc::t(key);
    if value == key {
        fallback.to_owned()
    } else {
        value
    }
}

/// Maps `theme_packs` error codes (`"ErrorThemeInvalid: ..."`, `"ErrorThemeMissing"`,
/// `"ErrorThemeInstall: ..."`, built-in overwrite errors) to localized user-facing text.
pub fn localize_theme_error(error: &str) -> String {
    let trimmed = error.trim();
    if trimmed == "ErrorThemeMissing" || trimmed.starts_with("ErrorThemeMissing:") {
        loc::t("ErrorThemeMissing")
    } else if trimmed == "ErrorThemeInstall" || trimmed.starts_with("ErrorThemeInstall:") {
        loc::t("ErrorThemeInstall")
    } else if trimmed == "ErrorThemeInvalid"
        || trimmed.starts_with("ErrorThemeInvalid:")
        || trimmed.starts_with("Built-in theme ")
    {
        loc::t("ErrorThemeInvalid")
    } else {
        trimmed.to_owned()
    }
}

/// `--settings-widget <id>`: opens Settings straight on the Widgets page with that card expanded.
///
/// Returns the catalog id, so the caller stores a `&'static str` and an unknown value is a
/// silent no-op instead of an empty drawer.
pub fn settings_widget_deep_link<I: IntoIterator<Item = String>>(args: I) -> Option<&'static str> {
    let mut wanted = None;
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        if let Some(value) = arg.strip_prefix("--settings-widget=") {
            wanted = Some(value.to_owned());
            break;
        }
        if arg == "--settings-widget" {
            wanted = iter.next();
            break;
        }
    }
    let wanted = wanted?;
    let wanted = widgets::canonical_widget_id(wanted.trim());
    if wanted.is_empty() {
        return None;
    }
    widgets::catalog_widgets()
        .find(|w| w.id.eq_ignore_ascii_case(wanted))
        .map(|w| w.id)
}

/// Runs a blocking Win32 modal (file picker, name prompt) off the GPUI thread and applies its
/// result afterwards.
///
/// These modals pump messages themselves. Invoked from a `on_click`/`on_mouse_down` listener they
/// run while `AppCell` is already mutably borrowed, so any `cx.spawn` task that wakes during the
/// modal pump panics in `gpui::AsyncApp::update_entity` (`RefCell already borrowed`). Handing the
/// blocking call to the background executor and only touching the entity once it returns keeps the
/// modal loop and the `App` borrow strictly sequential.
pub(crate) fn run_modal_then<T, R, F>(cx: &mut Context<SettingsView>, run: R, then: F)
where
    T: Send + 'static,
    R: FnOnce() -> T + Send + 'static,
    F: FnOnce(&mut SettingsView, T, &mut Context<SettingsView>) + 'static,
{
    cx.spawn(async move |this, cx| {
        let value = cx.background_executor().spawn(async move { run() }).await;
        let _ = this.update(cx, move |view, cx| then(view, value, cx));
    })
    .detach();
}

/// Resolves a startup toggle against the observed registry state. A failed write is shown even
/// when `read()` still reports the old value; an unreadable state keeps the requested position so
/// the switch never lies about a known target. A successful write that `read()` cannot confirm is
/// reported as a write error.
pub fn resolve_startup_toggle(
    requested: bool,
    write_error: Option<&'static str>,
    observed: (bool, Option<&'static str>),
) -> (bool, Option<&'static str>) {
    let (enabled, read_error) = observed;
    if let Some(error) = write_error {
        (enabled, Some(error))
    } else if let Some(error) = read_error {
        (requested, Some(error))
    } else if enabled != requested {
        (enabled, Some("StartupWriteError"))
    } else {
        (enabled, None)
    }
}

/// Snapshot the full profile contract (19 fields incl. name, i.e. the 15+ payload fields the
/// reference profile service persists) so creating/saving a profile never drops layout, widget,
/// theme or hotkey state. Applying is delegated to the cfg workstream's
/// `settings::apply_full_profile`, which is the single authoritative mapper.
pub fn snapshot_profile(
    settings: &DockSettings,
    name: String,
) -> opentaskbar_core::settings::DockProfile {
    opentaskbar_core::settings::DockProfile {
        name,
        position: settings.position,
        size: settings.size,
        auto_hide: settings.auto_hide,
        enabled_widgets: settings.enabled_widgets.clone(),
        hidden_apps: settings.user_unpinned_apps.clone(),
        installed_widgets: settings.installed_widgets.clone(),
        widget_order: settings.widget_order.clone(),
        dock_item_order: settings.dock_item_order.clone(),
        dock_width_mode: Some(settings.dock_width_mode),
        dock_width_pixels: Some(settings.dock_width_pixels),
        dock_width_percent: Some(settings.dock_width_percent),
        theme: Some(settings.theme),
        theme_pack: Some(settings.theme_pack.clone()),
        launcher_hotkey: Some(settings.launcher_hotkey),
        dock_hotkey: Some(settings.dock_hotkey),
        custom_launcher_hotkey: settings.custom_launcher_hotkey.clone(),
        custom_dock_hotkey: settings.custom_dock_hotkey.clone(),
        extra: settings.extra.clone(),
    }
}

/// Short clock-format label for widget summaries, derived from the existing
/// `ClockFormat24Hour` / `ClockFormat12Hour` strings by dropping their "(14:32)" example.
pub fn short_clock_format_label(full: &str) -> &str {
    full.split(" (").next().unwrap_or(full).trim()
}

/// True when the clock's date line already carries the weekday (e.g. "Cum 27 Kas"),
/// so a separate weekday line would repeat it.
pub fn clock_weekday_is_redundant(date: &str, weekday: &str) -> bool {
    let weekday = weekday.trim();
    !weekday.is_empty() && date.split_whitespace().any(|word| word == weekday)
}

/// Resolves the country for a persisted `"City, Country"` string, falling back
/// to the offline reverse lookup when the suffix is not in the catalogue.
pub fn weather_country_for(city_label: &str) -> String {
    if let Some((_, country)) = city_label.rsplit_once(", ") {
        return country_city::country_display_name(country);
    }
    let name = city_label.split(", ").next().unwrap_or(city_label);
    country_city::find_cached_country_for_city(name)
        .map(country_city::country_display_name)
        .unwrap_or_default()
}

pub fn notify_docks_reload() {
    let wide: Vec<u16> = RELOAD_MSG_NAME.encode_utf16().chain(Some(0)).collect();
    // SAFETY: `PostMessageW` is always asynchronous (unlike `SendNotifyMessageW`,
    // which synchronously invokes same-thread windows and can re-enter GPUI's
    // `AppCell` borrow while a Settings save callback is on the stack).
    unsafe {
        let msg = RegisterWindowMessageW(wide.as_ptr());
        if msg != 0 {
            PostMessageW(HWND_BROADCAST, msg, 0, 0);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ActiveTextField {
    Search,
    CustomThemeName,
    WidgetInput(&'static str),
    StockMarketSecret,
    GitHubActivitySecret,
    Stepper(&'static str),
    AnalyticsSecret(&'static str),
    PlausibleSiteId,
    SocialId(&'static str),
    SocialSecret(&'static str),
}

pub(crate) struct StepperEdit {
    pub(crate) id: &'static str,
    pub(crate) value: String,
    pub(crate) selection: Range<usize>,
    pub(crate) min: i32,
    pub(crate) max: i32,
    pub(crate) suffix: String,
    pub(crate) read: std::rc::Rc<super::state::StepperRead>,
    pub(crate) write: std::rc::Rc<super::state::StepperWrite>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum HotkeySlot {
    Launcher,
    Dock,
    IslandToggle,
}

impl HotkeySlot {
    pub(crate) const ALL: [Self; 3] = [Self::Launcher, Self::Dock, Self::IslandToggle];

    pub(crate) fn title_key(self) -> &'static str {
        match self {
            Self::Launcher => "LauncherHotkey",
            Self::Dock => "DockHotkey",
            Self::IslandToggle => "HotkeyIslandToggle",
        }
    }

    pub(crate) fn from_settings_key(key: &str) -> Option<Self> {
        match key {
            "LauncherHotkey" => Some(Self::Launcher),
            "DockHotkey" => Some(Self::Dock),
            "IslandToggleHotkey" => Some(Self::IslandToggle),
            _ => None,
        }
    }

    pub(crate) fn binding(self, settings: &DockSettings) -> Option<hotkey::HotkeyBinding> {
        match self {
            Self::Launcher => settings.launcher_binding(),
            Self::Dock => settings.dock_binding(),
            Self::IslandToggle => settings.extra_hotkey_binding("IslandToggleHotkey"),
        }
    }

    pub(crate) fn set_value(self, settings: &mut DockSettings, value: String) {
        let disabled = value.trim().is_empty() || value.eq_ignore_ascii_case("Disabled");
        match self {
            Self::Launcher => {
                settings.custom_launcher_hotkey = Some(if disabled {
                    "Disabled".to_owned()
                } else {
                    value
                });
            }
            Self::Dock => {
                settings.custom_dock_hotkey = Some(if disabled {
                    "Disabled".to_owned()
                } else {
                    value
                });
            }
            Self::IslandToggle => {
                settings.set_island_toggle_hotkey(if disabled { String::new() } else { value });
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct HotkeyRecording {
    pub slot: HotkeySlot,
    pub modifiers: u8,
    pub generation: u64,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum WeatherLocationDetection {
    #[default]
    Idle,
    Pending,
    Applied,
    Failed,
}

pub struct SettingsView {
    pub page: SettingsPage,
    pub(crate) selected_account_provider: &'static str,
    pub(crate) widget_tree_open: bool,
    pub(crate) widget_category: &'static str,
    pub focus: FocusHandle,
    pub(crate) settings_window_size: gpui::Size<gpui::Pixels>,
    pub(crate) disabled_hint_focus: HashMap<String, FocusHandle>,
    pub(crate) active_disabled_hint: Option<String>,
    /// Header search field. UTF-16 offsets keep the GPUI platform input handler and the
    /// rendered caret in agreement even for non-ASCII (e.g. Turkish) text.
    pub search_text: String,
    pub search_selection: Range<usize>,
    pub search_focus: FocusHandle,
    /// Active IME composition ("marked") range in UTF-16 offsets, tagged with
    /// the field it belongs to. GPUI's Windows platform passes `None` as the
    /// replacement range for every composition update, so the handler must
    /// replace this tracked range in place instead of appending each update.
    pub(crate) ime_marked: Option<(ActiveTextField, Range<usize>)>,
    pub(crate) stepper_edit: Option<StepperEdit>,
    pub(crate) stepper_edit_focus: FocusHandle,
    /// Custom theme name input inside Theme Studio (routed through `EntityInputHandler`).
    pub custom_theme_name: String,
    pub custom_theme_name_selection: Range<usize>,
    pub custom_theme_name_focus: FocusHandle,
    /// Collapsible advanced token inspector in Theme Studio.
    pub advanced_tokens_open: bool,
    /// Per-provider API key/token and widget input buffers & focus handles (secrets are masked
    /// in UI and never persisted to settings.json — written only to Windows DPAPI and cleared).
    pub widget_input_buffers: HashMap<&'static str, String>,
    pub widget_input_selections: HashMap<&'static str, Range<usize>>,
    pub widget_input_focus: HashMap<&'static str, FocusHandle>,
    /// Masked Market Data API key buffer; only the encrypted DPAPI value persists.
    pub stock_market_secret_buffer: String,
    pub stock_market_secret_selection: Range<usize>,
    pub stock_market_secret_focus: FocusHandle,
    pub stock_market_key_status: Option<String>,
    /// Masked GitHub personal access token buffer. Only the encrypted DPAPI value persists.
    pub github_activity_secret_buffer: String,
    pub github_activity_secret_selection: Range<usize>,
    pub github_activity_secret_focus: FocusHandle,
    pub github_activity_key_status: Option<String>,
    pub github_activity_repository_status: Option<String>,
    pub email_accounts: Vec<widgets::telemetry::EmailConnectedAccount>,
    pub email_credentials_present: bool,
    pub email_client_id_changed: bool,
    pub email_status: Option<String>,
    pub email_connecting: bool,
    pub email_consent_open: bool,
    pub email_connect_focus: FocusHandle,
    pub email_consent_cancel_focus: FocusHandle,
    pub email_consent_continue_focus: FocusHandle,
    pub email_consent_body_focus: FocusHandle,
    pub email_consent_body_scroll: ScrollHandle,
    pub stock_market_symbol_status: Option<String>,
    pub ai_test_status: HashMap<&'static str, (bool, String)>,
    pub ai_testing: HashSet<&'static str>,
    /// Per-provider Developer analytics API key input buffers & focus handles (masked in UI,
    /// written exclusively to Windows DPAPI and cleared immediately on save).
    pub analytics_secret_buffers: HashMap<&'static str, String>,
    pub analytics_secret_selections: HashMap<&'static str, Range<usize>>,
    pub analytics_secret_focus: HashMap<&'static str, FocusHandle>,
    pub analytics_test_status: HashMap<&'static str, (bool, String)>,
    pub analytics_testing: HashSet<&'static str>,
    /// Non-secret Plausible site domain (`plausible_site_id`) text input state.
    pub plausible_site_id_buf: String,
    pub plausible_site_id_selection: Range<usize>,
    pub plausible_site_id_focus: FocusHandle,
    /// Per-social-widget non-secret target IDs (`youtube_channel_id`)
    /// and masked DPAPI credential buffers (never persisted to `settings.json`).
    pub social_id_buffers: HashMap<&'static str, String>,
    pub social_id_selections: HashMap<&'static str, Range<usize>>,
    pub social_id_focus: HashMap<&'static str, FocusHandle>,
    pub social_secret_buffers: HashMap<&'static str, String>,
    pub social_secret_selections: HashMap<&'static str, Range<usize>>,
    pub social_secret_focus: HashMap<&'static str, FocusHandle>,
    pub social_test_status: HashMap<&'static str, (bool, String)>,
    pub social_testing: HashSet<&'static str>,
    /// Providers whose locally stored account e-mail is currently revealed by the user.
    /// Display-only UI state; never persisted to settings.
    pub ai_revealed_emails: HashSet<&'static str>,
    /// Display-only cache of local CLI/OAuth account identity, keyed by a built-in AI
    /// provider id. It never contains credentials or tokens and is refreshed only on
    /// explicit UI events, not on every render.
    pub ai_identity_cache: HashMap<&'static str, widgets::telemetry::AiAccountIdentity>,
    /// Local credential-source snapshot used by AI Settings rows. Probing may inspect
    /// provider files and PATH, so render code must use this event-refreshed cache.
    pub ai_auth_probe_cache: HashMap<&'static str, widgets::telemetry::AiAuthProbe>,
    /// Built-in provider ids whose cached identity must be reloaded on the next render.
    pub ai_identity_dirty: HashSet<&'static str>,
    /// True while the AI Accounts page is visible; entering it invalidates the cache once.
    pub ai_identity_page_visible: bool,
    pub settings: DockSettings,
    pub widget_runtime: widgets::WidgetRuntime,
    /// Localized error message from the last failed custom-widget management action (open/edit/remove),
    /// paired with the widget's manifest hash so stale errors are pruned on external removal/recreation.
    pub custom_widget_errors: HashMap<&'static str, (Option<String>, String)>,
    pub expanded_widget: Option<&'static str>,
    /// Widget whose drawer is still mounted while its collapse animation runs. The card
    /// keeps its full-width expanded layout until this clears so the grid does not jump.
    pub collapsing_widget: Option<&'static str>,
    /// Animation generation per widget id so rapid toggles restart cleanly instead of
    /// stacking, and stale completion timers can be ignored.
    pub widget_card_animations: HashMap<&'static str, u64>,
    /// Monotonic generation source for card animations. It is never reset when a card
    /// entry is removed, so a stale timer can never match a freshly restarted animation.
    pub widget_card_animation_generation: u64,
    /// Start time, direction and visible progress of the current card animation. Used to
    /// resume from the current frame when the user reverses a rapid toggle.
    pub widget_card_animation_start: HashMap<&'static str, (std::time::Instant, bool, f32)>,
    /// Last measured natural drawer height (DIP) per widget, used for height animation.
    pub widget_card_drawer_heights: HashMap<&'static str, f32>,
    /// Page that produced the current animation generation, plus the generation itself.
    /// Any navigation path (sidebar, search, deep link) is detected during render.
    pub(crate) last_rendered_page: SettingsPage,
    pub(crate) page_transition_generation: u64,
    pub(crate) page_slide_direction: f32,
    pub open_dropdown: Option<String>,
    pub startup_enabled: bool,
    /// Localized error key from the last startup write/read (empty when both succeeded).
    pub startup_status: String,
    pub uri_protocol_registered: bool,
    /// Localized status feedback from the last `opentaskbar://` protocol toggle.
    pub uri_protocol_status: String,
    pub scroll_handle: ScrollHandle,
    pub sidebar_scroll_handle: ScrollHandle,
    pub(crate) scrollbar_drag: Option<(f32, f32)>,
    pub(crate) sidebar_scrollbar_drag: Option<(f32, f32)>,
    /// Row targeted by the most recent Settings search result. Rendered with a transient
    /// highlight and used to select which row receives the scroll anchor.
    pub highlight_row: Option<String>,
    /// Fresh anchor created for each search jump; attached to `highlight_row` during render
    /// and consumed once `ScrollAnchor::scroll_to` has been scheduled.
    pub scroll_anchor: Option<ScrollAnchor>,
    pub save_error: Option<String>,
    /// Brief "Saved" footer confirmation after a successful save. Cleared on
    /// the next edit (`auto_save`) or when its timer expires.
    pub(crate) saved_confirmation: bool,
    pub(crate) saved_confirmation_generation: u64,
    pub(crate) saved_confirmation_task: Option<gpui::Task<()>>,
    /// Set when the settings file was rejected at load time. Saving would replace the
    /// recoverable original with defaults, so writes stay blocked until the user
    /// explicitly discards it with "Start clean".
    pub settings_unreadable: Option<opentaskbar_core::settings::UnreadableSettings>,
    /// Cached installed Windows font families for the in-app searchable font dropdown.
    pub installed_fonts: Vec<String>,
    pub font_picker: SearchableDropdownState,
    pub font_picker_focus: FocusHandle,
    pub recording_hotkey: Option<HotkeyRecording>,
    pub recording_generation: u64,
    pub hotkey_error: Option<(HotkeySlot, String)>,
    pub theme_status: String,
    /// True while unsaved edits exist in memory. The footer Save button is the
    /// ordinary path that writes them; closing the window discards them.
    pub save_pending: bool,
    /// True while the native "discard unsaved changes?" dialog for a close
    /// request is open, so repeated X / Alt+F4 requests cannot stack dialogs.
    pub(crate) close_confirm_pending: bool,
    /// Generation guard and task for a held +/- stepper. No timer exists while idle.
    pub stepper_repeat_generation: u64,
    pub stepper_repeat_task: Option<gpui::Task<()>>,
    /// True after a held step changed a value; release marks one dirty state.
    pub stepper_repeat_dirty: bool,
    pub saved_settings: DockSettings,
    pub update_status: String,
    pub update_release: Option<update::Release>,
    // Search (reference SettingsWindow.Search.cs parity)
    // WidgetPanelHost (Escape / focus return / 300 ms suppress / preview toggle)
    pub widget_panel: Option<&'static str>,
    pub panel_opened_at: Option<Instant>,
    pub flyout_preview: bool,
    // Settings features
    pub backup_status: String,
    pub backup_preview: Option<BackupPreview>,
    pub weather_country: String,
    /// City list for the selected country, refreshed from `country_city`.
    pub weather_cities: Vec<String>,
    pub weather_city_index: usize,
    /// Filter buffers for the searchable country/city pickers (keyed by dropdown id).
    pub country_picker: SearchableDropdownState,
    pub city_picker: SearchableDropdownState,
    pub country_picker_focus: FocusHandle,
    pub city_picker_focus: FocusHandle,
    /// District / neighbourhood search under the city picker.
    pub place_picker: SearchableDropdownState,
    pub place_picker_focus: FocusHandle,
    /// Results of the latest place search, for the place picker's options.
    pub(crate) weather_place_results: Vec<crate::widgets::telemetry::PlaceSuggestion>,
    /// Bumped on every keystroke so only the newest place search lands.
    pub(crate) weather_place_search_generation: u64,
    /// District list fetched for the picked city, shown before anything is
    /// typed, keyed by `country-code|city` so a city change never shows the
    /// previous city's districts.
    pub(crate) weather_district_cache:
        Option<(String, Vec<crate::widgets::telemetry::PlaceSuggestion>)>,
    /// Bumped when a district fetch starts so stale replies never land.
    pub(crate) weather_district_generation: u64,
    /// Key of the district fetch currently in flight, if any.
    pub(crate) weather_district_fetch_key: Option<String>,
    pub(crate) weather_location_detection: WeatherLocationDetection,
    pub(crate) weather_location_generation: u64,
    pub weather_reload_generation: u64,
    /// Independent searchable picker state for Prayer Times (separate from Weather).
    pub prayer_country_picker: SearchableDropdownState,
    pub prayer_city_picker: SearchableDropdownState,
    pub prayer_country_picker_focus: FocusHandle,
    pub prayer_city_picker_focus: FocusHandle,
    pub prayer_reload_generation: u64,
    /// Transient UI-only default country code locked for an unconfigured Prayer
    /// picker so background country-list refreshes never flip the displayed country
    /// mid-session (never persisted to `settings.prayer_country` without user action).
    pub prayer_default_country: Option<String>,
    pub theme_category: usize,
    pub token_name: String,
    pub token_apply_status: String,
    // Shared Figma-style color & gradient brush picker modal state.
    pub brush_picker_open: bool,
    pub brush_picker_target: BrushPickerTarget,
    pub brush_hex_focus: FocusHandle,
    pub widget_panel_focus: FocusHandle,
    pub brush_picker_focus: FocusHandle,
    /// Focus handle captured before an overlay opens so Escape/Close returns keyboard focus.
    pub overlay_return_focus: Option<FocusHandle>,
    pub brush_mode: BrushMode,
    pub brush_hsv: Hsv,
    pub brush_alpha: u8,
    pub brush_angle: f64,
    pub brush_stops: Vec<crate::design::tokens::Rgba>,
    pub brush_selected_stop: usize,
    pub brush_hex: String,
    /// Clear Crystal optical glass host (`topmost = false`) underneath GPUI's DComp swapchain.
    pub spatial_glass: Option<SpatialGlassHost>,
    pub last_glass_hwnd_state: Option<(bool, bool)>,
    pub ai_status: String,
    /// Authoritative monitor snapshot shared by the Displays page and widget placement drawers.
    pub display_monitors: Vec<win32::MonitorInfo>,
    /// Optional Windows CCD EDID friendly names keyed by lowercased GDI device name.
    pub display_friendly_names: HashMap<String, String>,
    /// UI-only selected monitor device name on the Displays page; never mutates `target_display`.
    pub selected_display: Option<String>,
    /// Grab offset inside the Dynamic Island preview capsule, preserved across rerenders during drag.
    pub island_drag_grab_offset: Option<(String, f32)>,
}

pub(crate) struct DisabledHintState<'a> {
    pub(crate) focus_handles: &'a HashMap<String, FocusHandle>,
    pub(crate) active_hint: Option<&'a str>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BrushMode {
    Solid,
    Gradient,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BrushPickerTarget {
    ThemeToken,
    BorderSurface(usize),
    ShellButton(crate::dock::ShellButton),
    DynamicIslandBackground,
}

/// Locale key naming the colour setting of a Start, Search or Task View icon.
pub(crate) fn shell_color_key(kind: crate::dock::ShellButton) -> &'static str {
    match kind {
        crate::dock::ShellButton::Start => "StartButtonColor",
        crate::dock::ShellButton::Search => "SearchButtonColor",
        crate::dock::ShellButton::TaskView => "TaskViewButtonColor",
    }
}

pub(crate) fn shell_color_slot(
    settings: &mut DockSettings,
    kind: crate::dock::ShellButton,
) -> &mut Option<String> {
    match kind {
        crate::dock::ShellButton::Start => &mut settings.start_button_color,
        crate::dock::ShellButton::Search => &mut settings.search_button_color,
        crate::dock::ShellButton::TaskView => &mut settings.task_view_button_color,
    }
}

pub(crate) fn widget_placement_choices(
    monitors: &[win32::MonitorInfo],
    friendly_names: &HashMap<String, String>,
) -> Vec<(Option<String>, String)> {
    let dock = loc::t("DynamicIslandDock");
    let island = loc::t("DynamicIslandTitle");
    let all_displays = loc::t("DynamicIslandAllDisplays");
    let both = format!("{dock} + {island}");
    let mut choices = vec![(None, dock.clone())];
    for (index, mon) in monitors.iter().enumerate() {
        choices.push((
            Some(format!(
                "{}:{}",
                dynamic_island::DOCK_DISPLAY_PLACEMENT_PREFIX,
                mon.settings_id()
            )),
            format!(
                "{dock} — {}",
                monitor_option_label(index, mon, friendly_names)
            ),
        ));
    }
    choices.extend([(
        Some(settings::DYNAMIC_ISLAND_ALL_DISPLAYS.to_owned()),
        format!("{island} — {all_displays}"),
    )]);
    for (index, mon) in monitors.iter().enumerate() {
        choices.push((
            Some(mon.settings_id().to_owned()),
            format!(
                "{island} — {}",
                monitor_option_label(index, mon, friendly_names)
            ),
        ));
    }
    choices.push((Some("both".to_owned()), format!("{both} — {all_displays}")));
    for (index, mon) in monitors.iter().enumerate() {
        choices.push((
            Some(format!("both:{}", mon.settings_id())),
            format!(
                "{both} — {}",
                monitor_option_label(index, mon, friendly_names)
            ),
        ));
    }
    choices
}

pub(crate) fn unavailable_widget_placement_label(current: &str) -> String {
    let (scope, device) = if let Some((prefix, device)) = current.split_once(':')
        && prefix.eq_ignore_ascii_case("dock")
    {
        (loc::t("DynamicIslandDock"), device)
    } else if let Some((prefix, device)) = current.split_once(':')
        && prefix.eq_ignore_ascii_case("both")
    {
        (
            format!(
                "{} + {}",
                loc::t("DynamicIslandDock"),
                loc::t("DynamicIslandTitle")
            ),
            device,
        )
    } else {
        (loc::t("DynamicIslandTitle"), current)
    };
    if device.starts_with("monitor-") {
        format!("{scope} — {}", loc::t("DynamicIslandDisplayDisconnected"))
    } else {
        format!(
            "{scope} — {device} ({})",
            loc::t("DynamicIslandDisplayDisconnected")
        )
    }
}

pub(crate) fn widget_placement_matches(current: &str, choice: &str) -> bool {
    current.eq_ignore_ascii_case(choice)
        || (current.eq_ignore_ascii_case("all")
            && choice.eq_ignore_ascii_case(settings::DYNAMIC_ISLAND_ALL_DISPLAYS))
}

pub(crate) fn preserve_unavailable_widget_placement(
    choices: &mut Vec<(Option<String>, String)>,
    current: Option<&str>,
) {
    let Some(current) = current else {
        return;
    };
    if choices.iter().any(|(target, _)| {
        target
            .as_deref()
            .is_some_and(|target| widget_placement_matches(current, target))
    }) {
        return;
    }
    choices.push((
        Some(current.to_owned()),
        unavailable_widget_placement_label(current),
    ));
}

/// Disambiguated monitor label for placement pickers so identical EDID monitor models
/// stay distinguishable by display number and GDI device label without changing stored IDs.
pub(crate) fn monitor_option_label(
    index: usize,
    mon: &win32::MonitorInfo,
    friendly_names: &HashMap<String, String>,
) -> String {
    let friendly = monitor_display_name(mon, friendly_names);
    let device_label = mon.display_label();
    if friendly.eq_ignore_ascii_case(&device_label) {
        format!("{} · {device_label}", index + 1)
    } else {
        format!("{} · {friendly} ({device_label})", index + 1)
    }
}

/// Returns the Windows CCD EDID friendly name for `mon` when available, falling back to
/// `mon.display_label()` (`DISPLAY1`). The GDI name is used only to look up the live label.
pub(crate) fn monitor_display_name(
    mon: &win32::MonitorInfo,
    friendly_names: &HashMap<String, String>,
) -> String {
    friendly_names
        .get(&mon.device_name.trim().to_ascii_lowercase())
        .filter(|name| !name.trim().is_empty())
        .cloned()
        .unwrap_or_else(|| mon.display_label())
}

/// Pure update helper for the cached monitor snapshot and friendly name map.
/// Returns `true` when either list changed so callers notify GPUI independently of settings.
pub(crate) fn apply_display_snapshot(
    current_monitors: &mut Vec<win32::MonitorInfo>,
    current_names: &mut HashMap<String, String>,
    next_monitors: Vec<win32::MonitorInfo>,
    next_names: HashMap<String, String>,
) -> bool {
    let changed = *current_monitors != next_monitors || *current_names != next_names;
    if changed {
        *current_monitors = next_monitors;
        *current_names = next_names;
    }
    changed
}

/// Shared mutation for assigning or clearing a widget's placement from the Widgets page.
pub(crate) fn apply_widget_island_placement(
    settings: &mut DockSettings,
    wid: &str,
    target: Option<&str>,
) -> bool {
    if target.is_some() && !widgets::registry::hardware_install_allowed(wid) {
        return false;
    }
    settings
        .dynamic_island_placements
        .retain(|k, _| !dynamic_island::same_widget_id(k, wid));
    if let Some(dev) = target {
        settings.set_widget_enabled(wid, true);
        let canonical = settings::canonical_widget_setting_id(wid);
        settings
            .dynamic_island_placements
            .insert(canonical, dev.to_owned());
    }
    true
}

#[cfg(test)]
mod deep_link_tests {
    use super::*;

    #[test]
    fn accepts_split_and_inline_forms() {
        assert_eq!(
            settings_widget_deep_link([
                "--settings-widget".to_owned(),
                "aiusage_claude".to_owned()
            ]),
            Some("aiusage_claude")
        );
        assert_eq!(
            settings_widget_deep_link(["--settings-widget=aiusage_claude".to_owned()]),
            Some("aiusage_claude")
        );
        assert_eq!(
            settings_widget_deep_link([
                "--settings".to_owned(),
                "--settings-widget".to_owned(),
                "aiusage_copilot".to_owned()
            ]),
            Some("aiusage_copilot")
        );
        assert_eq!(
            settings_widget_deep_link([
                "--settings".to_owned(),
                "--settings-widget".to_owned(),
                "prayer".to_owned()
            ]),
            Some("prayer")
        );
        assert_eq!(
            settings_widget_deep_link(["--settings-widget=Prayer".to_owned()]),
            Some("prayer")
        );
    }

    #[test]
    fn resolves_registered_widget_aliases() {
        for (alias, canonical) in [
            ("claude", "aiusage_claude"),
            (" CODEx ", "aiusage_codex"),
            ("cursor", "aiusage_cursor"),
            ("copilot", "aiusage_copilot"),
            ("opencode", "aiusage_opencode"),
        ] {
            assert_eq!(
                settings_widget_deep_link([format!("--settings-widget={alias}")]),
                Some(canonical)
            );
        }
    }

    #[test]
    fn ignores_missing_blank_and_unknown_ids() {
        assert_eq!(settings_widget_deep_link(Vec::new()), None);
        assert_eq!(
            settings_widget_deep_link(["--settings-widget".to_owned()]),
            None
        );
        assert_eq!(
            settings_widget_deep_link(["--settings-widget".to_owned(), "   ".to_owned()]),
            None
        );
        assert_eq!(
            settings_widget_deep_link(["--settings-widget".to_owned(), "not-a-widget".to_owned()]),
            None
        );
    }

    #[test]
    fn localized_fallback_only_applies_to_missing_keys() {
        // A key every catalogue carries resolves to real text, never to the fallback.
        let known = t_or("DynamicIslandDock", "fallback-should-not-appear");
        assert_ne!(known, "fallback-should-not-appear");
        assert_eq!(
            t_or("MissingSettingsLabelForTest", "Use OpenTaskBar tray menu"),
            "Use OpenTaskBar tray menu"
        );
    }

    #[test]
    fn theme_error_mapper_localizes_coded_and_prefixed_errors() {
        assert_eq!(
            localize_theme_error("ErrorThemeMissing"),
            loc::t("ErrorThemeMissing")
        );
        assert_eq!(
            localize_theme_error("ErrorThemeInvalid: too many files"),
            loc::t("ErrorThemeInvalid")
        );
        assert_eq!(
            localize_theme_error("ErrorThemeInstall: access denied"),
            loc::t("ErrorThemeInstall")
        );
        assert_eq!(
            localize_theme_error("Built-in theme 'nord' cannot be overwritten."),
            loc::t("ErrorThemeInvalid")
        );
    }
}

impl SettingsView {
    pub(crate) fn disabled_hint_state(&self) -> DisabledHintState<'_> {
        DisabledHintState {
            focus_handles: &self.disabled_hint_focus,
            active_hint: self.active_disabled_hint.as_deref(),
        }
    }

    /// App animations, Focus Mode and the OS reduced-motion preference in one gate.
    pub(crate) fn settings_motion_reduced(&self) -> bool {
        !crate::dock::layout::effective_decorative_motion_enabled(
            self.settings.animations_enabled,
            self.settings.focus_mode,
        )
    }

    /// Card id that must keep the expanded grid slot: the open card or the one still
    /// animating closed.
    pub(crate) fn widget_card_open_id(&self) -> Option<&'static str> {
        self.expanded_widget.or(self.collapsing_widget)
    }

    /// Runs `then` once the user has consented to reading `wid`'s local AI
    /// CLI sign-in. Providers without a local credential source, and
    /// providers the user already consented to, run `then` immediately.
    /// Otherwise a native consent dialog is shown first: accepting records
    /// the consent (and invalidates the cached AI probe/identity so the
    /// newly readable local sign-in is picked up), then runs `then`;
    /// declining runs nothing, so the widget stays off and the next
    /// activation attempt asks again.
    pub(crate) fn with_ai_local_consent<F>(
        &mut self,
        wid: &'static str,
        cx: &mut Context<Self>,
        then: F,
    ) where
        F: FnOnce(&mut Self, &mut Context<Self>) + 'static,
    {
        if !widgets::telemetry::ai_requires_local_consent(wid)
            || widgets::telemetry::ai_local_consent_granted(&self.settings, wid)
        {
            then(self, cx);
            return;
        }
        let provider_name = widgets::telemetry::ai_provider_meta(wid)
            .map_or(wid, |meta| meta.name)
            .to_owned();
        let title = loc::t("AiUsageLocalConsentTitle");
        let message = loc::t_fmt(
            "AiUsageLocalConsentMessage",
            &[
                &provider_name,
                widgets::telemetry::ai_local_credential_source_hint(wid),
            ],
        );
        run_modal_then(
            cx,
            move || crate::ui::prompt::confirm_ai_local_consent(&title, &message),
            move |this, accepted, cx| {
                if accepted {
                    widgets::telemetry::record_ai_local_consent(&mut this.settings, wid);
                    this.invalidate_ai_identity(wid);
                    then(this, cx);
                }
                cx.notify();
            },
        );
    }

    /// Opens/closes a widget card without stacking animations. A monotonic generation
    /// prevents stale timers, and the next animation starts from the currently visible
    /// progress so a rapid reversal does not jump.
    pub(crate) fn toggle_widget_card(&mut self, wid: &'static str, cx: &mut Context<Self>) {
        if let Some(previous) = self.expanded_widget
            && previous != wid
        {
            self.widget_card_animations.remove(previous);
            self.widget_card_animation_start.remove(previous);
            self.collapsing_widget = None;
        }
        let now = std::time::Instant::now();
        let ms = settings_transition_ms(false);
        let from = self.widget_card_animation_start.get(wid).map_or_else(
            || {
                if self.expanded_widget == Some(wid) {
                    1.0
                } else {
                    0.0
                }
            },
            |(started, collapsing, from)| {
                widget_card_animation_current(*started, *collapsing, *from, now, ms)
            },
        );
        let collapsing = self.expanded_widget == Some(wid);
        self.expanded_widget = if collapsing { None } else { Some(wid) };
        if !collapsing {
            self.collapsing_widget = None;
        }
        self.begin_widget_card_animation(wid, collapsing, from, cx);
    }

    /// Starts one bounded card animation from `from` progress. Reduced motion resolves
    /// immediately and never leaves a transient collapsing card or a wake-up timer behind.
    fn begin_widget_card_animation(
        &mut self,
        wid: &'static str,
        collapsing: bool,
        from: f32,
        cx: &mut Context<Self>,
    ) {
        let reduced = self.settings_motion_reduced();
        let generation = self.widget_card_animation_generation.wrapping_add(1).max(1);
        self.widget_card_animation_generation = generation;
        if reduced {
            self.widget_card_animations.remove(wid);
            self.widget_card_animation_start.remove(wid);
            self.collapsing_widget = None;
            return;
        }
        self.widget_card_animations.insert(wid, generation);
        self.widget_card_animation_start.insert(
            wid,
            (std::time::Instant::now(), collapsing, from.clamp(0.0, 1.0)),
        );
        if collapsing {
            self.collapsing_widget = Some(wid);
        }
        let ms = settings_transition_ms(false);
        let entity = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(u64::from(ms) + 24))
                .await;
            let _ = entity.update(cx, |view, cx| {
                if view.widget_card_animations.get(wid).copied() != Some(generation) {
                    return;
                }
                view.widget_card_animations.remove(wid);
                view.widget_card_animation_start.remove(wid);
                if view.collapsing_widget == Some(wid) && view.expanded_widget != Some(wid) {
                    view.collapsing_widget = None;
                }
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod motion_tests {
    use super::*;

    #[test]
    fn page_slide_direction_reverses_with_sidebar_order() {
        assert_eq!(
            settings_page_slide_direction(SettingsPage::Dock, SettingsPage::Widgets),
            1.0
        );
        assert_eq!(
            settings_page_slide_direction(SettingsPage::About, SettingsPage::Dock),
            -1.0
        );
        assert_eq!(
            settings_page_slide_direction(SettingsPage::Dock, SettingsPage::Dock),
            1.0
        );
    }

    #[test]
    fn page_index_covers_every_sidebar_entry_once() {
        let mut indices: Vec<usize> = SettingsPage::TOP
            .iter()
            .chain(SettingsPage::BOTTOM.iter())
            .map(|page| settings_page_index(*page))
            .collect();
        indices.sort_unstable();
        assert_eq!(
            indices,
            (0..SettingsPage::TOP.len() + SettingsPage::BOTTOM.len()).collect::<Vec<_>>()
        );
    }

    #[test]
    fn reduced_motion_collapses_transition_duration() {
        assert_eq!(settings_transition_ms(true), 0);
        assert_eq!(
            settings_transition_ms(false),
            crate::design::tokens::MotionTokens::DIALOG_MS
        );
    }

    #[test]
    fn transition_offset_moves_toward_zero() {
        assert_eq!(settings_transition_offset(1.0, 0.0), 6.0);
        assert_eq!(settings_transition_offset(-1.0, 0.0), -6.0);
        assert_eq!(settings_transition_offset(1.0, 1.0), 0.0);
        assert_eq!(settings_transition_offset(1.0, 2.0), 0.0);
    }

    #[test]
    fn drawer_progress_reverses_from_the_current_frame() {
        assert_eq!(widget_card_animation_progress(0.0, 1.0, 0.0), 0.0);
        assert_eq!(widget_card_animation_progress(0.0, 1.0, 0.75), 0.75);
        assert_eq!(widget_card_animation_progress(1.0, 0.0, 0.0), 1.0);
        assert_eq!(widget_card_animation_progress(1.0, 0.0, 0.25), 0.75);
        // Reopening during a collapse resumes from the visible 40%, not from zero.
        assert_eq!(widget_card_animation_progress(0.4, 1.0, 0.0), 0.4);
        assert!((widget_card_animation_progress(0.4, 1.0, 0.5) - 0.7).abs() < 1e-6);
        assert_eq!(widget_card_animation_progress(0.4, 1.0, 1.0), 1.0);
        assert_eq!(widget_card_animation_progress(2.0, -1.0, 0.5), 0.5);
    }

    #[test]
    fn in_flight_progress_samples_the_current_direction() {
        let start = std::time::Instant::now();
        assert_eq!(
            widget_card_animation_current(
                start,
                false,
                0.0,
                start + Duration::from_millis(110),
                220
            ),
            0.5
        );
        assert_eq!(
            widget_card_animation_current(
                start,
                true,
                1.0,
                start + Duration::from_millis(110),
                220
            ),
            0.5
        );
        assert_eq!(
            widget_card_animation_current(
                start,
                true,
                0.6,
                start + Duration::from_millis(110),
                220
            ),
            0.3
        );
    }
}
