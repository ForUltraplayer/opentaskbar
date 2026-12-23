//! Typed allowlist projection of `DockSettings`.
//!
//! Only fields listed here are ever written to a diagnostic package. The
//! projection is deliberately a hand-written struct instead of a filtered
//! `serde_json::Value`: a new setting is excluded by default and must be
//! reviewed before it can leak into a package. `DockSettings::extra` (unknown
//! keys from other builds) is never read by this module.

use opentaskbar_core::settings::{
    AiUsageRing, AltTabStyle, AltTabWindowScope, AppTheme, AutoHideMode, DockContentAlignment,
    DockEdge, DockHeightMode, DockPosition, DockSettings, DockSize, DockWidthMode,
    DynamicIslandVisibilityMode, SecondaryAppScope, StartButtonAction, StartButtonPlacement,
    SurfaceBackground, WidgetDensityMode, WidgetFlyoutTrigger,
};
use serde::Serialize;

/// Bumped when a field is added, removed or renamed.
pub const SETTINGS_PROJECTION_SCHEMA: u32 = 1;

/// Privacy-reviewed subset of the persisted settings.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
// A settings projection is a wide record of independent booleans by nature;
// grouping them into enums would obscure the one-to-one allowlist mapping.
#[allow(clippy::struct_excessive_bools)]
pub struct DiagnosticSettingsSnapshot {
    pub schema: u32,
    // Appearance and layout: safe, non-identifying preferences.
    pub theme: AppTheme,
    pub custom_theme_pack_selected: bool,
    pub position: DockPosition,
    pub edge: DockEdge,
    pub size: DockSize,
    pub auto_hide: AutoHideMode,
    pub dock_background: SurfaceBackground,
    pub dock_opacity: f64,
    pub dock_scale: f64,
    pub dock_icon_scale: f64,
    pub magnification_enabled: bool,
    pub animations_enabled: bool,
    pub animation_fps: Option<u32>,
    pub focus_mode: bool,
    pub glass_blur_sigma: f64,
    pub glass_saturation: f64,
    pub glass_edge_glow: f64,
    pub glass_pointer_light: bool,
    pub content_alignment: DockContentAlignment,
    pub dock_width_mode: DockWidthMode,
    pub dock_width_pixels: i32,
    pub dock_width_percent: i32,
    pub dock_height_mode: DockHeightMode,
    pub dock_height_pixels: i32,
    pub dock_height_percent: i32,
    pub dock_bottom_gap_pixels: i32,
    pub dock_top_gap_pixels: i32,
    pub mirror_main_dock: bool,
    // Shell integration state: booleans only, never the journal or taskbar state.
    pub replace_windows_taskbar: bool,
    pub taskbar_replacement_consented: bool,
    pub command_palette_compat_enabled: bool,
    pub enable_3d_alt_tab: bool,
    pub alt_tab_style: AltTabStyle,
    pub alt_tab_window_scope: AltTabWindowScope,
    // Widget surface: counts and enablement, never widget data or placements.
    pub enabled_widget_count: usize,
    pub installed_widget_count: usize,
    pub dynamic_island_enable: bool,
    pub dynamic_island_visibility: DynamicIslandVisibilityMode,
    pub dynamic_island_hide_in_fullscreen: bool,
    pub global_widget_density: WidgetDensityMode,
    pub widget_flyout_trigger: WidgetFlyoutTrigger,
    pub previews_enabled: bool,
    pub notification_badges_enabled: bool,
    pub show_clock_widget: bool,
    pub show_system_stats_widget: bool,
    // Dock chrome and displays: no device paths or monitor identities.
    pub show_recycle_bin: bool,
    pub show_tray_button: bool,
    pub show_on_all_monitors: bool,
    pub show_desktop_button: bool,
    pub current_desktop_only: bool,
    pub show_start_button: bool,
    pub show_search_button: bool,
    pub show_task_view_button: bool,
    pub start_action: StartButtonAction,
    pub start_placement: StartButtonPlacement,
    pub secondary_apps: SecondaryAppScope,
    pub secondary_widgets: bool,
    pub ai_usage_ring: AiUsageRing,
    // Updates and localization.
    pub check_updates: bool,
    pub auto_update: bool,
    pub language: String,
    pub ui_font_size: f32,
    pub clock_24_hour: bool,
    pub clock_show_seconds: bool,
}

