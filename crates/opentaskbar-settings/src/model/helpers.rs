#![allow(clippy::ref_as_ptr)]
#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(
    clippy::map_unwrap_or,
    clippy::redundant_closure_for_method_calls,
    clippy::struct_excessive_bools
)]
use crate::*;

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

/// Keeps only children that are still running. A live handle pins its PID, so a
/// reused PID can never receive our `WM_CLOSE`.
pub(crate) fn retain_live_children(children: &mut Vec<std::process::Child>) {
    children.retain_mut(|child| matches!(child.try_wait(), Ok(None)));
}

/// Drops the handles of exited Settings children so an idle dock holds none.
pub fn sweep_exited_settings_children() {
    if let Ok(mut children) = SETTINGS_CHILDREN.lock() {
        retain_live_children(&mut children);
    }
}

pub fn spawn_settings_window() {
    spawn_settings_window_for_section(None);
}

/// Spawns (or focuses) the Settings window, optionally navigating straight to `section`.
pub fn spawn_settings_window_for_section(
    section: Option<opentaskbar_core::external_command::SettingsSection>,
) {
    // Single-instance Settings: forward any section deep link and focus the live window instead
    // of starting a second process. (The `--settings` process also holds a named mutex, so a
    // racing launch still dedups.)
    if let Some(hwnd) = window_chrome::find_settings_window() {
        if let Some(section) = section {
            let link = window_chrome::DeepLink::for_section(section);
            if window_chrome::forward_settings_deep_link(hwnd, &link) {
                return;
            }
        } else {
            window_chrome::focus_settings_hwnd(hwnd);
            return;
        }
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
                retain_live_children(&mut children);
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
        // Animations live on the customization page; the slug stays as a deep link.
        SettingsSection::Animations | SettingsSection::Themes => SettingsPage::Themes,
        SettingsSection::Widgets => SettingsPage::Widgets,
        SettingsSection::DynamicIsland => SettingsPage::DynamicIsland,
        SettingsSection::Displays => SettingsPage::Displays,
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
    retain_live_children(&mut children);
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

pub use opentaskbar_ui::settings_search::SettingsPage;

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
    opentaskbar_design::tokens::MotionTokens::resolve_ms(
        opentaskbar_design::tokens::MotionTokens::DIALOG_MS,
        reduced_motion,
    )
}

/// Duration of the centered settings-search enter/exit transition (ms).
pub(crate) const SEARCH_ANIMATION_MS: u32 = 210;

/// View-owned transition clock for the settings search field moving between its
/// rest position at the top (`0.0`) and the centered content overlay (`1.0`).
///
/// Tracking the transition with a view-owned `Instant` instead of a re-keyed
/// `with_animation` ensures hover repaints and live typing never restart a
/// running or completed animation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SearchTransition {
    pub(crate) active: bool,
    pub(crate) from: f32,
    pub(crate) started: Option<std::time::Instant>,
}

impl SearchTransition {
    #[must_use]
    pub(crate) const fn idle() -> Self {
        Self {
            active: false,
            from: 0.0,
            started: None,
        }
    }

    #[must_use]
    pub(crate) const fn target(self) -> f32 {
        if self.active { 1.0 } else { 0.0 }
    }

    /// Evaluates `(progress, still_animating)` at `now`.
    /// When `reduced_motion` is true, snaps immediately to [`Self::target`].
    #[must_use]
    pub(crate) fn progress_at(self, now: std::time::Instant, reduced_motion: bool) -> (f32, bool) {
        let target = self.target();
        if reduced_motion {
            return (target, false);
        }
        let Some(started) = self.started else {
            return (target, false);
        };
        let duration = Duration::from_millis(u64::from(SEARCH_ANIMATION_MS));
        let elapsed = now.saturating_duration_since(started);
        if elapsed >= duration {
            return (target, false);
        }
        let t = elapsed.as_secs_f32() / duration.as_secs_f32();
        let eased = opentaskbar_design::tokens::cubic_ease_out(t);
        let progress = self.from + (target - self.from) * eased;
        (progress.clamp(0.0, 1.0), true)
    }

    /// Switches target state (`true` = centered, `false` = rest), reversing smoothly
    /// from the current mid-flight progress without restarting if already in `next_active`.
    pub(crate) fn set_active(
        &mut self,
        next_active: bool,
        now: std::time::Instant,
        reduced_motion: bool,
    ) {
        if self.active == next_active {
            return;
        }
        let (current, _) = self.progress_at(now, reduced_motion);
        self.active = next_active;
        if reduced_motion {
            self.from = self.target();
            self.started = None;
        } else {
            self.from = current;
            self.started = Some(now);
        }
    }

    /// Marks a finished transition as settled so no more animation frames are requested.
    pub(crate) fn settle(&mut self) {
        self.from = self.target();
        self.started = None;
    }
}

/// Extracts a printable, non-whitespace character from a `KeyDownEvent` suitable
/// for starting type-anywhere search. Rejects modified shortcuts, control keys,
/// navigation keys, Space (reserved for button/switch activation), and active IME.
#[must_use]
pub(crate) fn printable_search_char(event: &KeyDownEvent) -> Option<String> {
    let stroke = &event.keystroke;
    if stroke.is_ime_in_progress()
        || stroke.modifiers.control
        || stroke.modifiers.alt
        || stroke.modifiers.platform
        || stroke.modifiers.function
    {
        return None;
    }
    let ch_str = stroke.key_char.as_deref()?;
    let mut chars = ch_str.chars();
    match (chars.next(), chars.next()) {
        (Some(ch), None) if !ch.is_control() && !ch.is_whitespace() => Some(ch_str.to_owned()),
        _ => None,
    }
}

/// Vertical offset in DIP for the page transition's initial state.
pub(crate) fn settings_transition_offset(direction: f32, progress: f32) -> f32 {
    direction * 6.0 * (1.0 - progress.clamp(0.0, 1.0))
}

/// Display label for a widget filter/category value stored in `widget_filter`.
pub fn category_label(category: &str) -> String {
    match category {
        "All" => loc::t(loc::Key::WidgetCategoryAll).to_owned(),
        "Active" => loc::t(loc::Key::Active).to_owned(),
        other => loc::t(widgets::category_i18n_key(other)).to_owned(),
    }
}

