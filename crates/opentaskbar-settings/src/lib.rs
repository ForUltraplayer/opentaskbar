//! On-demand GPUI Settings window (`OpenTaskBar.exe --settings`).
//!
//! Grouped settings with a responsive navigation pane and explicit Save/Cancel
//! (the dock only picks up edits after Save writes them).
//! Includes the full `.otbackup` archive UI, theme editor/gallery, hotkey capture,
//! dynamic search catalogue and widget panel host (`SettingsWindow` parity).
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
// Two `syn` majors come from third-party build/proc-macro dependencies; the
// workspace dependency versions are outside this crate's control.
#![allow(clippy::multiple_crate_versions)]
// Tests exercise failure paths by design: `unwrap`/`expect`/`panic!` keep assertions
// terse, and `let _ = ...` is best-effort cleanup of temp files/directories.
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::Mutex;

use std::ops::Range;
use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, App, Bounds, Context, EntityInputHandler, FocusHandle,
    InteractiveElement, KeyBinding, KeyDownEvent, MouseButton, ScrollAnchor, ScrollHandle,
    SharedString, TitlebarOptions, UTF16Selection, Window, WindowBackgroundAppearance,
    WindowBounds, WindowOptions, actions, div, img, prelude::*, pulsating_between, px, rgba, size,
};
use opentaskbar_core::dynamic_island;
use opentaskbar_core::hotkey;
use opentaskbar_core::i18n::{self as loc, LANGUAGES};
use opentaskbar_core::paths;
use opentaskbar_core::settings::{
    self, AiUsageRing, AltTabStyle, AltTabWindowScope, AppTheme, AutoHideMode, ClockDateFormat,
    ClockDateLayout, ClockDateStyle, DockContentAlignment, DockGapUnit, DockHeightMode,
    DockPosition, DockSettings, DockSize, DockWidthMode, DynamicIslandClosedDisplay,
    DynamicIslandIdleMode, DynamicIslandLayout, DynamicIslandStyle, DynamicIslandVisibilityMode,
    MiddleClickAction, SecondaryAppScope, ShowDesktopMode, StartButtonPlacement, SurfaceBackground,
    TemperatureUnit, WidgetDensityMode,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde_json::{Map, Value, json};
use windows_sys::Win32::Foundation::{HWND, LPARAM};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowThreadProcessId, HWND_BROADCAST, IsWindowVisible, PostMessageW,
    RegisterWindowMessageW, WM_CLOSE,
};

use opentaskbar_design::brush::{BrushSpec, GradientSpec, Hsv, MAX_GRADIENT_STOPS};
use opentaskbar_design::fonts;
use opentaskbar_design::spatial_glass::{
    FrostedSurface, SpatialGlassConfig, SpatialGlassHost, configure_host_backdrop_window,
};
use opentaskbar_design::theme::{
    SurfaceKind, ThemeManager, apply_token_overrides, sync_from_settings,
    sync_from_settings_isolated, theme_surface_tint, token_overrides_from_json,
};
use opentaskbar_design::theme_packs::{self, ThemePackManifest, ThemePreviewSwatches};
use opentaskbar_design::tokens::Rgba as TokenRgba;
use opentaskbar_design::widget_pack::WidgetPackManifest;
use opentaskbar_platform::cursor_auth;
use opentaskbar_platform::{country_city, pins, startup_registration, toast, update};
use opentaskbar_ui::chip_spec::{WidgetChipSpec, WidgetIcon};
mod win32 {
    pub use opentaskbar_platform::monitors::*;
    pub use opentaskbar_platform::win32_helpers::{client_area_animations_enabled, dpi_scale};
}
use crate::components::{
    ButtonVariant, DropdownOption, DropdownSelectHandler, FocusModalityObserver, FocusPolicy,
    INPUT_HEIGHT, InputModality, SearchableDropdownHandlers, SearchableDropdownState,
    SettingRowLayout, StatusBannerKind, UiTheme, apply_focus_ring, badge, button,
    button_with_state, card_button, color_field, compact_card_button, current_focus_modality,
    disabled_hint_with_state, dropdown_with_state, icon_glyph, icon_glyph_owned,
    remove_window_focus_modality, searchable_dropdown_with_state, segmented_item, segmented_track,
    set_window_focus_modality, sidebar_nav_item, spacing, status_banner, widget_card,
    window_id_u64,
};
use opentaskbar_ui::hotkey_capture::{self, CaptureEvent};
use opentaskbar_ui::prompt;
use opentaskbar_ui::settings_search::{self, SettingsSearchEntry};
use opentaskbar_ui::text_input::{TextInput, apply_keystroke_event, blinking_caret};
use opentaskbar_widgets::telemetry::AiAuthSource;
use opentaskbar_widgets_ui as widgets;

