//! Windows platform interop, app pin discovery, background icon extraction,
//! update checks, notifications and vendor integrations.
//!
//! Core Win32/WinRT platform modules live in the standalone `opentaskbar-platform`
//! crate (zero `gpui` dependency) and are re-exported here alongside the small
//! set of app-coupled modules (`theme_packs`, `update`, `win32`).

pub use opentaskbar_platform::{
    brightness, command_bridge, core_audio, cursor_auth, explorer_tray, http, hud_monitor,
    jumplist, live_tray, logon_task, notification_listener, pins, privacy_dots, radio, render_mode,
    shell_files, shell_shortcuts_ex, start_menu_state, startup_registration, taskbar_overlay,
    taskbar_pin_monitor, toast, tray_host, uri_protocol, volume_watch, win32_ex, win32_helpers,
    wireless_battery,
};

pub mod gpu_preference;
pub use opentaskbar_ui::launcher_compat;

pub mod country_city {
    pub use opentaskbar_platform::country_city::*;

    /// Resolves an explicit location fix off the UI thread into `(country, city)`
    /// plus the fix itself as a precise weather place, when its coordinates are usable.
    pub fn resolve_detected_location(
        sample: GeolocationSample,
    ) -> Option<(
        String,
        String,
        Option<opentaskbar_core::settings::WeatherPlace>,
    )> {
        let (country, city) = sample.resolve_with(|lat, lon, lang| {
            crate::widgets::telemetry::reverse_geocode(lat, lon, lang)
                .map(|geo| (geo.country, geo.name))
        })?;
        let place = opentaskbar_core::settings::WeatherPlace {
            name: city.clone(),
            latitude: sample.latitude,
            longitude: sample.longitude,
        };
        // Some civic-address providers report no position (0, 0).
        let has_fix = place.latitude != 0.0 || place.longitude != 0.0;
        Some((
            country,
            city,
            (has_fix && place.is_valid()).then_some(place),
        ))
    }
}

pub mod icon_cache {
    pub use opentaskbar_platform::icon_cache::*;

    /// Converts a cached process executable icon directly into a `FlyoutIcon`.
    pub fn process_flyout_icon(exe_path: &str) -> Option<crate::ui::flyout::FlyoutIcon> {
        let raw = opentaskbar_platform::icon_cache::extract_process_icon_cached(exe_path)?;
        Some(crate::ui::flyout::FlyoutIcon {
            width: raw.width,
            height: raw.height,
            bgra: raw.pixels.to_vec(),
        })
    }
}

pub use opentaskbar_design::theme_packs;
pub mod update;

#[cfg(test)]
mod embedded_asset_tests {
    /// Every country in the platform weather catalog must ship a bundled flag
    /// asset (moved here from `opentaskbar-design`'s font asset tests, which
    /// must not depend on the platform crate).
    #[test]
    fn every_country_has_a_bundled_flag() {
        for (code, _) in opentaskbar_platform::country_city::COUNTRIES {
            assert!(
                opentaskbar_design::fonts::embedded_asset_bytes(&format!("flags/{code}.png"))
                    .is_some(),
                "missing bundled flag for {code}"
            );
        }
    }
}
/// Compatibility shim for the former app-local `platform::win32` glue module.
/// Monitor enumeration/fullscreen/capture probes, the jump-list broker, and
/// the small query helpers now live in `opentaskbar-platform`; the native
/// context menus and GPUI caption drag live in `opentaskbar-ui`. Re-exported
/// here so every existing `crate::platform::win32::*` path keeps resolving
/// while the deliberately app-coupled files (`update`, `gpu_preference`)
/// stay in this directory (native-updater embedding and exported driver
/// symbols are binary-coupled).
pub mod win32 {
    pub use opentaskbar_platform::jumplist::broker::*;
    pub use opentaskbar_platform::monitors::*;
    pub use opentaskbar_platform::win32_helpers::{
        client_area_animations_enabled, configure_native_dock_hwnd, dpi_scale,
        extract_dropped_files, extract_dropped_files_bounded, forced_colors_enabled,
        forced_window_colors, is_ctrl_down, is_shift_down, reposition_dock_window,
        trim_working_set,
    };
    pub use opentaskbar_ui::context_menu::*;
    pub use opentaskbar_ui::drag::start_native_window_drag;
}

/// Localized "<Widget> — Settings" label for widget context menus (the app
/// widget registry lives here; the context-menu builder in `opentaskbar-ui`
/// receives the finished label as data).
pub(crate) fn widget_settings_menu_label(widget_id: &str) -> String {
    if let Some(desc) = crate::widgets::registry::widget_descriptor(widget_id) {
        let localized = opentaskbar_core::i18n::t(desc.name_key);
        let widget_label = if localized.is_empty() || localized == desc.name_key {
            desc.name
        } else {
            localized.as_str()
        };
        format!("{widget_label} — {}", opentaskbar_core::i18n::t("Settings"))
    } else {
        format!(
            "{} — {}",
            opentaskbar_core::i18n::t("Widgets"),
            opentaskbar_core::i18n::t("Settings")
        )
    }
}