/// Segoe Fluent Icons: horizontal resize for width, vertical resize for height, and a
/// spacing bar for gaps, so the Dock layout rows no longer repeat one glyph.
pub const DOCK_WIDTH_GLYPH: &str = "\u{E745}";
pub const DOCK_HEIGHT_GLYPH: &str = "\u{E746}";
pub const DOCK_GAP_GLYPH: &str = "\u{E76F}";

/// Canonical definitions live with the search catalog in `opentaskbar-ui`
/// (shared with the settings search builder); re-exported for existing paths.
pub use opentaskbar_ui::settings_search::{dock_height_has_value, dock_width_has_value};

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
    ("weekprogress", "\u{E8C0}"),
    ("monthprogress", "\u{E8BF}"),
    ("yearprogress", "\u{E81E}"),
    ("stopwatch", "\u{E916}"),
    ("countdown", "\u{EA8F}"),
    ("stats", "\u{E9D9}"),
    ("netspeed", "\u{E8AB}"),
    ("battery", "\u{E850}"),
    ("powermode", "\u{EC4A}"),
    ("bluetoothbattery", "\u{E702}"),
    ("storage", "\u{EDA2}"),
    ("media", "\u{E8D6}"),
    ("audio", "\u{E995}"),
    ("brightness", "\u{E706}"),
    ("quicksettings", "\u{E9E9}"),
    ("keyboard", "\u{E765}"),
    ("focus", "\u{E7C8}"),
    ("awake", opentaskbar_widgets_ui::awake::AWAKE_GLYPH_STR),
    (
        "screentime",
        opentaskbar_widgets_ui::screen_time::SCREEN_TIME_GLYPH_STR,
    ),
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
    ("kick", "\u{E93E}"),
];
pub const AI_USAGE_GLYPH: &str = "\u{E99A}";
pub const DEVELOPER_WIDGET_GLYPH: &str = "\u{E943}";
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
        "RevealDockOnAttention" => "RevealDockOnAttentionDescription",
        "CurrentDesktopOnly" => "CurrentDesktopOnlyDescription",
        "ShowStartButton" => "SettingDescShowStartButton",
        "ShowSearchButton" => "SettingDescShowSearchButton",
        "ShowTaskViewButton" => "SettingDescShowTaskViewButton",
        "ShowNotificationCenterButton" => "SettingDescShowNotificationCenterButton",
        "StartButtonColor" => "SettingDescStartButtonColor",
        "SearchButtonColor" => "SettingDescSearchButtonColor",
        "TaskViewButtonColor" => "SettingDescTaskViewButtonColor",
        "TrayApps" => "SettingDescTrayApps",
        "RecycleBin" => "SettingDescRecycleBin",
        "WidgetShowDesktop" => "WidgetShowDesktopDescription",
        "MiddleClickAction" => "SettingDescMiddleClickAction",
        "AppVolumeControl" => "SettingDescAppVolumeControl",
        "Theme" => "SettingDescTheme",
        "DockCornerRadius" => "DockCornerRadiusDescription",
        "GlassBlurLabel" => "SettingDescGlassBlur",
        "GlassSaturationLabel" => "SettingDescGlassSaturation",
        "GlassEdgeGlowLabel" => "SettingDescGlassEdgeGlow",
        "GlassReadabilityLabel" => "SettingDescGlassReadability",
        "SmartGlass" => "SettingDescSmartGlass",
        "AppearanceShare" => "SettingDescAppearanceShare",
        "GlassPointerLightLabel" => "SettingDescGlassPointerLight",
        "GlassMaterialLabel" => "SettingDescGlassMaterial",
        "SurfaceDock" => "SettingDescSurfaceDock",
        "SurfaceMenu" => "SettingDescSurfaceMenu",
        "SurfaceWidget" => "SettingDescSurfaceWidget",
        "SurfaceSettings" => "SettingDescSurfaceSettings",
        "SurfaceOpacityLabel:Dock" => "SettingDescSurfaceOpacityDock",
        "SurfaceOpacityLabel:Menu" => "SettingDescSurfaceOpacityMenu",
        "SurfaceOpacityLabel:Widget" => "SettingDescSurfaceOpacityWidget",
        "SurfaceOpacityLabel:Settings" => "SettingDescSurfaceOpacitySettings",
        "IconStyle" => "SettingDescIconStyle",
        "AppIconStyles" => "SettingDescAppIconStyles",
        "ThemeBrushPicker" => "SettingDescThemeBrushPicker",
        "Animations" => "AnimationsDescription",
        "Magnification" => "MagnificationDescription",
        "FisheyeIntensity" => "SettingDescFisheyeIntensity",
        "AnimationFps" => "SettingDescAnimationFps",
        "MicroAnimations" => "SettingDescMicroAnimations",
        "WidgetDensityOverrideClock"
        | "WidgetDensityOverrideWeather"
        | "WidgetDensityOverrideStats" => "SettingDescWidgetDensity",
        "AiUsageRingLabel" => "SettingDescAiUsageRing",
        "ClockFormat24Hour" => "SettingDescClockFormat24Hour",
        "ClockShowSeconds" => "SettingDescClockShowSeconds",
        "DateStyleDayShort" => "SettingDescDateStyleDayShort",
        "ClockDateLayout" => "SettingDescClockDateLayout",
        "ClockDateFormat" => "SettingDescClockDateFormat",
        "ClockAppearance" => "SettingDescClockAppearance",
        "ClockSecondHand" => "SettingDescClockSecondHand",
        "ClockFontFamily" => "SettingDescClockFontFamily",
        "UiFontFamily" => "SettingDescUiFontFamily",
        "WeatherHourlyForecast" => "SettingDescWeatherHourlyForecast",
        "WeatherRainCountdown" => "SettingDescWeatherRainCountdown",
        "StatsMiniGraphs" => "SettingDescStatsMiniGraphs",
        "StatsTemperatureCard" => "SettingDescStatsTemperatureCard",
        "NetSpeedDailyUsage" => "SettingDescNetSpeedDailyUsage",
        "NetSpeedLatencyCheck" => "SettingDescNetSpeedLatencyCheck",
        "NetSpeedLatencyTarget" => "SettingDescNetSpeedLatencyTarget",
        "WirelessBatteryPartsSummary" => "SettingDescWirelessBatteryPartsSummary",
        "MediaCoverProgress" => "SettingDescMediaCoverProgress",
        "AiUsageForecast" => "SettingDescAiUsageForecast",
        "AiUsageComparison" => "SettingDescAiUsageComparison",
        "CryptoCandles" => "SettingDescCryptoCandles",
        "FinancePriceAlerts" | "FinancePriceAlerts:Stock" => "SettingDescFinancePriceAlerts",
        "GitHubContributionCalendar" => "SettingDescGitHubContributionCalendar",
        "ScreenTimeGoalRingDetails" => "SettingDescScreenTimeGoalRingDetails",
        "ScreenTimeMostUsedApp" => "SettingDescScreenTimeMostUsedApp",
        "FocusStreak" => "SettingDescFocusStreak",
        "FocusDailySessions" => "SettingDescFocusDailySessions",
        "StorageDiskHealth" => "SettingDescStorageDiskHealth",
        "StorageLiveThroughput" => "SettingDescStorageLiveThroughput",
        "PowerModeAppearance" => "SettingDescPowerModeAppearance",
        "PowerModeLabelMode" => "SettingDescPowerModeLabelMode",
        "PowerModeColorEmphasis" => "SettingDescPowerModeColorEmphasis",
        "WorldClockWatchlist" => "WorldClockWatchlistDesc",
        "PrayerCountryLabel" => "SettingDescWeatherCountry",
        "PrayerCityLabel" => "SettingDescWeatherCity",
        "PrayerMethodLabel" => "WidgetPrayerDescription",
        "PrayerReminders" => "PrayerRemindersDesc",
        "PrayerReminderAtTime" => "PrayerRemindersDesc",
        "SocialYoutubeChannelLabel" => "SettingDescSocialYoutubeChannel",
        "SocialYoutubeApiKeyLabel" => "SettingDescSocialYoutubeApiKey",
        "MarketsPrimarySymbol" => "SettingDescMarketsPrimarySymbol",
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
        "NetSpeedAppearance" => "SettingDescNetSpeedAppearance",
        "NetSpeedUnit" => "SettingDescNetSpeedUnit",
        "NetSpeedPollSeconds" => "SettingDescNetSpeedPollSeconds",
        "NetSpeedShowIcon" => "SettingDescNetSpeedShowIcon",
        "NetSpeedShowDecimals" => "SettingDescNetSpeedShowDecimals",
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
        "ScreenTimeTrackingEnabled" => "SettingDescScreenTimeTracking",
        "ScreenTimeClearHistory" => "SettingDescScreenTimeClearHistory",
        "ScreenTimeDailyGoalSecs" => "SettingDescScreenTimeDailyGoal",
        "ScreenTimeDurationFormat" => "SettingDescScreenTimeDurationFormat",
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
    WIDGET_GLYPHS
        .iter()
        .find(|(key, _)| *key == id)
        .map_or(FALLBACK_WIDGET_GLYPH, |(_, glyph)| *glyph)
}