// `civil_from_days` is re-exposed here for the unit tests; backup.rs uses its own import.
#[cfg(test)]
use opentaskbar_core::civil_from_days;

/// Renderer the app shell installs to paint dock chip previews offscreen
/// (the DComp engine itself stays with the dock; settings only needs pixels).
pub trait ChipPreviewRenderer {
    #[allow(clippy::too_many_arguments)]
    fn paint_widget_chip(
        &self,
        spec: &opentaskbar_ui::chip_spec::WidgetChipSpec,
        data: &opentaskbar_ui::chip_spec::ChipPaintData,
        width: f32,
        height: f32,
        scale: f32,
        is_dark: bool,
        border_color: Option<opentaskbar_design::Rgb>,
        border_thickness: f32,
        chrome: opentaskbar_ui::chip_spec::ChipChrome,
    ) -> windows::core::Result<image::RgbaImage>;

    /// Like [`Self::paint_widget_chip`], with an explicit interaction state for
    /// Preview Studio hover/pressed inspection.
    #[allow(clippy::too_many_arguments)]
    fn paint_widget_chip_with_state(
        &self,
        spec: &opentaskbar_ui::chip_spec::WidgetChipSpec,
        data: &opentaskbar_ui::chip_spec::ChipPaintData,
        width: f32,
        height: f32,
        scale: f32,
        is_dark: bool,
        interaction: opentaskbar_ui::chip_spec::WidgetInteraction,
        border_color: Option<opentaskbar_design::Rgb>,
        border_thickness: f32,
        chrome: opentaskbar_ui::chip_spec::ChipChrome,
    ) -> windows::core::Result<image::RgbaImage> {
        let _ = interaction;
        self.paint_widget_chip(
            spec,
            data,
            width,
            height,
            scale,
            is_dark,
            border_color,
            border_thickness,
            chrome,
        )
    }

    /// Width in DIPs at which the dock paints `spec` whole, measured with the fonts it
    /// paints with. `width` is an estimate, returned for a chip of a fixed width.
    fn widget_chip_width(
        &self,
        _spec: &opentaskbar_ui::chip_spec::WidgetChipSpec,
        width: f32,
        _height: f32,
    ) -> f32 {
        width
    }
}

/// Renderer the app shell installs to paint Dynamic Island capsule pills and
/// expanded detail cards offscreen inside Preview Studio.
pub trait PreviewStudioRenderer {
    fn paint_island_pill(
        &self,
        id: &str,
        settings: &DockSettings,
        width: f32,
        height: f32,
        scale: f32,
        is_dark: bool,
    ) -> windows::core::Result<image::RgbaImage>;

    fn paint_island_card(
        &self,
        id: &str,
        settings: &DockSettings,
        width: f32,
        height: f32,
        scale: f32,
        is_dark: bool,
    ) -> windows::core::Result<image::RgbaImage>;

    /// Renders a Dynamic Island pill with an explicit synthetic battery state
    /// (isolated preview runtimes only).
    #[allow(clippy::too_many_arguments)]
    fn paint_island_pill_with_battery(
        &self,
        id: &str,
        settings: &DockSettings,
        width: f32,
        height: f32,
        scale: f32,
        is_dark: bool,
        _battery: opentaskbar_widgets_ui::BatteryPreviewState,
    ) -> windows::core::Result<image::RgbaImage> {
        self.paint_island_pill(id, settings, width, height, scale, is_dark)
    }