/// Projects only the reviewed fields. Never reads `settings.extra`.
#[must_use]
pub fn project(settings: &DockSettings) -> DiagnosticSettingsSnapshot {
    DiagnosticSettingsSnapshot {
        schema: SETTINGS_PROJECTION_SCHEMA,
        theme: settings.theme,
        custom_theme_pack_selected: !settings.theme_pack.trim().is_empty(),
        position: settings.position,
        edge: settings.edge,
        size: settings.size,
        auto_hide: settings.auto_hide,
        dock_background: settings.dock_background,
        dock_opacity: settings.dock_opacity,
        dock_scale: settings.dock_scale,
        dock_icon_scale: settings.dock_icon_scale,
        magnification_enabled: settings.magnification_enabled,
        animations_enabled: settings.animations_enabled,
        animation_fps: settings.animation_fps,
        focus_mode: settings.focus_mode,
        glass_blur_sigma: settings.glass_blur_sigma,
        glass_saturation: settings.glass_saturation,
        glass_edge_glow: settings.glass_edge_glow,
        glass_pointer_light: settings.glass_pointer_light,
        content_alignment: settings.content_alignment,
        dock_width_mode: settings.dock_width_mode,
        dock_width_pixels: settings.dock_width_pixels,
        dock_width_percent: settings.dock_width_percent,
        dock_height_mode: settings.dock_height_mode,
        dock_height_pixels: settings.dock_height_pixels,
        dock_height_percent: settings.dock_height_percent,
        dock_bottom_gap_pixels: settings.dock_bottom_gap_pixels,
        dock_top_gap_pixels: settings.dock_top_gap_pixels,
        mirror_main_dock: settings.mirror_main_dock,
        replace_windows_taskbar: settings.replace_windows_taskbar,
        taskbar_replacement_consented: settings.taskbar_replacement_consented,
        command_palette_compat_enabled: settings.command_palette_compat_enabled,
        enable_3d_alt_tab: settings.enable_3d_alt_tab,
        alt_tab_style: settings.alt_tab_style,
        alt_tab_window_scope: settings.alt_tab_window_scope,
        enabled_widget_count: settings.enabled_widgets.len(),
        installed_widget_count: settings.installed_widgets.len(),
        dynamic_island_enable: settings.dynamic_island_enable,
        dynamic_island_visibility: settings.dynamic_island_visibility,
        dynamic_island_hide_in_fullscreen: settings.dynamic_island_hide_in_fullscreen,
        global_widget_density: settings.global_widget_density,
        widget_flyout_trigger: settings.widget_flyout_trigger,
        previews_enabled: settings.previews_enabled,
        notification_badges_enabled: settings.notification_badges_enabled,
        show_clock_widget: settings.show_clock_widget,
        show_system_stats_widget: settings.show_system_stats_widget,
        show_recycle_bin: settings.show_recycle_bin,
        show_tray_button: settings.show_tray_button,
        show_on_all_monitors: settings.show_on_all_monitors,
        show_desktop_button: settings.show_desktop_button,
        current_desktop_only: settings.current_desktop_only,
        show_start_button: settings.show_start_button,
        show_search_button: settings.show_search_button,
        show_task_view_button: settings.show_task_view_button,
        start_action: settings.start_action,
        start_placement: settings.start_placement,
        secondary_apps: settings.secondary_apps,
        secondary_widgets: settings.secondary_widgets,
        ai_usage_ring: settings.ai_usage_ring,
        check_updates: settings.check_updates,
        auto_update: settings.auto_update,
        language: settings.language.clone(),
        ui_font_size: settings.ui_font_size,
        clock_24_hour: settings.clock_24_hour,
        clock_show_seconds: settings.clock_show_seconds,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opentaskbar_core::settings::DockAppGroup;

    #[test]
    fn unknown_extra_keys_are_never_projected() {
        let mut settings = DockSettings::default();
        settings
            .extra
            .insert("ApiKey".to_owned(), "sk-live-must-not-leak".into());
        settings
            .extra
            .insert("SomeFutureSecret".to_owned(), "also-secret".into());
        let json = serde_json::to_string(&project(&settings)).expect("projection serializes");
        assert!(!json.contains("sk-live"));
        assert!(!json.contains("also-secret"));
        assert!(!json.contains("ApiKey"));
    }

    #[test]
    fn personal_fields_are_excluded_from_the_projection() {
        let settings = DockSettings {
            weather_city: "Private City".to_owned(),
            prayer_city: "Private Prayer City".to_owned(),
            leetcode_username: "private-handle".to_owned(),
            supabase_project_ref: "private-project".to_owned(),
            youtube_channel_id: "UC-private".to_owned(),
            social_twitch_handle: "private-twitch".to_owned(),
            target_display: Some(r"\.\DISPLAY-7".to_owned()),
            user_pinned_apps: vec![r"C:\Users\private\app.lnk".to_owned()],
            stack_folders: vec![r"C:\Users\private\folder".to_owned()],
            app_groups: vec![DockAppGroup {
                id: "g1".to_owned(),
                name: "Private group".to_owned(),
                executable_paths: vec![r"C:\Users\private\app.exe".to_owned()],
            }],
            ..DockSettings::default()
        };

        let json = serde_json::to_string(&project(&settings)).expect("projection serializes");
        for private in [
            "Private City",
            "Private Prayer City",
            "private-handle",
            "private-project",
            "UC-private",
            "private-twitch",
            "DISPLAY-7",
            r"C:\Users\private",
            "Private group",
        ] {
            assert!(
                !json.contains(private),
                "projection leaked {private}: {json}"
            );
        }
    }

    #[test]
    fn reviewed_fields_are_kept() {
        let settings = DockSettings {
            animations_enabled: false,
            auto_hide: AutoHideMode::Always,
            enabled_widgets: vec!["clock".to_owned(), "weather".to_owned()],
            installed_widgets: vec!["clock".to_owned()],
            ..DockSettings::default()
        };
        let snapshot = project(&settings);
        assert_eq!(snapshot.schema, SETTINGS_PROJECTION_SCHEMA);
        assert!(!snapshot.animations_enabled);
        assert_eq!(snapshot.auto_hide, AutoHideMode::Always);
        assert_eq!(snapshot.enabled_widget_count, 2);
        assert_eq!(snapshot.installed_widget_count, 1);
    }
}