/// Every country's flag is bundled as `flags/<ISO-2>.png`, so the picker needs no network.
pub fn country_flag_path(country: &str) -> Option<SharedString> {
    country_city::country_code_for(country).map(|code| SharedString::from(fonts::flag_path(&code)))
}

/// Only widget-specific rows count here. Every editor also has placement and optional density.
#[cfg(test)]
pub fn widget_has_card_drawer(id: &str) -> bool {
    widgets::descriptor_for(id).is_some_and(|w| w.has_settings)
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

/// Sizes the Settings dialog to a responsive percentage of the target monitor's
/// work area (72% width × 80% height, clamped between `WIN_W×WIN_H` and
/// `MAX_WIN_W×MAX_WIN_H`) while still shrinking to fit small/high-DPI work areas.
/// `work` is in DIP.
pub fn fit_settings_size(work: Option<gpui::Size<gpui::Pixels>>) -> gpui::Size<gpui::Pixels> {
    pub(crate) const MARGIN: f32 = 16.0;
    pub(crate) const FLOOR_W: f32 = 360.0;
    pub(crate) const FLOOR_H: f32 = 320.0;
    pub(crate) const WIDTH_RATIO: f32 = 0.72;
    pub(crate) const HEIGHT_RATIO: f32 = 0.80;
    pub(crate) const MAX_WIN_W: f32 = 1560.0;
    pub(crate) const MAX_WIN_H: f32 = 980.0;
    let Some(work) = work else {
        return size(px(WIN_W), px(WIN_H));
    };
    let work_w = f32::from(work.width);
    let work_h = f32::from(work.height);
    if !(work_w.is_finite() && work_h.is_finite()) || work_w <= 0.0 || work_h <= 0.0 {
        return size(px(WIN_W), px(WIN_H));
    }
    let avail_w = (work_w - MARGIN * 2.0).max(FLOOR_W.min(work_w));
    let avail_h = (work_h - MARGIN * 2.0).max(FLOOR_H.min(work_h));
    let target_w = (work_w * WIDTH_RATIO).clamp(WIN_W, MAX_WIN_W);
    let target_h = (work_h * HEIGHT_RATIO).clamp(WIN_H, MAX_WIN_H);
    let w = target_w.min(avail_w);
    let h = target_h.min(avail_h);
    size(px(w.floor()), px(h.floor()))
}

/// Maps `theme_packs` error codes (`"ErrorThemeInvalid: ..."`, `"ErrorThemeMissing"`,
/// `"ErrorThemeInstall: ..."`, built-in overwrite errors) to localized user-facing text.
pub fn localize_theme_error(error: &str) -> String {
    let trimmed = error.trim();
    if trimmed == "ErrorThemeMissing" || trimmed.starts_with("ErrorThemeMissing:") {
        loc::t(loc::Key::ErrorThemeMissing).to_owned()
    } else if trimmed == "ErrorThemeInstall" || trimmed.starts_with("ErrorThemeInstall:") {
        loc::t(loc::Key::ErrorThemeInstall).to_owned()
    } else if trimmed == "ErrorThemeInvalid"
        || trimmed.starts_with("ErrorThemeInvalid:")
        || trimmed.starts_with("Built-in theme ")
    {
        loc::t(loc::Key::ErrorThemeInvalid).to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// `--settings-widget <id>`: opens Settings straight on the Widgets page with that card expanded.
///
/// Returns an owned catalog ID so custom-widget descriptors can safely outlive
/// the registry snapshot that resolved them. Unknown values are a silent no-op
/// instead of an empty drawer.
pub fn settings_widget_deep_link<I: IntoIterator<Item = String>>(args: I) -> Option<String> {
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
        .map(|w| w.id.to_string())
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

impl ActiveTextField {
    /// Masked fields expose only bullets to assistive technology, never their text.
    pub(crate) const fn is_secret(self) -> bool {
        matches!(
            self,
            Self::StockMarketSecret
                | Self::GitHubActivitySecret
                | Self::AnalyticsSecret(_)
                | Self::SocialSecret(_)
        )
    }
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

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum WidgetEditor {
    General,
    Widget(String),
}

pub(crate) struct WidgetPanel {
    pub editor: WidgetEditor,
    pub baseline: DockSettings,
    pub scroll: ScrollHandle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ThemeNavFilter {
    All,
    BuiltIn,
    Custom,
    Glass,
    Surfaces,
    TypographyOled,
    Animations,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ThemeSurfaceTab {
    Dock,
    Menu,
    Widget,
    Settings,
}

pub(crate) struct SettingsScrollDrag {
    pub handle: ScrollHandle,
    pub start_y: f32,
    pub start_offset: f32,
}

/// Presentation a cached PlainUI text input was last configured with.
///
/// `TextInputState` keeps its style, placeholder, masking and accessible name
/// in private fields, so the cache compares the complete resolved
/// [`plainui::theme::Theme`] (it derives `PartialEq`) together with the
/// placeholder and masking instead of a hand-picked subset of tokens.
#[derive(Clone, PartialEq)]
pub(crate) struct PlainInputSpec {
    pub(crate) placeholder: String,
    pub(crate) password: bool,
    pub(crate) theme: plainui::theme::Theme,
    pub(crate) paragraph_direction: plainui::text::text_engine::ParagraphDirection,
}

impl PlainInputSpec {
    pub(crate) fn new(
        placeholder: &str,
        password: bool,
        theme: plainui::theme::Theme,
        paragraph_direction: plainui::text::text_engine::ParagraphDirection,
    ) -> PlainInputSpec {
        PlainInputSpec {
            placeholder: placeholder.to_owned(),
            password,
            theme,
            paragraph_direction,
        }
    }
}

/// Cached PlainUI input entity together with the presentation it renders with.
pub(crate) struct PlainInput {
    pub(crate) entity: gpui::Entity<plainui::components::TextInputState>,
    pub(crate) spec: PlainInputSpec,
}

pub struct SettingsView {
    pub page: SettingsPage,
    pub(crate) selected_account_provider: &'static str,
    pub(crate) widget_list_view: bool,
    pub(crate) widget_category: &'static str,
    pub(crate) theme_nav_filter: ThemeNavFilter,
    pub(crate) theme_surface_tab: ThemeSurfaceTab,
    /// `(is_dark, theme generation, theme root mtime, cards)`: an accent change,
    /// a theme reload or an external pack edit invalidates the gallery.
    pub(crate) theme_packs_cache: Option<(
        bool,
        u64,
        Option<std::time::SystemTime>,
        Vec<crate::pages::themes::ThemeCardSpec>,
    )>,
    /// Look, size, scale and live backdrop state of the last glass sync.
    pub(crate) last_glass_sync: Option<(SpatialGlassConfig, u32, u32, u32, bool)>,
    pub(crate) system_is_dark: bool,
    pub(crate) theme_studio_open: bool,
    pub(crate) theme_studio_focus: FocusHandle,
    pub(crate) theme_studio_scroll: ScrollHandle,
    /// Draft baseline for the open Theme Studio session; closing the studio restores it.
    pub(crate) theme_prev_snapshot: Option<DockSettings>,
    /// Tracks floating Save/Cancel pill visibility transitions for enter/exit animation.
    pub(crate) save_bar_visible: bool,
    pub(crate) save_bar_ever_shown: bool,
    pub(crate) save_bar_anim_gen: u64,
    pub focus: FocusHandle,
    #[allow(dead_code)] // retained for the test fixture surface
    pub(crate) settings_window_size: gpui::Size<gpui::Pixels>,
    pub(crate) disabled_hint_focus: HashMap<String, FocusHandle>,
    /// One stable focus handle per rendered toggle switch, keyed by element id, so
    /// Tab order and keyboard focus survive re-renders of the `&self` page builders.
    pub(crate) switch_focus: std::cell::RefCell<HashMap<gpui::ElementId, FocusHandle>>,
    pub(crate) plain_inputs: std::cell::RefCell<HashMap<String, PlainInput>>,
    pub(crate) active_disabled_hint: Option<String>,
    /// Header search field. UTF-16 offsets keep the GPUI platform input handler and the
    /// rendered caret in agreement even for non-ASCII (e.g. Turkish) text.
    pub search_text: String,
    pub search_selection: Range<usize>,
    pub search_focus: FocusHandle,
    /// View-owned transition between the top rest trigger and the centered search overlay.
    pub(crate) typing: search_motion::Typing,
    pub(crate) result_rows: search_motion::Rows,
    pub(crate) widget_grid: search_motion::Grid,
    pub(crate) search_transition: SearchTransition,
    /// Currently highlighted row in the centered search results list (moved by Up/Down).
    pub(crate) search_selected_index: usize,
    /// Dedicated scroll state for the centered search results overlay so searching
    /// never disturbs the underlying page's scroll position.
    pub(crate) search_results_scroll: ScrollHandle,
    /// Focus handle captured before entering centered search so Esc/clear returns focus.
    pub(crate) search_return_focus: Option<FocusHandle>,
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
    /// Per-provider API key/token and widget input buffers & focus handles (secrets are masked
    /// in UI and never persisted to settings.json; written only to Windows DPAPI and cleared).
    pub widget_input_buffers: HashMap<&'static str, String>,
    pub widget_input_selections: HashMap<&'static str, Range<usize>>,
    pub widget_input_focus: HashMap<&'static str, FocusHandle>,
    /// Masked Market Data API key buffer; only the encrypted DPAPI value persists.
    pub stock_market_secret_buffer: String,
    pub stock_market_secret_selection: Range<usize>,
    pub stock_market_secret_focus: FocusHandle,
    pub screen_time_last_clear: Option<std::time::Instant>,
    pub stock_market_key_status: Option<String>,
    /// Masked GitHub personal access token buffer. Only the encrypted DPAPI value persists.
    pub github_activity_secret_buffer: String,
    pub github_activity_secret_selection: Range<usize>,
    pub github_activity_secret_focus: FocusHandle,
    pub github_activity_key_status: Option<String>,
    pub github_activity_repository_status: Option<String>,
    pub(crate) insight_status: Option<(&'static str, String)>,
    pub email_accounts: Vec<widgets::telemetry::EmailConnectedAccount>,
    pub email_credentials_present: bool,
    pub email_client_id_changed: bool,
    pub email_status: Option<String>,
    pub email_advanced_open: bool,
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
    /// Cached cross-process AI provider refresh timestamps (non-secret), used to resolve
    /// the live account-row robot icon state without hitting disk on every render.
    pub ai_refresh_records: HashMap<String, widgets::telemetry::AiProviderRefreshRecord>,
    pub(crate) holiday_reports: Vec<(
        opentaskbar_core::settings::HolidayRegion,
        widgets::telemetry::holidays::Report,
    )>,
    pub(crate) holiday_busy: bool,
    /// Periodic live-refresh watcher active only while the AI Accounts page is visible.
    pub(crate) ai_state_poll_task: Option<gpui::Task<()>>,
    pub settings: DockSettings,
    pub(crate) widget_previews: Option<std::rc::Rc<WidgetPreviews>>,
    pub(crate) icon_previews: std::cell::RefCell<Option<crate::icon_previews::IconPreviews>>,
    pub widget_runtime: widgets::WidgetRuntime,
    /// Localized error message from the last failed custom-widget management action (open/edit/remove),
    /// paired with the widget's manifest hash so stale errors are pruned on external removal/recreation.
    pub custom_widget_errors: HashMap<String, (Option<String>, String)>,
    /// Last rendered page and start time of its in-progress transition.
    /// Any navigation path (sidebar, search, deep link) is detected during render.
    pub(crate) last_rendered_page: SettingsPage,
    pub(crate) page_transition_started: Option<std::time::Instant>,
    pub(crate) page_slide_direction: f32,
    pub open_dropdown: Option<String>,
    /// Location (`worldclock@<city>`, `prayer@<place>`) the appearance picker edits;
    /// `None` edits the look shared by every location.
    pub(crate) chip_look_scope: Option<String>,
    pub startup_enabled: bool,
    pub(crate) startup_elevated: bool,
    /// Localized error key from the last startup write/read (empty when both succeeded).
    pub startup_status: String,
    pub uri_protocol_registered: bool,
    /// Localized status feedback from the last `opentaskbar://` protocol toggle.
    pub uri_protocol_status: String,
    pub scroll_handle: ScrollHandle,
    pub sidebar_scroll_handle: ScrollHandle,
    pub(crate) account_list_scroll: ScrollHandle,
    pub(crate) scrollbar_drag: Option<SettingsScrollDrag>,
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
    pub(crate) font_downloads: FontDownloads,
    /// Cached installed Windows font families for the in-app searchable font dropdown.
    pub installed_fonts: Vec<String>,
    pub font_picker: SearchableDropdownState,
    pub font_picker_focus: FocusHandle,
    pub recording_hotkey: Option<HotkeyRecording>,
    pub recording_generation: u64,
    pub hotkey_error: Option<(HotkeySlot, String)>,
    pub theme_status: String,
    pub(crate) appearance_share: crate::pages::themes::AppearanceShare,
    /// True while the native "discard unsaved changes?" dialog for a close
    /// request is open, so repeated X / Alt+F4 requests cannot stack dialogs.
    pub(crate) close_confirm_pending: bool,
    /// When true, this window was opened from Preview Studio and must not
    /// write `settings.json`, touch DPAPI secrets, register as the real
    /// Settings single-instance window, or start background telemetry.
    pub(crate) isolated_preview: bool,
    #[cfg(test)]
    pub(crate) test_settings_path: Option<std::path::PathBuf>,
    /// Generation guard and task for a held +/- stepper. No timer exists while idle.
    pub stepper_repeat_generation: u64,
    pub stepper_repeat_task: Option<gpui::Task<()>>,
    /// True after a held step changed a value; release marks one dirty state.
    pub stepper_repeat_dirty: bool,
    pub saved_settings: DockSettings,
    pub update_status: String,
    pub update_release: Option<update::Release>,
    pub(crate) widget_panel: Option<WidgetPanel>,
    // Settings features
    pub backup_status: String,
    pub backup_preview: Option<BackupPreview>,
    /// Sections selected for the next diagnostic package; changing them
    /// invalidates the preview so saved bytes always match what was shown.
    pub diagnostic_sections: opentaskbar_platform::diagnostics::SectionSet,
    /// Collected package held in memory until the user saves or cancels it.
    pub diagnostic_preview: Option<opentaskbar_platform::diagnostics::DiagnosticSnapshot>,
    /// Index into `diagnostic_preview.files()` for the content pane.
    pub diagnostic_selected_file: usize,
    pub diagnostic_status: String,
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
    pub(crate) weather_place_results: Vec<opentaskbar_widgets::telemetry::PlaceSuggestion>,
    /// Bumped on every keystroke so only the newest place search lands.
    pub(crate) weather_place_search_generation: u64,
    /// District list fetched for the picked city, shown before anything is
    /// typed, keyed by `country-code|city` so a city change never shows the
    /// previous city's districts.
    pub(crate) weather_district_cache:
        Option<(String, Vec<opentaskbar_widgets::telemetry::PlaceSuggestion>)>,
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
    pub token_name: String,
    pub token_apply_status: String,
    // Shared Figma-style color & gradient brush picker modal state.
    pub brush_picker_open: bool,
    /// Brush state captured when the picker opened; Close restores it.
    pub brush_snapshot: Option<(Hsv, u8, Vec<opentaskbar_design::tokens::Rgba>, usize)>,
    /// Drag offset of the movable picker card, in DIPs.
    pub brush_modal_offset: (f32, f32),
    /// Last pointer position while dragging the card header.
    pub brush_drag_origin: Option<(f32, f32)>,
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
    pub brush_stops: Vec<opentaskbar_design::tokens::Rgba>,
    pub brush_selected_stop: usize,
    pub brush_hex: String,
    /// UTF-16 caret/selection of the HEX field, edited by the shared text primitives.
    pub brush_hex_selection: Range<usize>,
    /// Clear Crystal optical glass host (`topmost = false`) underneath GPUI's DComp swapchain.
    pub spatial_glass: Option<SpatialGlassHost>,
    pub last_glass_hwnd_state: Option<(bool, bool, bool)>,
    pub ai_status: String,
    /// Authoritative monitor snapshot shared by the Displays page and widget placement drawers.
    pub display_monitors: Vec<win32::MonitorInfo>,
    /// Optional Windows CCD EDID friendly names keyed by lowercased GDI device name.
    pub display_friendly_names: HashMap<String, String>,
    /// UI-only selected monitor device name on the Displays page; never mutates `target_display`.
    pub selected_display: Option<String>,
    /// Grab offset inside the Dynamic Island preview capsule, preserved across rerenders during drag.
    pub island_drag_grab_offset: Option<(String, f32)>,
    /// Grab offset inside the Dock preview bar, preserved across rerenders during drag.
    pub dock_drag_grab_offset: Option<(String, f32)>,
    #[cfg(test)]
    pub(crate) dock_track_test_bounds:
        std::cell::RefCell<HashMap<usize, gpui::Bounds<gpui::Pixels>>>,
}

pub struct DisabledHintState<'a> {
    pub(crate) focus_handles: &'a HashMap<String, FocusHandle>,
    pub(crate) active_hint: Option<&'a str>,
}

/// One channel of the brush colour driven by a picker bar. Saturation and
/// value are edited on the 2D SV field, not on a separate bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrushComponent {
    Hue,
    Alpha,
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
    ShellButton(opentaskbar_ui::chip_spec::ShellButton),
    DynamicIslandBackground,
    WidgetGlass,
}

/// Locale key naming the colour setting of a Start, Search or Task View icon.
/// Returns `None` for shell buttons that always follow the theme.
pub(crate) fn shell_color_key(
    kind: opentaskbar_ui::chip_spec::ShellButton,
) -> Option<&'static str> {
    match kind {
        opentaskbar_ui::chip_spec::ShellButton::Start => Some("StartButtonColor"),
        opentaskbar_ui::chip_spec::ShellButton::Search => Some("SearchButtonColor"),
        opentaskbar_ui::chip_spec::ShellButton::TaskView => Some("TaskViewButtonColor"),
        opentaskbar_ui::chip_spec::ShellButton::NotificationCenter => None,
    }
}

pub(crate) fn shell_color_slot(
    settings: &mut DockSettings,
    kind: opentaskbar_ui::chip_spec::ShellButton,
) -> Option<&mut Option<String>> {
    match kind {
        opentaskbar_ui::chip_spec::ShellButton::Start => Some(&mut settings.start_button_color),
        opentaskbar_ui::chip_spec::ShellButton::Search => Some(&mut settings.search_button_color),
        opentaskbar_ui::chip_spec::ShellButton::TaskView => {
            Some(&mut settings.task_view_button_color)
        }
        opentaskbar_ui::chip_spec::ShellButton::NotificationCenter => None,
    }
}

#[cfg(test)]
pub(crate) fn widget_placement_choices(
    monitors: &[win32::MonitorInfo],
    friendly_names: &HashMap<String, String>,
) -> Vec<(Option<String>, String)> {
    let dock = loc::t(loc::Key::DynamicIslandDock);
    let island = loc::t(loc::Key::DynamicIslandTitle);
    let all_displays = loc::t(loc::Key::DynamicIslandAllDisplays);
    let both = format!("{dock} + {island}");
    let mut choices = vec![(None, dock.to_owned())];
    for (index, mon) in monitors.iter().enumerate() {
        choices.push((
            Some(format!(
                "{}:{}",
                dynamic_island::DOCK_DISPLAY_PLACEMENT_PREFIX,
                mon.settings_id()
            )),
            format!(
                "{dock}: {}",
                monitor_option_label(index, mon, friendly_names)
            ),
        ));
    }
    choices.extend([(
        Some(settings::DYNAMIC_ISLAND_ALL_DISPLAYS.to_owned()),
        format!("{island}: {all_displays}"),
    )]);
    for (index, mon) in monitors.iter().enumerate() {
        choices.push((
            Some(mon.settings_id().to_owned()),
            format!(
                "{island}: {}",
                monitor_option_label(index, mon, friendly_names)
            ),
        ));
    }
    choices.push((Some("both".to_owned()), format!("{both}: {all_displays}")));
    for (index, mon) in monitors.iter().enumerate() {
        choices.push((
            Some(format!("both:{}", mon.settings_id())),
            format!(
                "{both}: {}",
                monitor_option_label(index, mon, friendly_names)
            ),
        ));
    }
    choices
}

/// The independent surface part of a widget placement. Legacy values remain
/// unchanged; only pairs that cannot be represented by the old single target
/// use the `surfaces:` encoding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WidgetPlacementSurface {
    Dock,
    DynamicIsland,
    Both,
}

pub(crate) type WidgetPlacementTarget = dynamic_island::WidgetPlacementTarget;
pub(crate) type WidgetPlacementTargets = dynamic_island::WidgetPlacementTargets;

/// Decodes the legacy value or the independent surface representation used
/// when Dock and Dynamic Island target different displays.
pub(crate) fn split_widget_placement_targets(placement: Option<&str>) -> WidgetPlacementTargets {
    dynamic_island::widget_placement_targets(placement)
}

/// Encodes independent surface targets, retaining the legacy spelling when
/// the selected pair has an unambiguous historical representation.
pub(crate) fn join_widget_placement_targets(targets: &WidgetPlacementTargets) -> Option<String> {
    dynamic_island::encode_widget_placement_targets(targets)
}

pub(crate) fn widget_placement_surface_for_targets(
    targets: &WidgetPlacementTargets,
) -> WidgetPlacementSurface {
    match (
        targets.dock != WidgetPlacementTarget::Disabled,
        targets.island != WidgetPlacementTarget::Disabled,
    ) {
        (true, true) => WidgetPlacementSurface::Both,
        (true, false) => WidgetPlacementSurface::Dock,
        // A validated profile cannot contain none/none. If an older or
        // hand-edited profile does, keep the widget on the safe Dock default
        // so the selector can recover it without silently enabling Island.
        (false, false) => WidgetPlacementSurface::Dock,
        (false, true) => WidgetPlacementSurface::DynamicIsland,
    }
}

/// Applies a first-stage surface choice while retaining existing independent
/// display choices whenever both surfaces remain enabled.
pub(crate) fn widget_placement_targets_for_surface(
    current: &WidgetPlacementTargets,
    surface: WidgetPlacementSurface,
) -> WidgetPlacementTargets {
    let fallback = if current.dock != WidgetPlacementTarget::Disabled {
        current.dock.clone()
    } else if current.island != WidgetPlacementTarget::Disabled {
        current.island.clone()
    } else {
        WidgetPlacementTarget::All
    };
    match surface {
        WidgetPlacementSurface::Dock => WidgetPlacementTargets {
            dock: if current.dock == WidgetPlacementTarget::Disabled {
                fallback
            } else {
                current.dock.clone()
            },
            island: WidgetPlacementTarget::Disabled,
        },
        WidgetPlacementSurface::DynamicIsland => WidgetPlacementTargets {
            dock: WidgetPlacementTarget::Disabled,
            island: if current.island == WidgetPlacementTarget::Disabled {
                fallback
            } else {
                current.island.clone()
            },
        },
        WidgetPlacementSurface::Both => WidgetPlacementTargets {
            dock: if current.dock == WidgetPlacementTarget::Disabled {
                fallback.clone()
            } else {
                current.dock.clone()
            },
            island: if current.island == WidgetPlacementTarget::Disabled {
                fallback
            } else {
                current.island.clone()
            },
        },
    }
}

pub(crate) fn widget_placement_display(target: &WidgetPlacementTarget) -> Option<&str> {
    match target {
        WidgetPlacementTarget::Display(display) => Some(display),
        WidgetPlacementTarget::Disabled
        | WidgetPlacementTarget::All
        | WidgetPlacementTarget::Displays(_)
        | WidgetPlacementTarget::AllExcept(_) => None,
    }
}

pub(crate) fn widget_placement_scope_label(
    target: &WidgetPlacementTarget,
    monitors: &[win32::MonitorInfo],
    friendly_names: &HashMap<String, String>,
) -> Option<String> {
    let (excluded, displays) = match target {
        WidgetPlacementTarget::Displays(displays) => (false, displays),
        WidgetPlacementTarget::AllExcept(displays) => (true, displays),
        WidgetPlacementTarget::Disabled
        | WidgetPlacementTarget::All
        | WidgetPlacementTarget::Display(_) => return None,
    };
    if displays.is_empty() {
        return None;
    }
    let labels = displays
        .iter()
        .map(|display| {
            monitors
                .iter()
                .enumerate()
                .find(|(_, monitor)| monitor.settings_id().eq_ignore_ascii_case(display))
                .map(|(index, monitor)| monitor_option_label(index, monitor, friendly_names))
                .unwrap_or_else(|| display.clone())
        })
        .collect::<Vec<_>>();
    let scope = labels.join(", ");
    Some(if excluded {
        format!("{} - {scope}", loc::t(loc::Key::DynamicIslandAllDisplays))
    } else {
        scope
    })
}

pub(crate) fn widget_placement_target(display: Option<&str>) -> WidgetPlacementTarget {
    display
        .map(str::trim)
        .filter(|display| !display.is_empty())
        .map_or(WidgetPlacementTarget::All, |display| {
            WidgetPlacementTarget::Display(display.to_owned())
        })
}

/// Labels for the first stage of the two-step widget location picker.
pub(crate) fn widget_placement_surface_label(surface: WidgetPlacementSurface) -> String {
    match surface {
        WidgetPlacementSurface::Dock => loc::t(loc::Key::DynamicIslandDock).to_owned(),
        WidgetPlacementSurface::DynamicIsland => loc::t(loc::Key::DynamicIslandTitle).to_owned(),
        WidgetPlacementSurface::Both => format!(
            "{} + {}",
            loc::t(loc::Key::DynamicIslandDock),
            loc::t(loc::Key::DynamicIslandTitle)
        ),
    }
}

/// Display choices for the second stage of the widget location picker. The
/// all-displays option is represented by `None` and disconnected selections
/// are retained so a saved monitor binding remains visible and recoverable.
pub(crate) fn widget_placement_display_choices(
    monitors: &[win32::MonitorInfo],
    friendly_names: &HashMap<String, String>,
    current: Option<&str>,
) -> Vec<(Option<String>, String)> {
    let mut choices = vec![(None, loc::t(loc::Key::DynamicIslandAllDisplays).to_owned())];
    choices.extend(monitors.iter().enumerate().map(|(index, monitor)| {
        (
            Some(monitor.settings_id().to_owned()),
            monitor_option_label(index, monitor, friendly_names),
        )
    }));
    let Some(current) = current.map(str::trim).filter(|value| !value.is_empty()) else {
        return choices;
    };
    if choices.iter().any(|(target, _)| {
        target
            .as_deref()
            .is_some_and(|target| widget_placement_matches(current, target))
    }) {
        return choices;
    }
    choices.push((
        Some(current.to_owned()),
        format!(
            "{} ({})",
            current,
            loc::t(loc::Key::DynamicIslandDisplayDisconnected)
        ),
    ));
    choices
}

#[cfg(test)]
pub(crate) fn unavailable_widget_placement_label(current: &str) -> String {
    let (scope, device) = if let Some((prefix, device)) = current.split_once(':')
        && prefix.eq_ignore_ascii_case("dock")
    {
        (loc::t(loc::Key::DynamicIslandDock).to_owned(), device)
    } else if let Some((prefix, device)) = current.split_once(':')
        && prefix.eq_ignore_ascii_case("both")
    {
        (
            format!(
                "{} + {}",
                loc::t(loc::Key::DynamicIslandDock),
                loc::t(loc::Key::DynamicIslandTitle)
            ),
            device,
        )
    } else {
        (loc::t(loc::Key::DynamicIslandTitle).to_owned(), current)
    };
    if device.starts_with("monitor-") {
        format!(
            "{scope}: {}",
            loc::t(loc::Key::DynamicIslandDisplayDisconnected)
        )
    } else {
        format!(
            "{scope}: {device} ({})",
            loc::t(loc::Key::DynamicIslandDisplayDisconnected)
        )
    }
}

pub(crate) fn widget_placement_matches(current: &str, choice: &str) -> bool {
    current.eq_ignore_ascii_case(choice)
        || (current.eq_ignore_ascii_case("all")
            && choice.eq_ignore_ascii_case(settings::DYNAMIC_ISLAND_ALL_DISPLAYS))
}

#[cfg(test)]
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
pub fn apply_widget_island_placement(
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
            ])
            .as_deref(),
            Some("aiusage_claude")
        );
        assert_eq!(
            settings_widget_deep_link(["--settings-widget=aiusage_claude".to_owned()]).as_deref(),
            Some("aiusage_claude")
        );
        assert_eq!(
            settings_widget_deep_link([
                "--settings".to_owned(),
                "--settings-widget".to_owned(),
                "aiusage_copilot".to_owned()
            ])
            .as_deref(),
            Some("aiusage_copilot")
        );
        assert_eq!(
            settings_widget_deep_link([
                "--settings".to_owned(),
                "--settings-widget".to_owned(),
                "prayer".to_owned()
            ])
            .as_deref(),
            Some("prayer")
        );
        assert_eq!(
            settings_widget_deep_link(["--settings-widget=Prayer".to_owned()]).as_deref(),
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
                settings_widget_deep_link([format!("--settings-widget={alias}")]).as_deref(),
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
    fn theme_error_mapper_localizes_coded_and_prefixed_errors() {
        assert_eq!(
            localize_theme_error("ErrorThemeMissing"),
            loc::t(loc::Key::ErrorThemeMissing)
        );
        assert_eq!(
            localize_theme_error("ErrorThemeInvalid: too many files"),
            loc::t(loc::Key::ErrorThemeInvalid)
        );
        assert_eq!(
            localize_theme_error("ErrorThemeInstall: access denied"),
            loc::t(loc::Key::ErrorThemeInstall)
        );
        assert_eq!(
            localize_theme_error("Built-in theme 'nord' cannot be overwritten."),
            loc::t(loc::Key::ErrorThemeInvalid)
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
        !opentaskbar_ui::layout::effective_decorative_motion_enabled(
            self.settings.animations_enabled,
            self.settings.focus_mode,
        )
    }

    /// Runs `then` once the user has consented to reading `wid`'s local AI
    /// CLI sign-in. Providers without a local credential source, and
    /// providers the user already consented to, run `then` immediately.
    /// Otherwise a native consent dialog is shown first: accepting records
    /// the consent (and invalidates the cached AI probe/identity so the
    /// newly readable local sign-in is picked up), then runs `then`;
    /// declining runs nothing, so the widget stays off and the next
    /// activation attempt asks again.
    pub(crate) fn with_ai_local_consent<F>(&mut self, wid: &str, cx: &mut Context<Self>, then: F)
    where
        F: FnOnce(&mut Self, &mut Context<Self>) + 'static,
    {
        if !widgets::telemetry::ai_requires_local_consent(wid)
            || widgets::telemetry::ai_local_consent_granted(&self.settings, wid)
        {
            then(self, cx);
            return;
        }
        let provider_name = widgets::telemetry::ai_provider_meta(wid)
            .map(|meta| meta.name.to_owned())
            .unwrap_or_else(|| wid.to_owned());
        let title = loc::t(loc::Key::AiUsageLocalConsentTitle.arg(&provider_name));
        let message = loc::t(loc::Key::AiUsageLocalConsentMessage.args(&[
            &provider_name,
            widgets::telemetry::ai_local_credential_source_hint(wid),
        ]));
        let wid = wid.to_owned();
        run_modal_then(
            cx,
            move || opentaskbar_ui::prompt::confirm_ai_local_consent(&title, &message),
            move |this, accepted, cx| {
                if accepted {
                    widgets::telemetry::record_ai_local_consent(&mut this.settings, &wid);
                    this.invalidate_ai_identity(&wid);
                    then(this, cx);
                }
                cx.notify();
            },
        );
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
            opentaskbar_design::tokens::MotionTokens::DIALOG_MS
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
    fn search_transition_eases_out_reverses_mid_flight_and_respects_reduced_motion() {
        let t0 = std::time::Instant::now();
        let mut transition = SearchTransition::idle();
        assert_eq!(transition.progress_at(t0, false), (0.0, false));

        // Activate: starts animating with ease-out cubic curve.
        transition.set_active(true, t0, false);
        assert!(transition.active);
        let started = transition.started.expect("transition clock started");
        let half = t0 + Duration::from_millis(u64::from(SEARCH_ANIMATION_MS) / 2);
        let (mid_progress, mid_animating) = transition.progress_at(half, false);
        assert!(mid_animating);
        assert!(
            mid_progress > 0.7 && mid_progress < 0.95,
            "ease-out cubic at t=0.5 should be ~0.875, got {mid_progress}"
        );

        // Redundant activate (e.g. hover re-render or extra keystrokes) never restarts the clock.
        transition.set_active(true, half, false);
        assert_eq!(transition.started, Some(started));

        // Reversing mid-flight starts smoothly from the current progress.
        transition.set_active(false, half, false);
        assert!(!transition.active);
        let (rev_start, rev_animating) = transition.progress_at(half, false);
        assert!(rev_animating);
        assert!((rev_start - mid_progress).abs() < 0.01);

        let done = half + Duration::from_millis(u64::from(SEARCH_ANIMATION_MS));
        assert_eq!(transition.progress_at(done, false), (0.0, false));

        // Reduced motion snaps immediately with zero animation frames.
        transition.set_active(true, done, true);
        assert_eq!(transition.progress_at(done, true), (1.0, false));
        assert!(transition.started.is_none());
        transition.set_active(false, done, true);
        assert_eq!(transition.progress_at(done, true), (0.0, false));
    }

    #[test]
    fn printable_search_char_accepts_text_and_rejects_controls_space_and_shortcuts() {
        let event = |key: &str, key_char: Option<&str>, modifiers: gpui::Modifiers| KeyDownEvent {
            keystroke: gpui::Keystroke {
                modifiers,
                key: key.to_owned(),
                key_char: key_char.map(str::to_owned),
            },
            is_held: false,
            prefer_character_input: false,
        };
        let none = gpui::Modifiers::none();
        let shift = gpui::Modifiers {
            shift: true,
            ..none
        };
        let ctrl = gpui::Modifiers {
            control: true,
            ..none
        };
        let alt = gpui::Modifiers { alt: true, ..none };

        assert_eq!(
            printable_search_char(&event("d", Some("d"), none)),
            Some("d".to_owned())
        );
        assert_eq!(
            printable_search_char(&event("a", Some("A"), shift)),
            Some("A".to_owned())
        );
        assert_eq!(
            printable_search_char(&event("s", Some("ş"), none)),
            Some("ş".to_owned())
        );
        // Printable key with `key_char: None` signals IME composition in GPUI.
        assert_eq!(printable_search_char(&event("a", None, shift)), None);

        assert_eq!(
            printable_search_char(&event("space", Some(" "), none)),
            None
        );
        assert_eq!(printable_search_char(&event("enter", None, none)), None);
        assert_eq!(printable_search_char(&event("escape", None, none)), None);
        assert_eq!(printable_search_char(&event("tab", Some("\t"), none)), None);
        assert_eq!(printable_search_char(&event("down", None, none)), None);
        assert_eq!(printable_search_char(&event("c", Some("c"), ctrl)), None);
        assert_eq!(printable_search_char(&event("f", Some("f"), alt)), None);
    }
}