    /// Renders a Dynamic Island card with an explicit synthetic battery state
    /// (isolated preview runtimes only).
    #[allow(clippy::too_many_arguments)]
    fn paint_island_card_with_battery(
        &self,
        id: &str,
        settings: &DockSettings,
        width: f32,
        height: f32,
        scale: f32,
        is_dark: bool,
        _battery: opentaskbar_widgets_ui::BatteryPreviewState,
    ) -> windows::core::Result<image::RgbaImage> {
        self.paint_island_card(id, settings, width, height, scale, is_dark)
    }

    /// Renders a real Dynamic Island chrome silhouette (`Attached` concave
    /// shoulders, `Floating` detached pill, or `Notch` flat top) offscreen
    /// for Preview Studio comparison.
    fn paint_island_style_frame(
        &self,
        _style: DynamicIslandStyle,
        _settings: &DockSettings,
        _width: f32,
        _height: f32,
        _scale: f32,
        _is_dark: bool,
    ) -> Option<windows::core::Result<image::RgbaImage>> {
        None
    }

    /// Opens a real interactive Dynamic Island preview window on an isolated
    /// UI thread (no dock mutex, no taskbar hide, no hooks, no settings save).
    fn open_live_island(
        &self,
        _id: &str,
        _settings: &DockSettings,
        _is_dark: bool,
    ) -> windows::core::Result<()> {
        Ok(())
    }

    /// Closes any live Dynamic Island preview window opened by this renderer.
    fn close_live_island(&self) {}
}

/// Startup options passed from CLI (`--preview`) or `cargo xtask preview`.
#[derive(Clone, Debug, Default)]
pub struct PreviewStudioOptions {
    pub surface: Option<String>,
    pub theme: Option<String>,
    pub locale: Option<String>,
    pub scale: Option<f32>,
    pub filter: Option<String>,
}

thread_local! {
    /// Installed by the app shell on the settings UI thread (the DComp
    /// engine is thread-affined, so the renderer is thread-local by design).
    static CHIP_PREVIEW_RENDERER: std::cell::RefCell<Option<std::sync::Arc<dyn ChipPreviewRenderer>>> =
        const { std::cell::RefCell::new(None) };
    static PREVIEW_STUDIO_RENDERER: std::cell::RefCell<Option<std::sync::Arc<dyn PreviewStudioRenderer>>> =
        const { std::cell::RefCell::new(None) };
}
static PREVIEW_HOST_CALLBACKS: std::sync::OnceLock<(
    opentaskbar_widgets_ui::OpenSettingsCallback,
    opentaskbar_widgets_ui::PostGenieCallback,
    opentaskbar_widgets_ui::NotifyDataReadyCallback,
)> = std::sync::OnceLock::new();

/// Installs the host callbacks applied to preview widget runtimes (the app
/// shell wires the dock-backed implementations before opening Settings).
pub fn install_preview_host_callbacks(
    open_settings: opentaskbar_widgets_ui::OpenSettingsCallback,
    post_genie: opentaskbar_widgets_ui::PostGenieCallback,
    notify_data_ready: opentaskbar_widgets_ui::NotifyDataReadyCallback,
) {
    let _ = PREVIEW_HOST_CALLBACKS.set((open_settings, post_genie, notify_data_ready));
}

pub(crate) fn preview_host_callbacks() -> Option<(
    opentaskbar_widgets_ui::OpenSettingsCallback,
    opentaskbar_widgets_ui::PostGenieCallback,
    opentaskbar_widgets_ui::NotifyDataReadyCallback,
)> {
    PREVIEW_HOST_CALLBACKS.get().cloned()
}

