//! On-demand GPUI Settings window (`OpenTaskBar.exe --settings`).
//!
//! Grouped settings with a responsive navigation pane and explicit Save/Cancel
//! (the dock only picks up edits after Save writes them).
//! Includes the full `.otbackup` archive UI, theme editor/gallery, hotkey capture,
//! dynamic search catalogue and widget panel host (`SettingsWindow` parity).
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::Mutex;

use std::ops::Range;
use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, App, Application, Bounds, Context, EntityInputHandler,
    FocusHandle, InteractiveElement, KeyBinding, KeyDownEvent, MouseButton, ScrollAnchor,
    ScrollHandle, SharedString, TitlebarOptions, UTF16Selection, Window,
    WindowBackgroundAppearance, WindowBounds, WindowOptions, actions, div, img, prelude::*,
    pulsating_between, px, rgba, size,
};
use opentaskbar_core::dynamic_island;
use opentaskbar_core::hotkey;
use opentaskbar_core::i18n::{self as loc, LANGUAGES};
use opentaskbar_core::paths;
use opentaskbar_core::settings::{
    self, AiUsageRing, AltTabStyle, AppTheme, AutoHideMode, ClockDateFormat, ClockDateLayout,
    ClockDateStyle, DockContentAlignment, DockGapUnit, DockHeightMode, DockPosition, DockSettings,
    DockSize, DockWidthMode, DynamicIslandClosedDisplay, DynamicIslandIdleMode,
    DynamicIslandLayout, DynamicIslandStyle, DynamicIslandVisibilityMode, MiddleClickAction,
    SecondaryAppScope, StartButtonPlacement, SurfaceBackground, TemperatureUnit, WidgetDensityMode,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde_json::{Map, Value, json};
use windows_sys::Win32::Foundation::{HWND, LPARAM};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowThreadProcessId, HWND_BROADCAST, IsWindowVisible, PostMessageW,
    RegisterWindowMessageW, WM_CLOSE,
};

use crate::design::brush::{BrushSpec, GradientSpec, Hsv, MAX_GRADIENT_STOPS};
use crate::design::fonts;
use crate::design::spatial_glass::{
    SpatialGlassConfig, SpatialGlassHost, configure_host_backdrop_window,
};
use crate::design::theme::{
    SurfaceKind, ThemeManager, apply_token_overrides, sync_from_settings, theme_surface_tint,
    token_overrides_from_json,
};
use crate::design::tokens::{EDITOR_TOKENS, Rgba as TokenRgba, TokenKind};
use crate::design::widget_pack::WidgetPackManifest;
use crate::dock::dcomp::{WidgetChipSpec, WidgetIcon};
use crate::platform::cursor_auth;
use crate::platform::theme_packs::{self, ThemePackManifest, ThemePreviewSwatches};
use crate::platform::{country_city, pins, startup_registration, toast, update, win32};
use crate::ui::components::{
    ButtonVariant, DropdownOption, DropdownSelectHandler, FocusModalityObserver, FocusPolicy,
    INPUT_HEIGHT, InputModality, SearchableDropdownHandlers, SearchableDropdownState,
    SettingRowLayout, StatusBannerKind, UiTheme, apply_focus_ring, badge, button,
    button_with_focus, button_with_state, card_button, color_field, compact_card_button,
    current_focus_modality, dialog_button, disabled_hint, dropdown, icon_action_menu, icon_glyph,
    icon_glyph_owned, remove_window_focus_modality, searchable_dropdown, section_card,
    segmented_item, segmented_track, set_window_focus_modality, sidebar_nav_item, spacing,
    status_banner, widget_card, window_id_u64,
};
use crate::ui::hotkey_capture::{self, CaptureEvent};
use crate::ui::prompt;
use crate::ui::settings_search::{self, SettingsSearchEntry};
use crate::ui::text_input::{TextInput, apply_keystroke, blinking_caret};
use crate::widgets;
use crate::widgets::telemetry::AiAuthSource;

// `civil_from_days` is re-exposed here for the unit tests; backup.rs uses its own import.
#[cfg(test)]
use opentaskbar_core::civil_from_days;