/// Installs the dock-backed chip preview renderer (called once by the app
/// shell, on the settings UI thread, before opening the settings window).
#[allow(clippy::arc_with_non_send_sync)] // thread-local by design; never sent across threads
pub fn install_chip_preview_renderer(renderer: std::sync::Arc<dyn ChipPreviewRenderer>) {
    CHIP_PREVIEW_RENDERER.with(|slot| *slot.borrow_mut() = Some(renderer));
}

pub(crate) fn chip_preview_renderer() -> Option<std::sync::Arc<dyn ChipPreviewRenderer>> {
    CHIP_PREVIEW_RENDERER.with(|slot| slot.borrow().clone())
}

/// Installs the dock-backed Dynamic Island renderer used by Preview Studio.
#[allow(clippy::arc_with_non_send_sync)] // thread-local by design; never sent across threads
pub fn install_preview_studio_renderer(renderer: std::sync::Arc<dyn PreviewStudioRenderer>) {
    PREVIEW_STUDIO_RENDERER.with(|slot| *slot.borrow_mut() = Some(renderer));
}

pub(crate) fn preview_studio_renderer() -> Option<std::sync::Arc<dyn PreviewStudioRenderer>> {
    PREVIEW_STUDIO_RENDERER.with(|slot| slot.borrow().clone())
}

/// Drops the thread-local preview renderers so their `DcompEngine` instances
/// are released before D2D/spatial glass teardown and never survive until
/// process TLS teardown (`LdrShutdownProcess`).
pub(crate) fn release_chip_preview_renderer() {
    let chip_renderer = CHIP_PREVIEW_RENDERER.with(|slot| slot.borrow_mut().take());
    drop(chip_renderer);
    let studio_renderer = PREVIEW_STUDIO_RENDERER.with(|slot| slot.borrow_mut().take());
    if let Some(renderer) = &studio_renderer {
        renderer.close_live_island();
    }
    drop(studio_renderer);
}

struct SettingsTeardownGuard;

impl Drop for SettingsTeardownGuard {
    fn drop(&mut self) {
        release_chip_preview_renderer();
        opentaskbar_design::d2d::release_thread_resources();
        opentaskbar_design::spatial_glass::release_thread_resources();
        opentaskbar_design::spatial_glass::release_shared_resources();
    }
}

/// Widget rows for the search catalog, built from the widget registry.
pub(crate) fn search_widget_refs() -> Vec<opentaskbar_ui::settings_search::SearchWidgetRef> {
    opentaskbar_widgets_ui::catalog_widgets()
        .map(|widget| opentaskbar_ui::settings_search::SearchWidgetRef {
            id: widget.id.to_string(),
            name: opentaskbar_widgets_ui::widget_name(widget.id.as_ref()),
            category: widget.category.to_string(),
            category_label: category_label(widget.category.as_ref()),
        })
        .collect()
}

/// Resolves an explicit location fix off the UI thread into `(country, city)`
/// plus the fix itself as a precise weather place, when its coordinates are usable.
pub(crate) fn resolve_detected_location(
    sample: opentaskbar_platform::country_city::GeolocationSample,
) -> Option<(
    String,
    String,
    Option<opentaskbar_core::settings::WeatherPlace>,
)> {
    let (country, city) = sample.resolve_with(|lat, lon, lang| {
        opentaskbar_widgets::telemetry::reverse_geocode(lat, lon, lang)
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
        has_fix
            .then_some(place)
            .filter(opentaskbar_core::settings::WeatherPlace::is_valid),
    ))
}

/// Brings the Windows taskbar back on request. A running dock would hide it again at
/// once, so it is asked to close first, which restores the taskbar on its way out.
pub fn restore_windows_taskbar() {
    use opentaskbar_core::external_command::ExternalCommand;
    use opentaskbar_platform::command_bridge::send_command_to_running_dock;

    if !send_command_to_running_dock(&ExternalCommand::Quit) {
        opentaskbar_shell::taskbar::restore_from_journal();
    }
}

mod a11y;
mod backup;
pub mod components;
pub(crate) mod group_editor;
mod icon_previews;
mod model;
mod pages;
mod plainui_theme;
mod preview_studio;
mod render;
mod search_motion;
mod theme_editor;
mod widget_cards;
pub mod window_chrome;

pub use self::backup::*;
pub use self::group_editor::run_app_group_editor;
pub use self::model::*;
pub use self::preview_studio::run_preview_studio;
pub use self::theme_editor::*;
pub use self::widget_cards::*;
pub use self::window_chrome::{
    DeepLink, encode_deep_link_payload, find_settings_window, forward_settings_deep_link,
    parse_deep_link_payload,
};

/// Window options for the Settings dialog, kept as a function so the fixed-size/resize contract
/// can be tested directly instead of by scanning this file's source text.
fn settings_window_options(
    window_bounds: Option<WindowBounds>,
    transparent: bool,
) -> WindowOptions {
    settings_window_options_for(
        window_bounds,
        size(px(WIN_W), px(WIN_H)),
        loc::t(loc::Key::SettingsTitle).to_owned(),
        transparent,
    )
}

/// Glass of the Settings window.
///
/// The original look keeps the shared glass. A clear dock gives the window one frosted
/// body for every page: the controls stay sharp because only the desktop behind the
/// window is blurred. An active theme pack keeps its own tinted glass, and high contrast
/// turns the frosted glass off.
pub(crate) fn settings_glass_config(settings: &DockSettings, is_dark: bool) -> SpatialGlassConfig {
    let mut config = SpatialGlassConfig::from_settings(
        settings,
        settings.settings_background,
        settings.settings_opacity,
        is_dark,
        false,
    );
    let clear = settings.uses_clear_glass();
    let forced_colors =
        (clear || config.adaptive) && opentaskbar_platform::win32_helpers::forced_colors_enabled();
    config = config.adaptive_when(!forced_colors);
    if clear && forced_colors {
        config.enabled = false;
        return config;
    }
    if !clear || opentaskbar_design::theme::has_active_theme_customization() {
        // The theme tints the glass, but its edge stays neutral: an accent rim
        // draws a coloured line around the whole window.
        let (tint_rgb, _) = theme_surface_tint("SettingsBackground", "AccentBrush");
        return config.with_theme_tint(tint_rgb, None);
    }
    config.with_frosted_body(
        FrostedSurface::Window,
        settings.settings_opacity,
        opentaskbar_design::windows_palette::live_backdrop_available(),
    )
}

/// GPUI clears opaque swapchains to white, which shows through translucent canvases.
fn needs_transparent_surface(
    glass_enabled: bool,
    background: SurfaceBackground,
    opacity: f64,
) -> bool {
    let effective_bg = opentaskbar_design::theme::background_for_opacity(background, opacity);
    glass_enabled
        || (matches!(
            effective_bg,
            SurfaceBackground::Solid | SurfaceBackground::TrueBlack
        ) && opentaskbar_design::theme::clamp_opacity(opacity) < 1.0)
}

pub(crate) fn settings_window_background(transparent: bool) -> WindowBackgroundAppearance {
    if transparent {
        WindowBackgroundAppearance::Transparent
    } else {
        WindowBackgroundAppearance::Opaque
    }
}

fn settings_window_options_for(
    window_bounds: Option<WindowBounds>,
    design_size: gpui::Size<gpui::Pixels>,
    title: String,
    transparent: bool,
) -> WindowOptions {
    // Fixed dialog: min == initial size. The initial size may have been clamped below
    // the design size to fit a small work area, so the minimum never exceeds it.
    let min_size = match window_bounds {
        Some(WindowBounds::Windowed(bounds)) => size(
            bounds.size.width.min(design_size.width),
            bounds.size.height.min(design_size.height),
        ),
        _ => design_size,
    };
    WindowOptions {
        window_bounds,
        window_min_size: Some(min_size),
        window_background: settings_window_background(transparent),
        // Resizing (edge/corner handle) stays off.
        is_resizable: false,
        titlebar: Some(TitlebarOptions {
            title: Some(title.into()),
            appears_transparent: true,
            traffic_light_position: None,
        }),
        ..Default::default()
    }
}