mod backup;
mod model;
mod pages;
mod render;
mod theme_editor;
mod widget_cards;
pub mod window_chrome;

pub use self::backup::*;
pub use self::model::*;
pub use self::theme_editor::*;
pub use self::widget_cards::*;

/// Window options for the Settings dialog, kept as a function so the fixed-size/resize contract
/// can be tested directly instead of by scanning this file's source text.
fn settings_window_options(window_bounds: Option<WindowBounds>) -> WindowOptions {
    settings_window_options_for(
        window_bounds,
        size(px(WIN_W), px(WIN_H)),
        loc::t("SettingsTitle"),
    )
}

fn settings_window_options_for(
    window_bounds: Option<WindowBounds>,
    design_size: gpui::Size<gpui::Pixels>,
    title: String,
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
        // Opaque makes GPUI pass ACCENT_DISABLED directly instead of
        // ACCENT_ENABLE_TRANSPARENTGRADIENT (0x00000000), while keeping GPUI's
        // DXGI_ALPHA_MODE_PREMULTIPLIED swapchain so rounded corners never turn black.
        window_background: WindowBackgroundAppearance::Opaque,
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

pub fn run_settings_window() {
    // Single-instance Settings even for external launches: a second `--settings` process
    // focuses the existing window and exits. The lock lives until this function returns.
    opentaskbar_core::log::info("Settings: startup requested");
    let Some(_instance_lock) = window_chrome::acquire_settings_instance() else {
        opentaskbar_core::log::info("Settings: instance acquisition declined");
        return;
    };
    crate::dock::migrate_saved_monitor_bindings(
        &settings::settings_path(),
        &crate::platform::win32::enumerate_display_monitors(),
    );
    let startup = settings::load_with_recovery(&settings::settings_path());
    let loaded = startup.settings;
    let settings_unreadable = startup.unreadable;
    opentaskbar_core::log::info("Settings: configuration loaded");
    Application::new()
        .with_assets(fonts::EmbeddedAssets)
        .run(move |cx: &mut App| {
            opentaskbar_core::log::info("Settings: GPUI initialized");
            let _ = fonts::load_bundled_fonts(cx);
            cx.bind_keys([
                KeyBinding::new("tab", TabNext, None),
                KeyBinding::new("shift-tab", TabPrevious, None),
                KeyBinding::new("escape", CloseWidgetPanel, None),
            ]);
            // Fit the fixed dialog into the primary work area (high DPI on small screens) and
            // center it there instead of on the full display (which ignores the taskbar).
            let work = cx
                .primary_display()
                .and_then(|display| window_chrome::primary_work_area(display.bounds()));
            let settings_window_size = fit_settings_size(work.map(|w| w.size));
            let win_size = settings_window_size;
            let bounds = match work {
                Some(work) => Bounds::centered_at(work.center(), win_size),
                None => Bounds::centered(None, win_size, cx),
            };
            let window_options = settings_window_options(Some(WindowBounds::Windowed(bounds)));
            let opened = cx.open_window(window_options, |window, cx| {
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
            match opened {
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
            }
        });
    crate::design::d2d::release_thread_resources();
    crate::design::spatial_glass::release_thread_resources();
    crate::design::spatial_glass::release_shared_resources();
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod close_tests {
    #[test]
    fn native_close_confirms_before_discarding_pending_settings() {
        // Check the close wiring without creating a native Settings window:
        // a dirty close must ask first (and never write), a clean close must
        // not prompt, and the footer Cancel revert stays confirmation-free.
        let source = include_str!("settings.rs");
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
        let render = include_str!("settings/render.rs");
        assert!(!render.contains("flush_pending_save"));
        assert!(render.contains("this.request_window_close(handle, hwnd, cx)"));
        // The shared close guard lives in the model and must consult the
        // safe-default native confirmation before discarding.
        let state = include_str!("settings/model/state.rs");
        assert!(state.contains("prompt::confirm_replace(&title, &message)"));
        assert!(state.contains("if self.settings == self.saved_settings"));
        assert!(state.contains("view.discard_pending_changes(cx)"));
    }
}