/// Opens the Settings window on the snapshot the process already loaded.
///
/// The entry point reads `settings.json` once for i18n, fonts and startup
/// context; re-loading it here would repeat the same read and parse.
pub fn run_settings_window(
    initial: DockSettings,
    settings_unreadable: Option<settings::UnreadableSettings>,
) {
    let _teardown_guard = SettingsTeardownGuard;
    // Single-instance Settings even for external launches: a second `--settings` process
    // forwards any deep link and focuses the existing window before exiting. The lock lives
    // until this function returns.
    opentaskbar_core::log::info("Settings: startup requested");
    let startup_deep_link = window_chrome::DeepLink::from_cli_args(std::env::args().skip(1));
    let forward = (!startup_deep_link.is_empty()).then_some(&startup_deep_link);
    let Some(_instance_lock) = window_chrome::acquire_settings_instance(forward) else {
        opentaskbar_core::log::info("Settings: instance acquisition declined");
        return;
    };
    let forward_link = startup_deep_link;
    // Migrate the loaded snapshot first: only legacy bindings take the write
    // lock and re-read the file.
    let mut loaded = initial;
    opentaskbar_platform::monitors::migrate_reloaded_monitor_bindings(
        &settings::settings_path(),
        &mut loaded,
        &opentaskbar_platform::monitors::enumerate_display_monitors(),
    );
    let initial_is_dark = match loaded.theme {
        AppTheme::Dark => true,
        AppTheme::Light => false,
        AppTheme::System | AppTheme::Unknown => {
            opentaskbar_design::windows_palette::system_is_dark()
        }
    };
    let initial_glass = settings_glass_config(&loaded, initial_is_dark).enabled;
    let initial_transparent = needs_transparent_surface(
        initial_glass,
        loaded.settings_background,
        loaded.settings_opacity,
    );
    opentaskbar_core::log::info("Settings: configuration loaded");
    let platform = match gpui_platform_windows::WindowsPlatform::new(false) {
        Ok(platform) => platform,
        Err(error) => {
            opentaskbar_core::log::error(format!(
                "Settings: failed to initialize Windows platform: {error:#}"
            ));
            return;
        }
    };
    // Thread inventory of the Settings process (THREAD-13):
    // - this thread runs GPUI's foreground executor and the window message loop;
    // - GPUI's background executor owns no pool of its own on Windows: runnables
    //   go to the process-wide OS thread pool (`TrySubmitThreadpoolCallback`) and
    //   delays to thread-pool timers, so the worker count is OS-managed and not
    //   configurable from the application;
    // - the Windows platform starts one `VSyncProvider` thread for frame pacing;
    // - `cx.spawn` here and in the views are tasks on those executors, not new OS
    //   threads; dedicated-session and realtime-audio threads are only created by
    //   `spawn_dedicated`/`Priority::RealtimeAudio`, which Settings does not use.
    gpui::Application::with_platform(std::rc::Rc::new(platform))
        .with_assets(fonts::EmbeddedAssets)
        .run(move |cx: &mut App| {
            opentaskbar_core::log::info("Settings: GPUI initialized");
            let _ = fonts::load_bundled_fonts(cx);
            cx.bind_keys([
                KeyBinding::new("tab", TabNext, None),
                KeyBinding::new("shift-tab", TabPrevious, None),
                KeyBinding::new("escape", CloseWidgetPanel, None),
            ]);
            // PlainUI text inputs dispatch editing through key-context actions;
            // register them once for the whole Settings process.
            plainui::components::text_input::bind_keys(cx);
            // Size Settings proportionally to the active (cursor) monitor's work area
            // and center it on that monitor for full multi-monitor support.
            let display_bounds: Vec<gpui::Bounds<gpui::Pixels>> =
                cx.displays().into_iter().map(|d| d.bounds()).collect();
            let primary_bounds = cx.primary_display().map(|d| d.bounds());
            let work = window_chrome::active_work_area(&display_bounds, primary_bounds);
            let settings_window_size = fit_settings_size(work.map(|w| w.size));
            let win_size = settings_window_size;
            let bounds = match work {
                Some(work) => Bounds::centered_at(work.center(), win_size),
                None => Bounds::centered(None, win_size, cx),
            };
            let window_options =
                settings_window_options(Some(WindowBounds::Windowed(bounds)), initial_transparent);
            // Final cross-process gate: the normal owner and a fallback opener
            // can both reach this point, but only one may create a window. The
            // slot is held until `open_window` resolves, so the loser always
            // observes the winner's window and forwards instead.
            let Some(window_slot) = window_chrome::acquire_settings_window_slot(
                (!forward_link.is_empty()).then_some(&forward_link),
            ) else {
                opentaskbar_core::log::info("Settings: window creation slot not acquired");
                cx.quit();
                return;
            };
            let opened = cx.open_window(window_options, move |window, cx| {
                let view = cx.new(|cx| {
                    SettingsView::new_with_recovery(
                        loaded.clone(),
                        settings_unreadable,
                        settings_window_size,
                        window,
                        cx,
                    )
                });
                let weak_view = view.downgrade();
                // Native close requests (Alt+F4 / WM_CLOSE) bypass the Settings
                // caption button, so they share its guarded path: with unsaved
                // edits the close is confirmed first and never writes them.
                window.on_window_should_close(cx, move |window, cx| {
                    let handle = gpui::Window::window_handle(window);
                    let hwnd = SettingsView::window_hwnd(window) as isize;
                    weak_view
                        .update(cx, |view, cx| view.request_window_close(handle, hwnd, cx))
                        .unwrap_or(true)
                });
                view
            });
            cx.spawn(async move |cx| {
                let result = opened.await;
                // Keep the creation slot until the window exists (or creation
                // failed); another opener must never race this decision.
                drop(window_slot);
                cx.update(|cx| match result {
                    Ok(_) => {
                        opentaskbar_core::log::info("Settings: window created");
                        cx.activate(true);
                    }
                    Err(error) => {
                        opentaskbar_core::log::error(format!(
                            "Settings: window creation failed: {error}"
                        ));
                        cx.quit();
                    }
                });
            })
            .detach();
        });
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod preview_isolation_gpui_tests;

#[cfg(test)]
mod close_tests {
    #[test]
    fn native_close_confirms_before_discarding_pending_settings() {
        // Check the close wiring without creating a native Settings window:
        // a dirty close must ask first (and never write), a clean close must
        // not prompt, and the footer Cancel revert stays confirmation-free.
        let source = include_str!("lib.rs").replace("\r\n", "\n");
        // Search only the production part: the full source contains this
        // test's own needle literals, which would seal the assertions.
        let production = source.split("#[cfg(test)]\nmod tests;").next().unwrap();
        let (_, handler) = production
            .split_once("window.on_window_should_close(")
            .unwrap();
        let (handler, _) = handler.split_once("});").unwrap();
        assert!(handler.contains("view.request_window_close(handle, hwnd, cx)"));
        assert!(handler.contains(".unwrap_or(true)"));
        assert!(!production.contains("flush_pending_save"));
        // The in-window caption close button takes the same guarded path.
        let render = include_str!("render.rs");
        assert!(!render.contains("flush_pending_save"));
        assert!(render.contains("this.request_window_close(handle, hwnd, cx)"));
        // The shared close guard lives in the model and must consult the
        // safe-default native confirmation before discarding.
        let state = include_str!("model/state.rs");
        assert!(state.contains("prompt::confirm_replace(title, message)"));
        assert!(state.contains("if self.settings == self.saved_settings"));
        assert!(state.contains("view.discard_pending_changes(cx)"));
    }
}
