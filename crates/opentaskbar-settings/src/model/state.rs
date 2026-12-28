// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(clippy::map_unwrap_or)]
use crate::pages::weather::weather_picker_selection;
use crate::*;
use gpui::Focusable;

enum SaveMode {
    Merge,
    Replace,
}

pub(crate) type StepperRead = dyn Fn(&DockSettings) -> i32;
pub(crate) type StepperWrite = dyn Fn(&mut DockSettings, i32);

fn valid_stepper_buffer(value: &str, negative_allowed: bool) -> bool {
    value.len() <= 11
        && value
            .chars()
            .enumerate()
            .all(|(index, ch)| ch.is_ascii_digit() || (negative_allowed && ch == '-' && index == 0))
        && (value.is_empty() || value == "-" || value.parse::<i32>().is_ok())
}

fn parse_stepper_value(value: &str, min: i32, max: i32) -> Option<i32> {
    let value = value.parse::<i32>().ok()?;
    Some(value.clamp(min.min(max), min.max(max)))
}

fn settings_for_save(
    path: &Path,
    baseline: &DockSettings,
    edited: &DockSettings,
    mode: SaveMode,
    monitors: &[win32::MonitorInfo],
) -> std::io::Result<DockSettings> {
    settings_for_save_from_latest(
        settings::try_load_from(path),
        baseline,
        edited,
        mode,
        monitors,
    )
}

fn settings_for_save_from_latest(
    latest: std::io::Result<DockSettings>,
    baseline: &DockSettings,
    edited: &DockSettings,
    mode: SaveMode,
    monitors: &[win32::MonitorInfo],
) -> std::io::Result<DockSettings> {
    if matches!(mode, SaveMode::Replace) {
        return Ok(edited.clone());
    }
    match latest {
        Ok(mut latest) => {
            // A migration may have changed the on-disk keys since Settings loaded.
            // Compare all three snapshots using the same monitor identities.
            let mut baseline = baseline.clone();
            let mut edited = edited.clone();
            for snapshot in [&mut baseline, &mut edited, &mut latest] {
                opentaskbar_platform::monitors::migrate_monitor_bindings(snapshot, monitors);
            }
            settings::merge_edited_settings(&baseline, &edited, latest)
                .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(edited.clone()),
        Err(err) => Err(err),
    }
}

fn write_settings_change(
    path: &Path,
    baseline: &DockSettings,
    edited: &DockSettings,
    mode: SaveMode,
    monitors: &[win32::MonitorInfo],
) -> std::io::Result<DockSettings> {
    write_settings_change_with_backup(path, baseline, edited, mode, monitors, false)
}

/// `backup` keeps a copy of the superseded file under the write lock, for
/// destructive replaces (reset to defaults) that cannot be undone otherwise.
fn write_settings_change_with_backup(
    path: &Path,
    baseline: &DockSettings,
    edited: &DockSettings,
    mode: SaveMode,
    monitors: &[win32::MonitorInfo],
    backup: bool,
) -> std::io::Result<DockSettings> {
    settings::update_settings(path, |latest| {
        if backup {
            backup_settings_file(path);
        }
        let mut next = settings_for_save_from_latest(latest, baseline, edited, mode, monitors)?;
        opentaskbar_platform::monitors::migrate_monitor_bindings(&mut next, monitors);
        next.canonicalize_widget_keys();
        Ok(Some(next))
    })?
    .ok_or_else(|| std::io::Error::other("settings update did not produce a snapshot"))
}

/// Copies the settings file to `<name>.reset-<ms>` before a destructive replace.
/// A failure is logged instead of aborting the explicit user action: writing the
/// replacement would fail too if the directory itself were unusable.
fn backup_settings_file(path: &Path) {
    if !path.exists() {
        return;
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64);
    let mut backup = path.file_name().map_or_else(
        || std::ffi::OsString::from("settings.json"),
        std::ffi::OsStr::to_os_string,
    );
    backup.push(format!(".reset-{stamp}"));
    if let Err(error) = std::fs::copy(path, path.with_file_name(backup)) {
        opentaskbar_core::log::warn(format!(
            "Backing up {} before reset failed: {error}",
            path.display()
        ));
    }
}

impl SettingsView {
    pub(crate) fn new_with_recovery(
        settings: DockSettings,
        settings_unreadable: Option<opentaskbar_core::settings::UnreadableSettings>,
        settings_window_size: gpui::Size<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::new_inner(
            settings,
            settings_unreadable,
            settings_window_size,
            window,
            cx,
            false,
            None,
        )
    }

    pub(crate) fn new_isolated_preview(
        settings: DockSettings,
        initial_page: SettingsPage,
        settings_window_size: gpui::Size<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::new_inner(
            settings,
            None,
            settings_window_size,
            window,
            cx,
            true,
            Some(initial_page),
        )
    }

    fn new_inner(
        settings: DockSettings,
        settings_unreadable: Option<opentaskbar_core::settings::UnreadableSettings>,
        settings_window_size: gpui::Size<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
        isolated_preview: bool,
        forced_page: Option<SettingsPage>,
    ) -> Self {
        if isolated_preview {
            fonts::apply_settings_isolated(&settings);
            sync_from_settings_isolated(&settings, !matches!(settings.theme, AppTheme::Light));
        } else {
            fonts::apply_settings(&settings);
            sync_from_settings(&settings);
        }
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let mut disabled_hint_focus = HashMap::new();
        let mut hint_ids = Vec::new();
        for (prefix, count) in [
            ("hint-displays-", 9),
            ("hint-island-", 25),
            ("hint-page-", 8),
            ("hint-drawer-", 4),
            ("hint-animations-mag-", 4),
            ("hint-animations-card-", 8),
            ("hint-glass-", 8),
            ("hint-opacity-", 5),
        ] {
            hint_ids.extend((0..count).map(|index| format!("{prefix}{index}")));
        }
        hint_ids.push("hint-animations-1".to_owned());
        for id in hint_ids {
            let hint_focus = cx.focus_handle();
            let focused_id = id.clone();
            cx.on_focus(&hint_focus, window, move |view, _, cx| {
                view.active_disabled_hint = Some(focused_id.clone());
                cx.notify();
            })
            .detach();
            let blurred_id = id.clone();
            cx.on_blur(&hint_focus, window, move |view, _, cx| {
                if view.active_disabled_hint.as_deref() == Some(blurred_id.as_str()) {
                    view.active_disabled_hint = None;
                    cx.notify();
                }
            })
            .detach();
            disabled_hint_focus.insert(id, hint_focus);
        }
        let window_id = window_id_u64(window);
        let _ = set_window_focus_modality(window_id, InputModality::Pointer, cx);
        cx.on_window_closed(move |app, _| {
            if !app
                .windows()
                .iter()
                .any(|open| open.window_id().as_u64() == window_id)
            {
                remove_window_focus_modality(window_id, app);
            }
        })
        .detach();
        let widget_runtime = preview_runtime(&settings);
        let is_dark = match settings.theme {
            AppTheme::Dark => true,
            AppTheme::Light => false,
            AppTheme::System | AppTheme::Unknown => {
                if isolated_preview {
                    true
                } else {
                    opentaskbar_design::windows_palette::system_is_dark()
                }
            }
        };
        let glass_cfg = crate::settings_glass_config(&settings, is_dark);
        let mut initial_theme = UiTheme::for_settings_background(
            is_dark,
            settings.settings_background,
            settings.settings_opacity,
        )
        .with_focus_visible(false);
        if glass_cfg.frosted.is_some() {
            initial_theme = initial_theme.with_frosted_levels(is_dark);
        }
        crate::plainui_theme::sync_global_theme(&initial_theme, is_dark);
        let transparent = crate::needs_transparent_surface(
            glass_cfg.enabled,
            settings.settings_background,
            settings.settings_opacity,
        );
        window.set_background_appearance(crate::settings_window_background(transparent));
        let hwnd = configure_settings_glass_hwnd(window, is_dark, glass_cfg.enabled);
        // Rounded Win11 chrome / no phantom NC skirt (after the backdrop margins are set),
        // the real app icon and the cross-process single-instance marker.
        // GPUI test windows have no HWND or Common Controls v6 activation context.
        #[cfg(not(test))]
        window_chrome::apply_window_chrome(hwnd);
        window_chrome::apply_app_icon(hwnd);
        if !isolated_preview {
            window_chrome::mark_settings_window(hwnd);
        }
        let initial_glass_hwnd_state = Some((is_dark, glass_cfg.enabled, transparent));
        let mut spatial_glass = if glass_cfg.enabled {
            SpatialGlassHost::attach(hwnd, false, glass_cfg)
        } else {
            None
        };
        if let Some(ref mut g) = spatial_glass {
            let dpi = win32::dpi_scale(hwnd);
            let vp = window.viewport_size();
            // The window may be clamped below WIN_W×WIN_H to fit the work area: use the
            // real viewport so the glass rim matches the visible window edge.
            let w_px = (f32::from(vp.width) * dpi).max(2.0);
            let h_px = (f32::from(vp.height) * dpi).max(2.0);
            let radius_px = (settings_corner_radius(window_chrome::is_windows_11()) * dpi).round();
            g.sync_rect(0.0, 0.0, w_px, h_px, radius_px, dpi, 0.0, 0.0);
        }
        let installed_fonts = if isolated_preview {
            Vec::new()
        } else {
            fonts::installed_fonts().to_vec()
        };
        let (weather_country, weather_cities, weather_city_index) =
            weather_picker_selection(&settings);
        let accent = opentaskbar_design::active_palette(is_dark).accent;
        let brush_color = opentaskbar_design::tokens::Rgba::from_rgb(accent.0, accent.1, accent.2);
        let (startup_enabled, startup_error) = if isolated_preview {
            (false, None)
        } else {
            startup_registration::read()
        };
        let startup_elevated =
            !isolated_preview && startup_enabled && startup_registration::elevated();
        let uri_protocol_registered =
            !isolated_preview && opentaskbar_platform::uri_protocol::is_registered();
        let mut widget_input_focus = HashMap::new();
        for meta in widgets::telemetry::AI_PROVIDERS {
            widget_input_focus.insert(meta.id, cx.focus_handle());
        }
        for key in widgets::telemetry::DeveloperWidget::ALL
            .into_iter()
            .filter_map(widgets::telemetry::DeveloperWidget::secret_key)
            .chain(DEVELOPER_ACCOUNT_FIELDS)
            .chain([widgets::TWITCH_CHANNELS_SETTING])
            .chain([
                widgets::KICK_CHANNELS_SETTING,
                "weather-extra-city",
                "prayer-extra-country",
                "prayer-extra-city",
            ])
        {
            widget_input_focus
                .entry(key)
                .or_insert_with(|| cx.focus_handle());
        }
        let stock_market_secret_focus = cx.focus_handle();
        let github_activity_secret_focus = cx.focus_handle();
        let email_credentials_present = !isolated_preview
            && (widgets::telemetry::outlook_credentials_present()
                || widgets::telemetry::gmail_credentials_present());
        let email_client_id = settings.email_client_id();
        let google_client_id = settings.google_email_client_id();
        let (email_accounts, email_client_id_changed, email_status) = if isolated_preview
            || (email_client_id.is_empty() && google_client_id.is_empty())
        {
            (
                Vec::new(),
                false,
                Some(loc::t(loc::Key::EmailClientIdMissing).to_owned()),
            )
        } else {
            match widgets::telemetry::connected_email_accounts(&email_client_id, &google_client_id)
            {
                Ok(accounts) => {
                    let status = accounts
                        .is_empty()
                        .then(|| loc::t(loc::Key::EmailNotConnected).to_owned());
                    (accounts, false, status)
                }
                Err(state) => (
                    Vec::new(),
                    state == widgets::telemetry::EmailActivityState::ClientIdChanged,
                    Some(loc::t(widgets::email_activity_state_key(state)).to_owned()),
                ),
            }
        };
        let mut analytics_secret_focus = HashMap::new();
        for meta in widgets::telemetry::ANALYTICS_PROVIDERS {
            analytics_secret_focus.insert(meta.id, cx.focus_handle());
        }
        let initial_plausible_site_id = settings.plausible_site_id.clone();
        let initial_plausible_site_id_len = initial_plausible_site_id.encode_utf16().count();
        let mut social_id_buffers = HashMap::new();
        let mut social_id_selections = HashMap::new();
        let mut social_id_focus = HashMap::new();
        let mut social_secret_focus = HashMap::new();
        let yt_initial = settings.youtube_channel_id.clone();
        let yt_len = yt_initial.encode_utf16().count();
        social_id_buffers.insert(widgets::telemetry::SOCIAL_YOUTUBE_ID, yt_initial);
        social_id_selections.insert(widgets::telemetry::SOCIAL_YOUTUBE_ID, yt_len..yt_len);
        social_id_focus.insert(widgets::telemetry::SOCIAL_YOUTUBE_ID, cx.focus_handle());
        social_secret_focus.insert(widgets::telemetry::SOCIAL_YOUTUBE_ID, cx.focus_handle());
        for (wid, initial) in [
            (
                widgets::telemetry::SOCIAL_TWITCH_ID,
                settings.social_twitch_handle.clone(),
            ),
            (
                widgets::telemetry::SOCIAL_KICK_ID,
                settings.social_kick_handle.clone(),
            ),
            (
                widgets::telemetry::SOCIAL_INSTAGRAM_ID,
                settings.social_instagram_handle.clone(),
            ),
            (
                widgets::telemetry::SOCIAL_X_ID,
                settings.social_x_handle.clone(),
            ),
        ] {
            let len = initial.encode_utf16().count();
            social_id_buffers.insert(wid, initial);
            social_id_selections.insert(wid, len..len);
            social_id_focus.insert(wid, cx.focus_handle());
            if matches!(
                wid,
                widgets::telemetry::SOCIAL_INSTAGRAM_ID | widgets::telemetry::SOCIAL_X_ID
            ) {
                social_secret_focus.insert(wid, cx.focus_handle());
            }
        }
        let initial_theme_name = if !isolated_preview
            && !settings.theme_pack.trim().is_empty()
            && !theme_packs::is_built_in(&settings.theme_pack)
        {
            theme_packs::ThemePack::load(&Self::themes_root().join(&settings.theme_pack))
                .map(|p| p.display_name().to_owned())
                .unwrap_or_else(|_| settings.theme_pack.clone())
        } else {
            String::new()
        };
        let initial_theme_name_len = initial_theme_name.encode_utf16().count();
        // `--settings-widget <id>` opens Settings straight on the Widgets page with that card
        // (and only that card) expanded, instead of dropping the user on the Dock page.
        // `--settings-section <slug>` opens Settings straight on the requested section page.
        let cli_args: Vec<String> = if isolated_preview {
            Vec::new()
        } else {
            std::env::args().skip(1).collect()
        };
        let deep_link_widget = settings_widget_deep_link(cli_args.iter().cloned());
        let deep_link_section =
            opentaskbar_core::external_command::parse_settings_section_arg(cli_args.iter());
        let deep_link_page = deep_link_section.map(settings_page_for_section);
        let initial_page = if deep_link_widget.is_some() {
            SettingsPage::Widgets
        } else {
            deep_link_page.unwrap_or(SettingsPage::Dock)
        };
        let scroll_handle = ScrollHandle::new();
        let mut view = Self {
            widget_list_view: false,
            widget_category: "All",
            theme_nav_filter: if matches!(
                deep_link_section,
                Some(opentaskbar_core::external_command::SettingsSection::Animations)
            ) {
                ThemeNavFilter::Animations
            } else {
                ThemeNavFilter::All
            },
            theme_surface_tab: ThemeSurfaceTab::Dock,
            theme_packs_cache: None,
            last_glass_sync: None,
            system_is_dark: if isolated_preview {
                is_dark
            } else {
                opentaskbar_design::windows_palette::system_is_dark()
            },
            theme_studio_open: false,
            theme_studio_focus: cx.focus_handle(),
            theme_studio_scroll: ScrollHandle::new(),
            theme_prev_snapshot: None,
            save_bar_visible: false,
            save_bar_ever_shown: false,
            save_bar_anim_gen: 0,
            page: initial_page,
            selected_account_provider: "aiusage_codex",
            focus,
            settings_window_size,
            disabled_hint_focus,
            switch_focus: std::cell::RefCell::new(HashMap::new()),
            plain_inputs: std::cell::RefCell::new(HashMap::new()),
            active_disabled_hint: None,
            search_text: String::new(),
            search_selection: 0..0,
            search_focus: cx.focus_handle(),
            typing: search_motion::Typing::default(),
            result_rows: search_motion::Rows::default(),
            widget_grid: search_motion::Grid::default(),
            search_transition: SearchTransition::idle(),
            search_selected_index: 0,
            search_results_scroll: ScrollHandle::new(),
            search_return_focus: None,
            ime_marked: None,
            stepper_edit: None,
            stepper_edit_focus: cx.focus_handle(),
            custom_theme_name: initial_theme_name,
            custom_theme_name_selection: initial_theme_name_len..initial_theme_name_len,
            custom_theme_name_focus: cx.focus_handle(),
            widget_input_buffers: HashMap::new(),
            widget_input_selections: HashMap::new(),
            widget_input_focus,
            stock_market_secret_buffer: String::new(),
            stock_market_secret_selection: 0..0,
            stock_market_secret_focus,
            screen_time_last_clear: None,
            stock_market_key_status: None,
            github_activity_secret_buffer: String::new(),
            github_activity_secret_selection: 0..0,
            github_activity_secret_focus,
            github_activity_key_status: None,
            github_activity_repository_status: None,
            insight_status: None,
            email_accounts,
            email_credentials_present,
            email_client_id_changed,
            email_status,
            email_advanced_open: false,
            email_connecting: false,
            email_consent_open: false,
            email_connect_focus: cx.focus_handle(),
            email_consent_cancel_focus: cx.focus_handle(),
            email_consent_continue_focus: cx.focus_handle(),
            email_consent_body_focus: cx.focus_handle(),
            email_consent_body_scroll: ScrollHandle::new(),
            stock_market_symbol_status: None,
            ai_test_status: HashMap::new(),
            ai_testing: HashSet::new(),
            analytics_secret_buffers: HashMap::new(),
            analytics_secret_selections: HashMap::new(),
            analytics_secret_focus,
            analytics_test_status: HashMap::new(),
            analytics_testing: HashSet::new(),
            plausible_site_id_buf: initial_plausible_site_id,
            plausible_site_id_selection: initial_plausible_site_id_len
                ..initial_plausible_site_id_len,
            plausible_site_id_focus: cx.focus_handle(),
            social_id_buffers,
            social_id_selections,
            social_id_focus,
            social_secret_buffers: HashMap::new(),
            social_secret_selections: HashMap::new(),
            social_secret_focus,
            social_test_status: HashMap::new(),
            social_testing: HashSet::new(),
            ai_revealed_emails: HashSet::new(),
            ai_identity_cache: HashMap::new(),
            ai_auth_probe_cache: if isolated_preview {
                HashMap::new()
            } else {
                widgets::telemetry::AI_PROVIDERS
                    .iter()
                    .map(|meta| (meta.id, widgets::telemetry::ai_auth_probe(meta.id)))
                    .collect()
            },
            ai_identity_dirty: widgets::telemetry::AI_PROVIDERS
                .iter()
                .map(|meta| meta.id)
                .collect(),
            ai_identity_page_visible: false,
            ai_refresh_records: if isolated_preview {
                HashMap::new()
            } else {
                widgets::telemetry::ai_provider_refresh_records()
            },
            holiday_reports: Vec::new(),
            holiday_busy: false,
            ai_state_poll_task: None,
            saved_settings: settings.clone(),
            settings,
            widget_previews: None,
            icon_previews: std::cell::RefCell::new(None),
            widget_runtime,
            custom_widget_errors: HashMap::new(),
            last_rendered_page: initial_page,
            page_transition_started: None,
            page_slide_direction: 1.0,
            open_dropdown: None,
            chip_look_scope: None,
            startup_enabled,
            startup_elevated,
            startup_status: startup_error.map(loc::t).unwrap_or_default().to_owned(),
            uri_protocol_registered,
            uri_protocol_status: String::new(),
            scroll_handle,
            sidebar_scroll_handle: ScrollHandle::new(),
            scrollbar_drag: None,
            account_list_scroll: ScrollHandle::new(),
            highlight_row: None,
            scroll_anchor: None,
            // Surface a rejected settings file from the first frame: saving is
            // blocked for the session, so the banner (with "Start clean")
            // must not wait for a failed Save attempt to appear.
            save_error: settings_unreadable
                .map(|reason| loc::t(loc::Key::SettingsFileUnreadableReason.arg(reason.kind()))),
            saved_confirmation: false,
            saved_confirmation_generation: 0,
            saved_confirmation_task: None,
            settings_unreadable,
            font_downloads: FontDownloads::new(&installed_fonts),
            installed_fonts,
            font_picker: SearchableDropdownState::new(),
            font_picker_focus: cx.focus_handle(),
            recording_hotkey: None,
            recording_generation: 0,
            hotkey_error: None,
            theme_status: String::new(),
            appearance_share: crate::pages::themes::AppearanceShare::default(),
            close_confirm_pending: false,
            isolated_preview,
            #[cfg(test)]
            test_settings_path: None,
            stepper_repeat_generation: 0,
            stepper_repeat_task: None,
            stepper_repeat_dirty: false,
            update_status: String::new(),
            update_release: None,
            widget_panel: None,
            backup_status: String::new(),
            backup_preview: None,
            diagnostic_sections: opentaskbar_platform::diagnostics::SectionSet::all(),
            diagnostic_preview: None,
            diagnostic_selected_file: 0,
            diagnostic_status: String::new(),
            weather_country,
            weather_cities,
            weather_city_index,
            country_picker: SearchableDropdownState::new(),
            city_picker: SearchableDropdownState::new(),
            country_picker_focus: cx.focus_handle(),
            city_picker_focus: cx.focus_handle(),
            place_picker: SearchableDropdownState::new(),
            place_picker_focus: cx.focus_handle(),
            weather_place_results: Vec::new(),
            weather_place_search_generation: 0,
            weather_district_cache: None,
            weather_district_generation: 0,
            weather_district_fetch_key: None,
            weather_location_detection: WeatherLocationDetection::Idle,
            weather_location_generation: 0,
            weather_reload_generation: 0,
            prayer_country_picker: SearchableDropdownState::new(),
            prayer_city_picker: SearchableDropdownState::new(),
            prayer_country_picker_focus: cx.focus_handle(),
            prayer_city_picker_focus: cx.focus_handle(),
            prayer_reload_generation: 0,
            prayer_default_country: None,
            token_name: "AccentBrush".to_owned(),
            token_apply_status: loc::t(loc::Key::TokenApplyHint).to_owned(),
            brush_picker_open: false,
            brush_snapshot: None,
            brush_modal_offset: (0.0, 0.0),
            brush_drag_origin: None,
            brush_picker_target: BrushPickerTarget::ThemeToken,
            brush_hex_focus: cx.focus_handle(),
            widget_panel_focus: cx.focus_handle(),
            brush_picker_focus: cx.focus_handle(),
            overlay_return_focus: None,
            brush_mode: BrushMode::Solid,
            brush_hsv: Hsv::from(brush_color),
            brush_alpha: brush_color.a,
            brush_angle: 90.0,
            brush_stops: GradientSpec::from_endpoints(brush_color.darken(0.35), brush_color, 90.0)
                .stops,
            brush_selected_stop: 0,
            brush_hex: brush_color.hex(),
            brush_hex_selection: 0..0,
            spatial_glass,
            last_glass_hwnd_state: initial_glass_hwnd_state,
            ai_status: loc::t(if !isolated_preview && cursor_auth::has_session() {
                "AiCursorSignedIn"
            } else {
                "AiCursorNotSignedIn"
            })
            .to_owned(),
            display_monitors: if isolated_preview {
                Vec::new()
            } else {
                win32::enumerate_display_monitors()
            },
            display_friendly_names: if isolated_preview {
                HashMap::new()
            } else {
                win32::friendly_monitor_names()
            },
            selected_display: None,
            island_drag_grab_offset: None,
            dock_drag_grab_offset: None,
            #[cfg(test)]
            dock_track_test_bounds: std::cell::RefCell::new(HashMap::new()),
        };
        if let Some(page) = forced_page {
            view.page = page;
            view.last_rendered_page = page;
        }
        if !isolated_preview {
            // Populate countries and the selected (or displayed default) country's
            // cities in the background; flags are bundled, so the picker needs no
            // network for images.
            view.refresh_weather_countries(cx);
            view.ensure_weather_cities_loaded(cx);
            view.ensure_prayer_cities_loaded(cx);
            if let Some(id) = deep_link_widget {
                view.open_widget_editor(WidgetEditor::Widget(id), cx);
            }
        }
        cx.on_blur(&view.stepper_edit_focus, window, |view, _, cx| {
            if !view.commit_stepper_edit(cx) {
                view.cancel_stepper_edit(cx);
            }
        })
        .detach();
        if !isolated_preview {
            // A dock context menu can switch profiles while this separate process is inactive.
            cx.observe_window_activation(window, Self::reload_on_activation)
                .detach();
            // Handle native display, theme, and forwarded deep-link messages outside the WndProc.
            window_chrome::reset_window_change_signal();
            cx.spawn_in(window, async move |this, cx| {
                while let Some(changes) = window_chrome::next_window_change().await {
                    if this
                        .update_in(cx, |view, window, cx| {
                            if changes.display {
                                view.refresh_display_monitors(cx);
                            }
                            if changes.theme {
                                view.system_is_dark =
                                    opentaskbar_design::windows_palette::system_is_dark();
                                let dark = view.resolve_is_dark();
                                let polarity_changed = view.settings.theme == AppTheme::System
                                    && dark
                                        != (opentaskbar_design::theme::ThemeManager::effective_theme()
                                            == AppTheme::Dark);
                                // Accent changes keep the same polarity, so compare the
                                // Windows palette as well instead of only light/dark.
                                let palette_changed =
                                    opentaskbar_design::theme::windows_palette_differs(
                                        &opentaskbar_design::windows_palette::read_for(dark),
                                    );
                                // Transparency effects and high contrast change the glass
                                // without touching the palette.
                                let glass = crate::settings_glass_config(&view.settings, dark);
                                let glass_changed = view
                                    .last_glass_sync
                                    .is_some_and(|(config, .., live)| {
                                        config != glass
                                            || live
                                                != opentaskbar_design::windows_palette::live_backdrop_available()
                                    })
                                    || view
                                        .last_glass_hwnd_state
                                        .is_some_and(|(_, enabled, _)| enabled != glass.enabled);
                                if polarity_changed || palette_changed || glass_changed {
                                    sync_from_settings(&view.settings);
                                    cx.notify();
                                }
                            }
                            if let Some(link) = changes.deep_link {
                                view.navigate_deep_link(link, window, cx);
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
        }
        view
    }

    /// Applies a validated deep link forwarded to the live Settings window (switching to the
    /// target page, opening the requested widget editor if present, scrolling the card into
    /// view, and bringing the window to the foreground).
    pub(crate) fn navigate_deep_link(
        &mut self,
        link: window_chrome::DeepLink,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let hwnd = Self::window_hwnd(window);
        if link.is_empty() {
            window_chrome::focus_settings_hwnd(hwnd as HWND);
            return;
        }
        self.cancel_hotkey_recording(hwnd as isize, cx);
        self.clear_search();
        self.open_dropdown = None;
        self.finish_stepper_edit(cx);
        self.brush_picker_open = false;
        if self.theme_studio_open {
            // Leaving the studio through a deep link is a close: roll back its
            // draft edits instead of leaving them live.
            self.end_theme_studio_session(true);
            self.theme_studio_open = false;
            self.sync_settings_glass(window);
        }

        if let Some(widget_id) = link.widget {
            self.page = SettingsPage::Widgets;
            self.widget_category = "All";
            self.scroll_handle.set_offset(gpui::point(px(0.0), px(0.0)));
            self.open_widget_editor(WidgetEditor::Widget(widget_id.clone()), cx);

            let target = format!("widget-{widget_id}");
            self.highlight_row = Some(target.clone());
            self.scroll_anchor = Some(ScrollAnchor::for_handle(self.scroll_handle.clone()));
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                cx.update(gpui::App::refresh_windows);
                cx.background_executor()
                    .timer(Duration::from_millis(1800))
                    .await;
                let _ = this.update(cx, |view, cx| {
                    if view.highlight_row.as_deref() == Some(target.as_str()) {
                        view.highlight_row = None;
                        view.scroll_anchor = None;
                        cx.notify();
                    }
                });
            })
            .detach();
        } else if let Some(section) = link.section {
            self.widget_panel = None;
            let target_page = settings_page_for_section(section);
            self.page = target_page;
            if target_page == SettingsPage::Displays {
                self.refresh_display_monitors(cx);
            }
            if target_page == SettingsPage::Themes {
                self.theme_nav_filter = if matches!(
                    section,
                    opentaskbar_core::external_command::SettingsSection::Animations
                ) {
                    ThemeNavFilter::Animations
                } else {
                    ThemeNavFilter::All
                };
            }
            self.scroll_handle.set_offset(gpui::point(px(0.0), px(0.0)));
            self.highlight_row = None;
            self.scroll_anchor = None;
        }

        window_chrome::focus_settings_hwnd(hwnd as HWND);
        cx.notify();
    }

    pub(crate) fn refresh_display_monitors(&mut self, cx: &mut Context<Self>) -> bool {
        let next_monitors = win32::enumerate_display_monitors();
        let next_names = win32::friendly_monitor_names();
        let changed = apply_display_snapshot(
            &mut self.display_monitors,
            &mut self.display_friendly_names,
            next_monitors,
            next_names,
        );
        if changed {
            cx.notify();
        }
        changed
    }

    fn reload_on_activation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.isolated_preview {
            return;
        }
        if !window.is_window_active() {
            // Focus loss must stop a held stepper so no repeat timer keeps running in the
            // background; the accumulated value is persisted once here.
            self.end_stepper_repeat(cx);
            return;
        }
        // Returning from an external CLI/OAuth sign-in is the only reliable moment to
        // re-read local account identity without polling. Refresh once per activation.
        self.invalidate_ai_auth_probe_cache();
        self.refresh_ai_refresh_records();
        if self.page == SettingsPage::AiAccounts {
            self.invalidate_ai_identity_cache();
            cx.notify();
        }
        // Topology updates are independent of settings.json edits: notify immediately when
        // monitors changed even if saved settings are identical.
        self.refresh_display_monitors(cx);
        let Ok(latest) = settings::try_load_from(&settings::settings_path()) else {
            return;
        };
        if latest == self.saved_settings {
            return;
        }
        if let Ok(merged) =
            settings::merge_edited_settings(&self.saved_settings, &self.settings, latest.clone())
        {
            let weather_changed = self.settings.weather_city != merged.weather_city
                || self.settings.active_profile != merged.active_profile
                || self.settings.language != merged.language;
            let prayer_changed = self.settings.prayer_country != merged.prayer_country
                || self.settings.active_profile != merged.active_profile;
            if let Some(panel) = &mut self.widget_panel {
                if let Ok(baseline) = settings::merge_edited_settings(
                    &self.saved_settings,
                    &panel.baseline,
                    latest.clone(),
                ) {
                    panel.baseline = baseline;
                } else {
                    return;
                }
            }
            self.saved_settings = latest;
            self.settings = merged;
            self.apply_reloaded_settings();
            if weather_changed {
                self.sync_weather_picker(cx);
            }
            if prayer_changed {
                self.ensure_prayer_cities_loaded(cx);
            }
            cx.notify();
        }
    }

    fn apply_reloaded_settings(&mut self) {
        self.sync_text_buffers_from_settings();
        if self.isolated_preview {
            fonts::apply_settings_isolated(&self.settings);
            loc::set_language(&self.settings.language);
            sync_from_settings_isolated(
                &self.settings,
                !matches!(self.settings.theme, AppTheme::Light),
            );
        } else {
            fonts::apply_settings(&self.settings);
            loc::set_language(&self.settings.language);
            sync_from_settings(&self.settings);
        }
        self.widget_runtime.tick_timers(&self.settings);
    }

    pub(crate) fn focused_text_field(&self, window: &Window) -> ActiveTextField {
        if self.stepper_edit_focus.is_focused(window)
            && let Some(edit) = self.stepper_edit.as_ref()
        {
            return ActiveTextField::Stepper(edit.id);
        }
        if self.custom_theme_name_focus.is_focused(window) {
            return ActiveTextField::CustomThemeName;
        }
        if self.plausible_site_id_focus.is_focused(window) {
            return ActiveTextField::PlausibleSiteId;
        }
        for (&provider_id, handle) in &self.widget_input_focus {
            if handle.is_focused(window) {
                return ActiveTextField::WidgetInput(provider_id);
            }
        }
        if self.stock_market_secret_focus.is_focused(window) {
            return ActiveTextField::StockMarketSecret;
        }
        if self.github_activity_secret_focus.is_focused(window) {
            return ActiveTextField::GitHubActivitySecret;
        }
        for (&provider_id, handle) in &self.analytics_secret_focus {
            if handle.is_focused(window) {
                return ActiveTextField::AnalyticsSecret(provider_id);
            }
        }
        for (&widget_id, handle) in &self.social_id_focus {
            if handle.is_focused(window) {
                return ActiveTextField::SocialId(widget_id);
            }
        }
        for (&widget_id, handle) in &self.social_secret_focus {
            if handle.is_focused(window) {
                return ActiveTextField::SocialSecret(widget_id);
            }
        }
        for (&provider_id, handle) in &self.widget_input_focus {
            if handle.is_focused(window) {
                return ActiveTextField::WidgetInput(provider_id);
            }
        }
        ActiveTextField::Search
    }

    pub(crate) fn text_field_ref(&self, field: ActiveTextField) -> (&str, Range<usize>) {
        match field {
            ActiveTextField::Search => (self.search_text.as_str(), self.search_selection.clone()),
            ActiveTextField::CustomThemeName => (
                self.custom_theme_name.as_str(),
                self.custom_theme_name_selection.clone(),
            ),
            ActiveTextField::WidgetInput(pid) => {
                let text = self
                    .widget_input_buffers
                    .get(pid)
                    .map(String::as_str)
                    .unwrap_or("");
                let len = text.encode_utf16().count();
                let sel = self
                    .widget_input_selections
                    .get(pid)
                    .cloned()
                    .unwrap_or(len..len);
                (text, sel)
            }
            ActiveTextField::StockMarketSecret => (
                self.stock_market_secret_buffer.as_str(),
                self.stock_market_secret_selection.clone(),
            ),
            ActiveTextField::GitHubActivitySecret => (
                self.github_activity_secret_buffer.as_str(),
                self.github_activity_secret_selection.clone(),
            ),
            ActiveTextField::Stepper(id) => self
                .stepper_edit
                .as_ref()
                .filter(|edit| edit.id == id)
                .map_or(("", 0..0), |edit| {
                    (edit.value.as_str(), edit.selection.clone())
                }),
            ActiveTextField::AnalyticsSecret(pid) => {
                let text = self
                    .analytics_secret_buffers
                    .get(pid)
                    .map(String::as_str)
                    .unwrap_or("");
                let len = text.encode_utf16().count();
                let sel = self
                    .analytics_secret_selections
                    .get(pid)
                    .cloned()
                    .unwrap_or(len..len);
                (text, sel)
            }
            ActiveTextField::PlausibleSiteId => (
                self.plausible_site_id_buf.as_str(),
                self.plausible_site_id_selection.clone(),
            ),
            ActiveTextField::SocialId(wid) => {
                let text = self
                    .social_id_buffers
                    .get(wid)
                    .map(String::as_str)
                    .unwrap_or("");
                let len = text.encode_utf16().count();
                let sel = self
                    .social_id_selections
                    .get(wid)
                    .cloned()
                    .unwrap_or(len..len);
                (text, sel)
            }
            ActiveTextField::SocialSecret(wid) => {
                let text = self
                    .social_secret_buffers
                    .get(wid)
                    .map(String::as_str)
                    .unwrap_or("");
                let len = text.encode_utf16().count();
                let sel = self
                    .social_secret_selections
                    .get(wid)
                    .cloned()
                    .unwrap_or(len..len);
                (text, sel)
            }
        }
    }

    pub(crate) fn replace_text_field_range(
        &mut self,
        field: ActiveTextField,
        range: Range<usize>,
        text: &str,
    ) {
        // Any direct edit ends the current IME composition's marked range;
        // `replace_and_mark_text_in_range` re-establishes it right after.
        self.ime_marked = None;
        // Strip newlines from single-line inputs (e.g. pasted API keys or theme names).
        let clean: String = text
            .chars()
            .filter(|ch| !matches!(ch, '\r' | '\n'))
            .collect();
        if let ActiveTextField::Stepper(id) = field {
            let Some(edit) = self.stepper_edit.as_mut().filter(|edit| edit.id == id) else {
                return;
            };
            let range = opentaskbar_ui::text_input::clamp_selection(&edit.value, range);
            let bytes =
                opentaskbar_ui::text_input::byte_range_for_utf16(&edit.value, range.clone());
            let start_byte = bytes.start;
            let end_byte = bytes.end;
            let mut next = String::with_capacity(edit.value.len() + clean.len());
            next.push_str(&edit.value[..start_byte]);
            next.push_str(&clean);
            next.push_str(&edit.value[end_byte..]);
            if valid_stepper_buffer(&next, edit.min < 0) {
                let cursor = range.start + clean.encode_utf16().count();
                edit.value = next;
                edit.selection = cursor..cursor;
            }
            return;
        }
        let (buf, sel) = match field {
            ActiveTextField::Search => {
                if self.page == SettingsPage::Widgets {
                    self.widget_category = "All";
                    self.scroll_handle.set_offset(gpui::point(px(0.0), px(0.0)));
                }
                (&mut self.search_text, &mut self.search_selection)
            }
            ActiveTextField::CustomThemeName => (
                &mut self.custom_theme_name,
                &mut self.custom_theme_name_selection,
            ),
            ActiveTextField::WidgetInput(pid) => {
                let buf = self.widget_input_buffers.entry(pid).or_default();
                let len = buf.encode_utf16().count();
                let sel = self.widget_input_selections.entry(pid).or_insert(len..len);
                (buf, sel)
            }
            ActiveTextField::StockMarketSecret => (
                &mut self.stock_market_secret_buffer,
                &mut self.stock_market_secret_selection,
            ),
            ActiveTextField::GitHubActivitySecret => (
                &mut self.github_activity_secret_buffer,
                &mut self.github_activity_secret_selection,
            ),
            ActiveTextField::Stepper(_) => return,
            ActiveTextField::AnalyticsSecret(pid) => {
                let buf = self.analytics_secret_buffers.entry(pid).or_default();
                let len = buf.encode_utf16().count();
                let sel = self
                    .analytics_secret_selections
                    .entry(pid)
                    .or_insert(len..len);
                (buf, sel)
            }
            ActiveTextField::PlausibleSiteId => (
                &mut self.plausible_site_id_buf,
                &mut self.plausible_site_id_selection,
            ),
            ActiveTextField::SocialId(wid) => {
                let buf = self.social_id_buffers.entry(wid).or_default();
                let len = buf.encode_utf16().count();
                let sel = self.social_id_selections.entry(wid).or_insert(len..len);
                (buf, sel)
            }
            ActiveTextField::SocialSecret(wid) => {
                let buf = self.social_secret_buffers.entry(wid).or_default();
                let len = buf.encode_utf16().count();
                let sel = self.social_secret_selections.entry(wid).or_insert(len..len);
                (buf, sel)
            }
        };
        let range = opentaskbar_ui::text_input::clamp_selection(buf, range);
        let bytes = opentaskbar_ui::text_input::byte_range_for_utf16(buf, range.clone());
        let start_byte = bytes.start;
        let end_byte = bytes.end;

        let mut next = String::with_capacity(buf.len() + clean.len());
        next.push_str(&buf[..start_byte]);
        next.push_str(&clean);
        next.push_str(&buf[end_byte..]);

        if field == ActiveTextField::StockMarketSecret && next.len() > 4096 {
            self.stock_market_key_status =
                Some(loc::t(loc::Key::StockMarketApiKeyTooLong).to_owned());
            return;
        }
        if field == ActiveTextField::GitHubActivitySecret && next.len() > 4096 {
            self.github_activity_key_status =
                Some(loc::t(loc::Key::GitHubActivityTokenTooLong).to_owned());
            return;
        }

        let cursor = range.start + clean.encode_utf16().count();
        *buf = next;
        *sel = cursor..cursor;
        if field == ActiveTextField::StockMarketSecret {
            self.stock_market_key_status = None;
        }
        if field == ActiveTextField::GitHubActivitySecret {
            self.github_activity_key_status = None;
        }
        if field == ActiveTextField::Search {
            // Any edit means the user is searching again; the previous jump marker is stale.
            self.highlight_row = None;
            self.scroll_anchor = None;
            self.search_selected_index = 0;
            self.search_results_scroll
                .set_offset(gpui::point(px(0.0), px(0.0)));
        }
    }

    pub(crate) fn begin_stepper_edit(
        &mut self,
        mut edit: StepperEdit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.stepper_edit.is_some() && !self.commit_stepper_edit(cx) {
            return;
        }
        let bounds = (edit.min.min(edit.max), edit.min.max(edit.max));
        let len = edit.value.encode_utf16().count();
        edit.selection = 0..len;
        edit.min = bounds.0;
        edit.max = bounds.1;
        self.stepper_edit = Some(edit);
        self.end_stepper_repeat(cx);
        self.stepper_edit_focus.focus(window, cx);
        cx.notify();
    }

    pub(crate) fn commit_stepper_edit(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(edit) = self.stepper_edit.take() else {
            return true;
        };
        if edit.value.is_empty() || edit.value == "-" {
            cx.notify();
            return true;
        }
        let Some(value) = parse_stepper_value(&edit.value, edit.min, edit.max) else {
            self.stepper_edit = Some(edit);
            cx.notify();
            return false;
        };
        let current = (edit.read)(&self.settings);
        (edit.write)(&mut self.settings, value);
        if value != current {
            self.auto_save(cx);
        }
        cx.notify();
        true
    }

    pub(crate) fn cancel_stepper_edit(&mut self, cx: &mut Context<Self>) {
        self.stepper_edit = None;
        cx.notify();
    }

    pub(crate) fn finish_stepper_edit(&mut self, cx: &mut Context<Self>) {
        if !self.commit_stepper_edit(cx) {
            self.cancel_stepper_edit(cx);
        }
    }

    /// Sets one field's selection (UTF-16 offsets), clamped to its text length.
    pub(crate) fn set_text_field_selection(&mut self, field: ActiveTextField, range: Range<usize>) {
        let (text, _) = self.text_field_ref(field);
        let len = text.encode_utf16().count();
        let start = range.start.min(len);
        let end = range.end.clamp(start, len);
        match field {
            ActiveTextField::Search => self.search_selection = start..end,
            ActiveTextField::CustomThemeName => self.custom_theme_name_selection = start..end,
            ActiveTextField::WidgetInput(pid) => {
                self.widget_input_selections.insert(pid, start..end);
            }
            ActiveTextField::Stepper(id) => {
                if let Some(edit) = self.stepper_edit.as_mut().filter(|edit| edit.id == id) {
                    edit.selection = start..end;
                }
            }
            ActiveTextField::StockMarketSecret => self.stock_market_secret_selection = start..end,
            ActiveTextField::GitHubActivitySecret => {
                self.github_activity_secret_selection = start..end;
            }
            ActiveTextField::AnalyticsSecret(pid) => {
                self.analytics_secret_selections.insert(pid, start..end);
            }
            ActiveTextField::PlausibleSiteId => self.plausible_site_id_selection = start..end,
            ActiveTextField::SocialId(wid) => {
                self.social_id_selections.insert(wid, start..end);
            }
            ActiveTextField::SocialSecret(wid) => {
                self.social_secret_selections.insert(wid, start..end);
            }
        }
    }

    /// Selects the whole text of `field`.
    pub(crate) fn select_all_text_field(&mut self, field: ActiveTextField) {
        let (text, _) = self.text_field_ref(field);
        let len = text.encode_utf16().count();
        self.set_text_field_selection(field, 0..len);
    }

    /// Copies (or cuts) the selected text of `field` to the clipboard.
    pub(crate) fn copy_text_field(
        &mut self,
        field: ActiveTextField,
        cut: bool,
        cx: &mut Context<Self>,
    ) {
        use opentaskbar_ui::text_input as edit;
        let (selected, range) = {
            let (text, selection) = self.text_field_ref(field);
            let range = edit::byte_range_for_utf16(text, edit::clamp_selection(text, selection));
            (text[range.clone()].to_owned(), range)
        };
        if range.is_empty() {
            return;
        }
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(selected));
        if cut {
            let (text, _) = self.text_field_ref(field);
            let from = edit::utf16_index_for_byte(text, range.start);
            let to = edit::utf16_index_for_byte(text, range.end);
            self.replace_text_field_range(field, from..to, "");
            cx.notify();
        }
    }

    /// Moves the caret (or extends the selection) of `field` by one grapheme,
    /// line start/end. Shared by every in-app text field.
    pub(crate) fn move_text_field_caret(
        &mut self,
        field: ActiveTextField,
        key: &str,
        extend: bool,
    ) {
        let (text, selection) = self.text_field_ref(field);
        let next = opentaskbar_ui::text_input::moved_selection(text, selection, key, extend);
        self.set_text_field_selection(field, next);
    }

    /// Editing keys for the brush picker HEX field: caret/selection movement,
    /// clipboard shortcuts and grapheme-safe edits through the shared text
    /// primitives. Returns whether the key was consumed; the caller re-parses
    /// the buffer because this field is not part of [`ActiveTextField`].
    pub(crate) fn handle_brush_hex_key_down(
        &mut self,
        event: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        use opentaskbar_ui::text_input as edit;
        let keystroke = &event.keystroke;
        let key = keystroke.key.as_str();
        let mut buffer = self.brush_hex.clone();
        let mut selection = edit::clamp_selection(&buffer, self.brush_hex_selection.clone());
        if keystroke.modifiers.control {
            match key {
                "a" => selection = 0..buffer.encode_utf16().count(),
                "c" => {
                    let range = edit::byte_range_for_utf16(&buffer, selection.clone());
                    if !range.is_empty() {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                            buffer[range].to_owned(),
                        ));
                    }
                }
                "x" => {
                    let range = edit::byte_range_for_utf16(&buffer, selection.clone());
                    if !range.is_empty() {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                            buffer[range.clone()].to_owned(),
                        ));
                        edit::replace_selection(&mut buffer, &mut selection, "");
                    }
                }
                "v" => {
                    if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                        edit::replace_selection(&mut buffer, &mut selection, &text);
                    }
                }
                _ => return false,
            }
        } else if matches!(key, "left" | "right" | "home" | "end") {
            selection = edit::moved_selection(&buffer, selection, key, keystroke.modifiers.shift);
        } else if !edit::apply_keystroke_at(&mut buffer, &mut selection, keystroke, false) {
            return false;
        }
        let changed = buffer != self.brush_hex;
        self.brush_hex = buffer;
        self.brush_hex_selection = selection;
        if changed && let Some(color) = opentaskbar_design::tokens::Rgba::from_hex(&self.brush_hex)
        {
            self.apply_typed_brush_hex(color, cx);
            return true;
        }
        cx.notify();
        true
    }

    /// Shared keyboard handling for every in-app text field: clipboard
    /// shortcuts, caret movement and grapheme-safe deletion.
    pub(crate) fn handle_text_field_key_down(
        &mut self,
        field: ActiveTextField,
        event: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        use opentaskbar_ui::text_input as edit;
        let keystroke = &event.keystroke;
        let key = keystroke.key.as_str();
        if keystroke.modifiers.control {
            match key {
                "a" => {
                    self.select_all_text_field(field);
                    cx.notify();
                    return true;
                }
                "c" => {
                    self.copy_text_field(field, false, cx);
                    return true;
                }
                "x" => {
                    self.copy_text_field(field, true, cx);
                    return true;
                }
                "v" => {
                    if let Some(pasted) = cx.read_from_clipboard().and_then(|item| item.text()) {
                        let (_, selection) = self.text_field_ref(field);
                        self.replace_text_field_range(field, selection, &pasted);
                        cx.notify();
                    }
                    return true;
                }
                _ => {}
            }
        }
        if matches!(key, "left" | "right" | "home" | "end") {
            self.move_text_field_caret(field, key, keystroke.modifiers.shift);
            cx.notify();
            return true;
        }
        let forward = match key {
            "backspace" => false,
            "delete" => true,
            _ => return false,
        };
        let range = {
            let (text, selection) = self.text_field_ref(field);
            let start = edit::byte_index_for_utf16(text, selection.start);
            let end = edit::byte_index_for_utf16(text, selection.end).max(start);
            let bytes = if start != end {
                start..end
            } else if forward {
                start..edit::next_grapheme_boundary(text, start)
            } else {
                edit::prev_grapheme_boundary(text, start)..start
            };
            let from = edit::utf16_index_for_byte(text, bytes.start);
            let to = edit::utf16_index_for_byte(text, bytes.end);
            from..to
        };
        if range.start != range.end {
            self.replace_text_field_range(field, range, "");
        }
        cx.notify();
        true
    }

    pub(crate) fn byte_index_for_utf16(text: &str, offset: usize) -> usize {
        opentaskbar_ui::text_input::byte_index_for_utf16(text, offset)
    }

    /// Which range an IME composition update replaces: the platform passes
    /// `None` for composition updates, meaning "the currently marked text";
    /// fall back to the selection only when nothing is marked.
    pub(crate) fn ime_replacement_range(
        passed: Option<Range<usize>>,
        marked: Option<Range<usize>>,
        selection: Range<usize>,
    ) -> Range<usize> {
        passed.or(marked).unwrap_or(selection)
    }

    /// The marked range after a composition update inserts `clean_len`
    /// UTF-16 units at `target`: exactly the inserted text when the edit
    /// landed as expected, or `None` when the buffer rejected it (stepper
    /// validation), so a stale range can never replace unrelated text.
    pub(crate) fn ime_marked_after(
        before_len: usize,
        target: &Range<usize>,
        clean_len: usize,
        after_len: usize,
    ) -> Option<Range<usize>> {
        (after_len == before_len - (target.end - target.start) + clean_len)
            .then(|| target.start..target.start + clean_len)
    }

    pub(crate) fn clear_search(&mut self) {
        self.search_text.clear();
        self.search_selection = 0..0;
        self.search_selected_index = 0;
        self.search_results_scroll
            .set_offset(gpui::point(px(0.0), px(0.0)));
        if self.search_transition.active {
            let reduced = self.settings_motion_reduced();
            self.search_transition
                .set_active(false, std::time::Instant::now(), reduced);
        }
    }

    /// True while a modal, popover, widget drawer, or hotkey capture owns keyboard input.
    pub(crate) fn has_blocking_search_overlay(&self) -> bool {
        self.recording_hotkey.is_some()
            || self.open_dropdown.is_some()
            || self.brush_picker_open
            || self.theme_studio_open
            || self.email_consent_open
            || self.widget_panel.is_some()
            || self.close_confirm_pending
    }

    /// True when any editable text field other than the main Settings search holds focus.
    ///
    /// PlainUI text inputs own their focus handle, so they are queried through
    /// the cached entities instead of the view's own handle maps.
    pub(crate) fn has_other_text_input_focused(&self, window: &Window, cx: &App) -> bool {
        self.plain_inputs
            .borrow()
            .values()
            .any(|input| input.entity.read(cx).focus_handle(cx).is_focused(window))
            || (self.stepper_edit.is_some() && self.stepper_edit_focus.is_focused(window))
            || self.custom_theme_name_focus.is_focused(window)
            || self.plausible_site_id_focus.is_focused(window)
            || self.stock_market_secret_focus.is_focused(window)
            || self.github_activity_secret_focus.is_focused(window)
            || self.brush_hex_focus.is_focused(window)
            || self.font_picker_focus.is_focused(window)
            || self.country_picker_focus.is_focused(window)
            || self.city_picker_focus.is_focused(window)
            || self.place_picker_focus.is_focused(window)
            || self.prayer_country_picker_focus.is_focused(window)
            || self.prayer_city_picker_focus.is_focused(window)
            || self
                .widget_input_focus
                .values()
                .any(|handle| handle.is_focused(window))
            || self
                .analytics_secret_focus
                .values()
                .any(|handle| handle.is_focused(window))
            || self
                .social_id_focus
                .values()
                .any(|handle| handle.is_focused(window))
            || self
                .social_secret_focus
                .values()
                .any(|handle| handle.is_focused(window))
    }

    /// True when a settings slider holds keyboard focus.
    pub(crate) fn is_slider_focused(&self, window: &Window) -> bool {
        self.switch_focus.borrow().iter().any(|(id, handle)| {
            matches!(id, gpui::ElementId::Name(name) if name.ends_with("-slider"))
                && handle.is_focused(window)
        })
    }

    /// True when typing a printable character anywhere in the settings window should
    /// start (or continue) the centered settings search without stealing keys from
    /// another text field, slider, dropdown, hotkey recorder, or modal dialog.
    pub(crate) fn can_start_type_to_search(&self, window: &Window, cx: &App) -> bool {
        !self.has_blocking_search_overlay()
            && !self.search_focus.is_focused(window)
            && !self.has_other_text_input_focused(window, cx)
            && !self.is_slider_focused(window)
    }

    /// Opens the centered search overlay and focuses the search input without altering
    /// any existing query text.
    pub(crate) fn activate_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.has_blocking_search_overlay() {
            return;
        }
        if !self.search_transition.active
            && self.search_return_focus.is_none()
            && let Some(focused) = window.focused(cx)
            && !self.search_focus.is_focused(window)
        {
            self.search_return_focus = Some(focused);
        }
        let reduced = self.settings_motion_reduced();
        self.search_transition
            .set_active(true, std::time::Instant::now(), reduced);
        self.search_focus.focus(window, cx);
        cx.notify();
    }

    /// Starts centered search with `text` (or appends `text` if centered search is
    /// already active while focus moved onto a result row).
    pub(crate) fn start_search_with_text(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.has_blocking_search_overlay() {
            return;
        }
        let already_active = self.search_transition.active;
        self.activate_search(window, cx);
        if already_active {
            let end = self.search_text.encode_utf16().count();
            self.replace_text_field_range(ActiveTextField::Search, end..end, text);
        } else {
            let end = self.search_text.encode_utf16().count();
            self.replace_text_field_range(ActiveTextField::Search, 0..end, text);
        }
        cx.notify();
    }

    /// Clears the query, animates the search field back to its rest position, and
    /// restores focus so the user returns cleanly to the previous page.
    pub(crate) fn dismiss_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_search();
        self.highlight_row = None;
        self.scroll_anchor = None;
        if let Some(previous) = self.search_return_focus.take() {
            previous.focus(window, cx);
        } else {
            self.focus.focus(window, cx);
        }
        cx.notify();
    }

    /// Live search matches for the current query, reusing the shared catalog and matcher.
    pub(crate) fn current_search_matches(&self) -> Vec<SettingsSearchEntry> {
        let query = self.search_text.trim();
        if query.is_empty() {
            return Vec::new();
        }
        let catalog = self.search_catalog();
        let results = if self.page == SettingsPage::Widgets && !self.search_transition.active {
            settings_search::search_widgets(&catalog, query)
        } else {
            settings_search::search(&catalog, query)
        };
        results.into_iter().cloned().collect()
    }

    /// Moves the keyboard selection in the centered search results list by `delta`.
    pub(crate) fn move_search_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let count = self.current_search_matches().len();
        if count == 0 {
            self.search_selected_index = 0;
            return;
        }
        let next = (self.search_selected_index as isize + delta)
            .clamp(0, count.saturating_sub(1) as isize) as usize;
        self.search_selected_index = next;
        let viewport_h = f32::from(self.search_results_scroll.bounds().size.height);
        if viewport_h > 0.0 {
            const HEADER_H: f32 = 34.0;
            const ROW_STRIDE: f32 = 70.0;
            const ROW_H: f32 = 62.0;
            let row_top = HEADER_H + (next as f32) * ROW_STRIDE;
            let row_bottom = row_top + ROW_H;
            let current = -f32::from(self.search_results_scroll.offset().y);
            let max_offset = f32::from(self.search_results_scroll.max_offset().y).max(0.0);
            if row_top < current {
                let offset = (row_top - 8.0).clamp(0.0, max_offset);
                self.search_results_scroll
                    .set_offset(gpui::point(px(0.0), px(-offset)));
            } else if row_bottom > current + viewport_h {
                let offset = (row_bottom - viewport_h + 8.0).clamp(0.0, max_offset);
                self.search_results_scroll
                    .set_offset(gpui::point(px(0.0), px(-offset)));
            }
        }
        cx.notify();
    }

    /// Opens the currently selected search result (or the first result) on Enter.
    pub(crate) fn open_selected_search_result(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let results = self.current_search_matches();
        if results.is_empty() {
            return false;
        }
        let idx = self.search_selected_index.min(results.len() - 1);
        if let Some(entry) = results.into_iter().nth(idx) {
            self.open_search_result(entry, cx);
            self.focus.focus(window, cx);
            return true;
        }
        false
    }

    /// The single setting-row entry point for every Settings page and widget card.
    ///
    /// `id` is the stable id shared with the search catalog: with `Some(id)` the row is a
    /// search target (element id + scroll anchor, accent highlight while it is the active
    /// target); `None` renders a plain row. `description` is always the caller's explicit
    /// choice, `Some` wins as given, and only `None` together with `Some(id)` resolves the
    /// catalog description for that id ([`setting_description_key`]) here, the single place
    /// that knows this policy. The retired plain / described / targeted wrappers differed
    /// only in these two arguments, so each migrated call site keeps its exact previous
    /// description and highlight behavior.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn setting_row(
        &self,
        id: Option<&'static str>,
        t: &UiTheme,
        icon: Option<&'static str>,
        title: impl Into<SharedString>,
        description: Option<SharedString>,
        control: impl IntoElement,
        layout: SettingRowLayout,
    ) -> AnyElement {
        let icon = icon.map(|glyph| {
            crate::components::icon_glyph(glyph, crate::components::SETTING_ICON_GLYPH, t.accent)
                .into_any_element()
        });
        self.setting_row_with_icon(id, t, icon, None, title, description, control, layout)
    }

    /// Same as [`Self::setting_row`], placing a custom vector/element icon inside the
    /// accent icon slot with an optional hover tooltip `(element_id, label)`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn setting_row_with_icon(
        &self,
        id: Option<&'static str>,
        t: &UiTheme,
        icon: impl Into<Option<AnyElement>>,
        icon_tooltip: Option<(SharedString, String)>,
        title: impl Into<SharedString>,
        description: Option<SharedString>,
        control: impl IntoElement,
        layout: SettingRowLayout,
    ) -> AnyElement {
        let description = match description {
            Some(description) => Some(description),
            None => id.and_then(setting_description_key).map(|key| {
                let query = opentaskbar_core::i18n::StrTranslationExt::cow(key);
                match loc::t(query) {
                    std::borrow::Cow::Borrowed(s) => SharedString::new_static(s),
                    std::borrow::Cow::Owned(s) => SharedString::from(s),
                }
            }),
        };
        let highlighted = id.is_some_and(|id| self.highlight_row.as_deref() == Some(id));
        let anchor = if highlighted {
            self.scroll_anchor.clone()
        } else {
            None
        };
        crate::components::build_setting_row_with_icon(
            t,
            id.map(SharedString::from),
            anchor,
            highlighted,
            icon.into(),
            icon_tooltip,
            title,
            description,
            control,
            layout,
        )
    }
}

impl SettingsView {
    /// Resolved once per render; `AppTheme::System` reads the registry, so widget preview cards
    /// must reuse this value instead of re-reading it for every card.
    pub(crate) fn resolve_is_dark(&self) -> bool {
        match self.settings.theme {
            AppTheme::Dark => true,
            AppTheme::Light => false,
            AppTheme::System | AppTheme::Unknown => self.system_is_dark,
        }
    }

    /// Restores keyboard focus to the control that opened an overlay, falling back
    /// to the Settings root when no prior handle was captured.
    pub(crate) fn restore_overlay_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(previous) = self.overlay_return_focus.take() {
            previous.focus(window, cx);
        } else {
            self.focus.focus(window, cx);
        }
    }

    fn dismiss_brush_picker_state(&mut self) {
        if self.brush_picker_open {
            // Close cancels: put the brush back the way it was when the card
            // opened, so the live PlainUI picker never leaks a half-made edit.
            if let Some((hsv, alpha, stops, selected)) = self.brush_snapshot.take() {
                self.brush_hsv = hsv;
                self.brush_alpha = alpha;
                self.brush_stops = stops;
                self.brush_selected_stop = selected;
                self.brush_hex = hsv.to_rgba(alpha).hex();
            }
            // The snapshot does not carry the mode or the angle; re-reading the
            // authoritative token restores both on cancel (and reflects the
            // saved value after Apply). Non-token targets have no gradient
            // editor, so their mode/angle never change while the card is open.
            if self.brush_picker_target == BrushPickerTarget::ThemeToken {
                let value = ThemeManager::resolve(&self.token_name);
                self.load_brush_token(value.as_ref());
            }
            self.brush_picker_open = false;
            self.brush_modal_offset = (0.0, 0.0);
            self.brush_drag_origin = None;
        }
    }

    pub(crate) fn close_brush_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.brush_picker_open {
            self.dismiss_brush_picker_state();
            self.restore_overlay_focus(window, cx);
            cx.notify();
        }
    }

    pub(crate) fn sync_widget_editor_inputs(
        &mut self,
        editor: WidgetEditor,
        cx: &mut Context<Self>,
    ) {
        match &editor {
            WidgetEditor::Widget(id) if id == "weather" => self.sync_weather_picker(cx),
            WidgetEditor::Widget(id) if id == "prayer" => self.ensure_prayer_cities_loaded(cx),
            _ => {}
        }
    }

    pub(crate) fn check_holidays(&mut self, manual: bool, cx: &mut Context<Self>) {
        use widgets::telemetry::holidays;
        if self.isolated_preview || self.holiday_busy {
            return;
        }
        self.holiday_busy = true;
        let request = manual.then(|| holidays::resolve(self.settings.calendar.region));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let reports = cx
                .background_executor()
                .spawn(async move { holidays::reports(request) })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.holiday_reports = reports;
                view.holiday_busy = false;
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn open_widget_editor(&mut self, editor: WidgetEditor, cx: &mut Context<Self>) {
        self.finish_stepper_edit(cx);
        self.open_dropdown = None;
        if self.brush_picker_open && self.brush_picker_target == BrushPickerTarget::WidgetGlass {
            self.dismiss_brush_picker_state();
        }
        match &editor {
            WidgetEditor::Widget(id) if id == "weather" => self.ensure_weather_cities_loaded(cx),
            WidgetEditor::Widget(id) if id == "prayer" => self.ensure_prayer_cities_loaded(cx),
            WidgetEditor::Widget(id) if id == "clock" => self.check_holidays(false, cx),
            _ => {}
        }
        self.widget_panel = Some(WidgetPanel {
            editor,
            baseline: self.settings.clone(),
            scroll: ScrollHandle::new(),
        });
        cx.notify();
    }

    pub(crate) fn finish_widget_editor(
        &mut self,
        apply: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if apply && !self.commit_stepper_edit(cx) {
            return;
        }
        let Some(panel) = self.widget_panel.take() else {
            return;
        };
        if self.brush_picker_open && self.brush_picker_target == BrushPickerTarget::WidgetGlass {
            self.dismiss_brush_picker_state();
        }
        self.open_dropdown = None;
        if !apply {
            self.cancel_stepper_edit(cx);
            self.settings = panel.baseline;
            self.sync_widget_editor_inputs(panel.editor, cx);
            self.widget_runtime.tick_timers(&self.settings);
        }
        self.restore_overlay_focus(window, cx);
        cx.notify();
    }

    /// Marks the in-memory edits dirty without writing anything. Explicit-save
    /// model: edits reach disk only through the footer Save button (or an
    /// explicit immediate action), never on a debounce timer.
    pub(crate) fn auto_save(&mut self, cx: &mut Context<Self>) {
        self.clear_saved_confirmation();
        self.widget_runtime.tick_timers(&self.settings);
        cx.notify();
    }

    /// Hides the "Saved" footer confirmation and cancels its expiry timer.
    /// Called on the next edit, so the confirmation never outlives the state
    /// it describes.
    fn clear_saved_confirmation(&mut self) {
        self.saved_confirmation = false;
        self.saved_confirmation_generation = self.saved_confirmation_generation.wrapping_add(1);
        self.saved_confirmation_task = None;
    }

    /// Shows the "Saved" footer confirmation for a few seconds. The generation
    /// guard keeps a stale timer from hiding a newer confirmation.
    fn show_saved_confirmation(&mut self, cx: &mut Context<Self>) {
        self.saved_confirmation_generation = self.saved_confirmation_generation.wrapping_add(1);
        let generation = self.saved_confirmation_generation;
        self.saved_confirmation = true;
        self.saved_confirmation_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(2500))
                .await;
            let _ = this.update(cx, |view, cx| {
                if view.saved_confirmation_generation == generation {
                    view.saved_confirmation = false;
                    view.saved_confirmation_task = None;
                    cx.notify();
                }
            });
        }));
    }

    /// Applies one stepper press immediately and starts an accelerated repeat while
    /// the button stays held. The repeat task is generation-guarded and cancelled by
    /// [`Self::end_stepper_repeat`]; the accumulated value is marked dirty once on
    /// release instead of on every repeat tick.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn begin_stepper_repeat(
        &mut self,
        min: i32,
        max: i32,
        base_step: i32,
        kind: crate::components::StepKind,
        direction: i32,
        read: std::rc::Rc<StepperRead>,
        write: std::rc::Rc<StepperWrite>,
        cx: &mut Context<Self>,
    ) {
        if self.stepper_edit.is_some() && !self.commit_stepper_edit(cx) {
            return;
        }
        let delta = crate::components::step_amount(base_step, kind) * direction.signum();
        // Replacing the generation cancels any prior hold; dropping the task stops its timer.
        self.stepper_repeat_generation = self.stepper_repeat_generation.wrapping_add(1);
        self.stepper_repeat_task = None;
        let generation = self.stepper_repeat_generation;
        let current = read(&self.settings);
        let next = current.saturating_add(delta).clamp(min, max);
        if next != current {
            write(&mut self.settings, next);
            self.stepper_repeat_dirty = true;
            cx.notify();
        }
        if next != current {
            self.stepper_repeat_task = Some(cx.spawn(async move |this, cx| {
                let mut tick = 0usize;
                loop {
                    cx.background_executor()
                        .timer(crate::components::repeat_delay(tick))
                        .await;
                    tick = tick.saturating_add(1);
                    let keep_going = this
                        .update(cx, |view, cx| {
                            // Keep looping only while the generation guard is current and the value
                            // still changes (stops immediately at a bound).

                            if view.stepper_repeat_generation != generation {
                                return false;
                            }
                            let current = read(&view.settings);
                            let next = current.saturating_add(delta).clamp(min, max);
                            if next == current {
                                return false;
                            }
                            write(&mut view.settings, next);
                            view.stepper_repeat_dirty = true;
                            cx.notify();
                            true
                        })
                        .unwrap_or(false);
                    if !keep_going {
                        break;
                    }
                }
            }));
        }
    }

    /// Stops a press-and-hold repeat and marks the accumulated edits dirty.
    pub(crate) fn end_stepper_repeat(&mut self, cx: &mut Context<Self>) {
        self.stepper_repeat_generation = self.stepper_repeat_generation.wrapping_add(1);
        self.stepper_repeat_task = None;
        if self.stepper_repeat_dirty {
            self.stepper_repeat_dirty = false;
            self.auto_save(cx);
        }
    }

    /// Edit path for the dock sizing sliders. Under the explicit-save model a
    /// drag only drives the in-Settings preview; the dock picks the value up
    /// from disk after the user presses Save.
    pub(crate) fn live_save(&mut self, cx: &mut Context<Self>) {
        self.auto_save(cx);
    }

    /// Full flush: persists every pending edit. Only the footer Save button may
    /// use this; every other edit path stages the change in `self.settings`.
    pub(crate) fn save_immediately(&mut self, cx: &mut Context<Self>) {
        self.save_settings(cx);
    }

    /// Applies the saved `UriProtocolEnabled` preference to the HKCU
    /// registration (unpackaged only; packaged installs are gated by the
    /// preference itself). Called only when a save actually changed the
    /// preference, so ordinary saves never touch the registry.
    fn sync_uri_registration_to_saved(&mut self) {
        if opentaskbar_platform::app_identity::is_packaged() {
            self.uri_protocol_status.clear();
            return;
        }
        let enabled = self.saved_settings.uri_protocol_enabled();
        let result = if enabled {
            opentaskbar_platform::uri_protocol::register()
        } else {
            opentaskbar_platform::uri_protocol::unregister()
        };
        self.uri_protocol_registered = opentaskbar_platform::uri_protocol::is_registered();
        self.uri_protocol_status = match result {
            Ok(()) => loc::t(if enabled {
                "UriProtocolRegistered"
            } else {
                "UriProtocolUnregistered"
            })
            .to_owned(),
            Err(err_key) => loc::t(err_key).to_owned(),
        };
    }

    /// Requests closing the Settings window (caption X or native Alt+F4 /
    /// WM_CLOSE). Returns `true` when there is nothing unsaved and the caller
    /// may close immediately. With unsaved edits the close is vetoed instead:
    /// a native confirmation runs off the GPUI thread, No (the default
    /// button) keeps the window open, and Yes discards the pending edits and
    /// removes the window. The footer Cancel button stays in-window and does
    /// not go through this confirmation.
    pub(crate) fn request_window_close(
        &mut self,
        handle: gpui::AnyWindowHandle,
        hwnd: isize,
        cx: &mut Context<Self>,
    ) -> bool {
        self.cancel_hotkey_recording(hwnd, cx);
        if self.isolated_preview {
            self.discard_pending_changes(cx);
            return true;
        }
        if self.settings == self.saved_settings {
            self.discard_pending_changes(cx);
            return true;
        }
        if self.close_confirm_pending {
            return false;
        }
        self.close_confirm_pending = true;
        let title = loc::t(loc::Key::SettingsCloseConfirmTitle);
        let message = loc::t(loc::Key::SettingsCloseConfirmMessage);
        cx.spawn(async move |this, cx| {
            let confirmed = cx
                .background_executor()
                .spawn(async move { prompt::confirm_replace(title, message) })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.close_confirm_pending = false;
                if confirmed {
                    view.discard_pending_changes(cx);
                }
                cx.notify();
            });
            if confirmed {
                let _ = handle.update(cx, |_, window, _| window.remove_window());
            }
        })
        .detach();
        false
    }

    /// Discards every unsaved edit: restores the saved baseline, clears the
    /// dirty flag and stops any held stepper repeat. Writes nothing. Used by
    /// the footer Cancel button (in-window revert, no confirmation) and by
    /// the confirmed window-close path (`request_window_close`).
    pub(crate) fn discard_pending_changes(&mut self, cx: &mut Context<Self>) {
        self.stepper_repeat_generation = self.stepper_repeat_generation.wrapping_add(1);
        self.stepper_repeat_task = None;
        self.stepper_repeat_dirty = false;
        self.stepper_edit = None;
        self.clear_saved_confirmation();
        // The studio session is part of the discarded draft; drop it without
        // restoring, since `settings` is replaced by the saved baseline below.
        self.end_theme_studio_session(false);
        self.theme_studio_open = false;
        // Credential edits are staged in the text buffers until Save; discarding
        // them must not touch the DPAPI store.
        self.discard_secret_drafts();
        self.font_downloads.cancel();
        // A stale save-error banner must not survive Cancel. The unreadable
        // banner is the exception: it routes through `save_error` too, but
        // saving stays blocked for the session, so it stays until Start clean.
        if self.settings_unreadable.is_none() {
            self.save_error = None;
        }
        if self.settings != self.saved_settings {
            self.settings = self.saved_settings.clone();
            self.apply_reloaded_settings();
        }
        // The URI toggle only stages a pending preference (the registry is
        // synced at Save), so discard just drops its pending status text.
        self.uri_protocol_status.clear();
        self.uri_protocol_registered = opentaskbar_platform::uri_protocol::is_registered();
        cx.notify();
    }

    fn effective_settings_path(&self) -> std::path::PathBuf {
        #[cfg(test)]
        if let Some(path) = &self.test_settings_path {
            return path.clone();
        }
        settings::settings_path()
    }

    pub(crate) fn settings_for_export(&self) -> DockSettings {
        if self.isolated_preview {
            return self.settings.clone();
        }
        settings_for_save(
            &self.effective_settings_path(),
            &self.saved_settings,
            &self.settings,
            SaveMode::Merge,
            &self.display_monitors,
        )
        .unwrap_or_else(|_| self.settings.clone())
    }

    pub(crate) fn save_settings(&mut self, cx: &mut Context<Self>) {
        if self.isolated_preview {
            self.save_error = Some(loc::t(loc::Key::WidgetPreviewSampleData).to_owned());
            cx.notify();
            return;
        }
        if let Some(reason) = self.settings_unreadable {
            // The session runs on defaults; writing them would erase the recoverable
            // file. Surface the reason and keep blocking until "Start clean".
            self.save_error = Some(loc::t(
                loc::Key::SettingsFileUnreadableReason.arg(reason.kind()),
            ));
            cx.notify();
            return;
        }
        // Credential edits are staged by the widget rows and only reach the
        // DPAPI store here, as part of the explicit Save.
        let Ok(secrets) = self.commit_staged_secrets() else {
            cx.notify();
            return;
        };
        let result = write_settings_change(
            &self.effective_settings_path(),
            &self.saved_settings,
            &self.settings,
            SaveMode::Merge,
            &self.display_monitors,
        );
        let saved = match result {
            Ok(saved) => saved,
            Err(err) => {
                self.rollback_staged_secrets(&secrets);
                self.report_save_error(err, cx);
                return;
            }
        };
        self.finish_staged_secrets(&secrets);
        self.finish_save(saved, false, cx);
    }

    /// Applies credential edits staged by the widget rows to the DPAPI store.
    /// Returns the encrypted blobs that were replaced so a failed settings write
    /// can put them back. Only the explicit Save path calls this.
    fn commit_staged_secrets(&mut self) -> Result<StagedSecrets, ()> {
        let mut staged = StagedSecrets::default();
        let stock_pending = self.settings.stock_market_credential_revision()
            != self.saved_settings.stock_market_credential_revision();
        let github_pending = self.settings.github_activity_credential_revision()
            != self.saved_settings.github_activity_credential_revision();
        // Validate every staged value before the first write so a bad one can
        // never leave the other credential already committed.
        let stock_value = self.stock_market_secret_buffer.trim().to_owned();
        if stock_pending && stock_value.len() > 4096 {
            self.stock_market_key_status =
                Some(loc::t(loc::Key::StockMarketApiKeyTooLong).to_owned());
            return Err(());
        }
        let github_value = self.github_activity_secret_buffer.trim().to_owned();
        if github_pending
            && (github_value.len() > 4096 || github_value.chars().any(char::is_control))
        {
            self.github_activity_key_status =
                Some(loc::t(loc::Key::GitHubActivityTokenTooLong).to_owned());
            return Err(());
        }
        if stock_pending {
            let value = (!stock_value.is_empty()).then_some(stock_value.as_str());
            if replace_secret(
                widgets::telemetry::STOCK_MARKET_API_KEY_SECRET,
                value,
                &mut staged.rollbacks,
            )
            .is_err()
            {
                self.rollback_staged_secrets(&staged);
                self.stock_market_key_status =
                    Some(loc::t(loc::Key::ErrorAiUsageApiKey).to_owned());
                return Err(());
            }
            staged.stock_market = true;
        }
        if github_pending {
            let result = if github_value.is_empty() {
                replace_secret(
                    widgets::telemetry::GITHUB_ACTIVITY_TOKEN_SECRET,
                    None,
                    &mut staged.rollbacks,
                )
                .and_then(|()| {
                    replace_secret(
                        widgets::telemetry::LEGACY_GITHUB_ACTIVITY_TOKEN_SECRET,
                        None,
                        &mut staged.rollbacks,
                    )
                })
            } else {
                replace_secret(
                    widgets::telemetry::GITHUB_ACTIVITY_TOKEN_SECRET,
                    Some(&github_value),
                    &mut staged.rollbacks,
                )
            };
            if result.is_err() {
                self.rollback_staged_secrets(&staged);
                self.github_activity_key_status =
                    Some(loc::t(loc::Key::ErrorAiUsageApiKey).to_owned());
                return Err(());
            }
            staged.github_activity = true;
        }
        Ok(staged)
    }

    /// Puts the encrypted blobs replaced by a failed save back. A restore
    /// failure is logged and shown on the owning row, because the credential
    /// may now be missing.
    fn rollback_staged_secrets(&mut self, staged: &StagedSecrets) {
        for change in staged.rollbacks.iter().rev() {
            let Err(error) = restore_secret_blob(change.key, change.previous.as_deref()) else {
                continue;
            };
            opentaskbar_core::log::error(format!("Restoring a credential failed: {error}"));
            if change.key == widgets::telemetry::STOCK_MARKET_API_KEY_SECRET {
                self.stock_market_key_status =
                    Some(loc::t(loc::Key::ErrorAiUsageApiKey).to_owned());
            } else {
                self.github_activity_key_status =
                    Some(loc::t(loc::Key::ErrorAiUsageApiKey).to_owned());
            }
        }
    }

    /// Clears the inputs of the credential edits that were just saved.
    fn finish_staged_secrets(&mut self, staged: &StagedSecrets) {
        if staged.stock_market {
            self.stock_market_secret_buffer.clear();
            self.stock_market_secret_selection = 0..0;
            self.stock_market_key_status = None;
        }
        if staged.github_activity {
            self.github_activity_secret_buffer.clear();
            self.github_activity_secret_selection = 0..0;
            self.github_activity_key_status = None;
        }
    }

    /// Drops staged credential input without touching the DPAPI store.
    pub(crate) fn discard_secret_drafts(&mut self) {
        self.stock_market_secret_buffer.clear();
        self.stock_market_secret_selection = 0..0;
        self.stock_market_key_status = None;
        self.github_activity_secret_buffer.clear();
        self.github_activity_secret_selection = 0..0;
        self.github_activity_key_status = None;
    }

    pub(crate) fn replace_settings(
        &mut self,
        replacement: DockSettings,
        cx: &mut Context<Self>,
    ) -> bool {
        self.replace_settings_inner(replacement, false, cx)
    }

    /// Reset all defaults: keeps a backup of the superseded file under the write
    /// lock before every preference, profile, pin and unknown key is replaced.
    pub(crate) fn reset_settings(&mut self, cx: &mut Context<Self>) -> bool {
        self.replace_settings_inner(DockSettings::default(), true, cx)
    }

    fn replace_settings_inner(
        &mut self,
        replacement: DockSettings,
        backup: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.isolated_preview {
            self.save_error = Some(loc::t(loc::Key::WidgetPreviewSampleData).to_owned());
            cx.notify();
            return false;
        }
        if let Some(reason) = self.settings_unreadable {
            self.save_error = Some(loc::t(
                loc::Key::SettingsFileUnreadableReason.arg(reason.kind()),
            ));
            cx.notify();
            return false;
        }
        match write_settings_change_with_backup(
            &self.effective_settings_path(),
            &self.saved_settings,
            &replacement,
            SaveMode::Replace,
            &self.display_monitors,
            backup,
        ) {
            Ok(saved) => {
                // A wholesale replacement supersedes any staged credential edit.
                self.discard_secret_drafts();
                self.finish_save(saved, true, cx);
                true
            }
            Err(err) => {
                self.report_save_error(err, cx);
                false
            }
        }
    }

    /// Explicit user decision to discard a rejected settings file. The original is
    /// copied to a timestamped backup first, then the in-memory defaults replace it
    /// and normal saving resumes.
    pub(crate) fn overwrite_rejected_settings(&mut self, cx: &mut Context<Self>) {
        if self.isolated_preview {
            self.save_error = Some(loc::t(loc::Key::WidgetPreviewSampleData).to_owned());
            cx.notify();
            return;
        }
        let path = self.effective_settings_path();
        match settings::overwrite_rejected_settings(&path, &self.settings) {
            Ok(()) => {
                self.settings_unreadable = None;
                self.save_error = None;
                self.discard_secret_drafts();
                let uri_enabled_changed = self.saved_settings.uri_protocol_enabled()
                    != self.settings.uri_protocol_enabled();
                self.saved_settings = self.settings.clone();
                self.show_saved_confirmation(cx);
                if uri_enabled_changed {
                    self.sync_uri_registration_to_saved();
                }
                notify_docks_reload();
                cx.notify();
            }
            Err(err) => self.report_save_error(err, cx),
        }
    }

    pub(crate) fn report_save_error(&mut self, err: std::io::Error, cx: &mut Context<Self>) {
        opentaskbar_core::log::error(format!("Settings save failed: {err}"));
        self.save_error = Some(err.to_string());
        cx.notify();
    }

    fn finish_save(&mut self, saved: DockSettings, replaced: bool, cx: &mut Context<Self>) {
        let weather_changed = self.settings.weather_city != saved.weather_city
            || self.settings.active_profile != saved.active_profile
            || self.settings.language != saved.language;
        let prayer_changed = self.settings.prayer_country != saved.prayer_country
            || self.settings.active_profile != saved.active_profile;
        let persisted_changed = self.saved_settings != saved;
        let settings_changed = self.settings != saved;
        let uri_enabled_changed =
            self.saved_settings.uri_protocol_enabled() != saved.uri_protocol_enabled();
        self.saved_settings = saved.clone();
        self.settings = saved;
        if replaced || settings_changed {
            self.apply_reloaded_settings();
        } else {
            self.widget_runtime.tick_timers(&self.settings);
        }
        if replaced || weather_changed {
            self.sync_weather_picker(cx);
        }
        if replaced || prayer_changed {
            self.ensure_prayer_cities_loaded(cx);
        }
        self.save_error = None;
        self.show_saved_confirmation(cx);
        if uri_enabled_changed {
            self.sync_uri_registration_to_saved();
        }
        if replaced || persisted_changed {
            notify_docks_reload();
        }
        cx.notify();
    }
}

/// Credential edits committed by one Save, together with the encrypted blobs
/// they replaced so a failed settings write can restore them.
#[derive(Default)]
struct StagedSecrets {
    rollbacks: Vec<SecretRollback>,
    stock_market: bool,
    github_activity: bool,
}

struct SecretRollback {
    key: &'static str,
    previous: Option<Vec<u8>>,
}

/// Writes (`Some`) or removes (`None`) one DPAPI secret, remembering the
/// previous encrypted blob for rollback.
fn replace_secret(
    key: &'static str,
    value: Option<&str>,
    rollbacks: &mut Vec<SecretRollback>,
) -> Result<(), ()> {
    let Some(path) = widgets::telemetry::secret_file_path(key) else {
        return Err(());
    };
    // A failed read must not look like "no previous credential": rollback
    // would then clear a credential that still exists.
    let previous = match std::fs::read(&path) {
        Ok(contents) => Some(contents),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            opentaskbar_core::log::error(format!(
                "Reading a stored credential before save failed: {error}"
            ));
            return Err(());
        }
    };
    let saved = match value {
        Some(value) => widgets::telemetry::save_dpapi_secret(key, value),
        None => widgets::telemetry::clear_dpapi_secret(key),
    };
    if !saved {
        return Err(());
    }
    rollbacks.push(SecretRollback { key, previous });
    Ok(())
}

fn restore_secret_blob(key: &str, previous: Option<&[u8]>) -> Result<(), String> {
    let Some(previous) = previous else {
        // Nothing to put back: only now remove the staged credential.
        return if widgets::telemetry::clear_dpapi_secret(key) {
            Ok(())
        } else {
            Err("the staged credential could not be removed".to_owned())
        };
    };
    let path = widgets::telemetry::secret_file_path(key)
        .ok_or_else(|| "the credential path is invalid".to_owned())?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    // Replace the staged blob with one rename so a failed write never leaves
    // both the staged credential and the previous one missing.
    let temporary = widgets::telemetry::guid_tmp_path(&path);
    let restored =
        std::fs::write(&temporary, previous).and_then(|()| std::fs::rename(&temporary, &path));
    if let Err(error) = restored {
        let _ = std::fs::remove_file(&temporary);
        return Err(error.to_string());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use settings::DockAppGroup;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    #[test]
    fn stepper_editor_accepts_integer_input_and_clamps_on_commit() {
        assert!(valid_stepper_buffer("", false));
        assert!(valid_stepper_buffer("-", true));
        assert!(valid_stepper_buffer("-2147483648", true));
        assert!(!valid_stepper_buffer("-1", false));
        assert!(!valid_stepper_buffer("1.5", false));
        assert!(!valid_stepper_buffer("--1", true));
        assert!(!valid_stepper_buffer("2147483648", false));
        assert_eq!(parse_stepper_value("25", 1, 10), Some(10));
        assert_eq!(parse_stepper_value("-5", 0, 10), Some(0));
        assert_eq!(parse_stepper_value("-", 0, 10), None);
        assert_eq!(parse_stepper_value("", 0, 10), None);
    }

    #[test]
    fn opening_settings_with_empty_weather_city_does_not_request_location() {
        assert_eq!(DockSettings::default().weather_city, "");

        // Enforce the consent boundary at the Settings entry point without invoking Windows
        // location services in a test. Only the explicit weather button owns the probe.
        let settings = include_str!("state.rs")
            .split("#[cfg(test)]")
            .next()
            .unwrap();
        for entry in [
            "detect_weather_location(",
            "auto_detect_location(",
            "geolocation_sample(",
        ] {
            assert!(!settings.contains(entry));
        }
        let weather = include_str!("../pages/weather.rs");
        assert_eq!(
            weather
                .matches("country_city::geolocation_sample()")
                .count(),
            1
        );
        assert_eq!(
            weather.matches("this.detect_weather_location(cx)").count(),
            1
        );
        assert!(weather.contains("btn-weather-detect-location"));
    }

    struct TestSettingsPath(PathBuf);

    impl TestSettingsPath {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            Self(
                std::env::temp_dir()
                    .join(format!(
                        "opentaskbar-settings-save-{}-{}",
                        std::process::id(),
                        NEXT.fetch_add(1, Ordering::Relaxed),
                    ))
                    .join("settings.json"),
            )
        }
    }

    impl Drop for TestSettingsPath {
        fn drop(&mut self) {
            if let Some(dir) = self.0.parent() {
                let _ = std::fs::remove_dir_all(dir);
            }
        }
    }

    #[test]
    fn monitor_migration_and_settings_save_preserve_each_others_changes() -> std::io::Result<()> {
        let temp = TestSettingsPath::new();
        let path = &temp.0;
        let monitor = win32::MonitorInfo {
            handle: 1,
            device_name: r"\\.\DISPLAY1".to_owned(),
            stable_id: Some("monitor-aabb".to_owned()),
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
            dpi_scale: 1.0,
            is_primary: true,
        };
        let monitors = [monitor];
        let mut legacy = DockSettings {
            target_display: Some(monitors[0].device_name.clone()),
            ..Default::default()
        };
        legacy
            .dynamic_island_widget_orders
            .insert(monitors[0].device_name.clone(), vec!["Clock".to_owned()]);
        settings::save_to(path, &legacy)?;
        let baseline = settings::try_load_from(path)?;
        let mut edited = baseline.clone();
        edited.theme = AppTheme::Dark;
        edited.dynamic_island_widget_orders.clear();

        // The Settings window edits a legacy snapshot while another window
        // migrates the file. Both operations must preserve the user's changes,
        // including removal of a setting whose key changed during migration.
        for concurrent in [false, true] {
            settings::save_to(path, &legacy)?;
            if concurrent {
                let start = std::sync::Barrier::new(2);
                std::thread::scope(|scope| -> std::io::Result<()> {
                    scope.spawn(|| {
                        start.wait();
                        opentaskbar_platform::monitors::migrate_saved_monitor_bindings(
                            path, &monitors,
                        );
                    });
                    start.wait();
                    write_settings_change(path, &baseline, &edited, SaveMode::Merge, &monitors)?;
                    Ok(())
                })?;
            } else {
                opentaskbar_platform::monitors::migrate_saved_monitor_bindings(path, &monitors);
                write_settings_change(path, &baseline, &edited, SaveMode::Merge, &monitors)?;
            }
            let saved = settings::try_load_from(path)?;
            assert_eq!(saved.theme, AppTheme::Dark);
            assert_eq!(saved.target_display.as_deref(), Some("monitor-aabb"));
            assert!(saved.dynamic_island_widget_orders.is_empty());
        }

        // An unreadable file must remain available for recovery.
        std::fs::write(path, b"{broken")?;
        opentaskbar_platform::monitors::migrate_saved_monitor_bindings(path, &monitors);
        assert_eq!(std::fs::read(path)?, b"{broken");
        Ok(())
    }

    #[test]
    fn explicit_save_preserves_dock_changes_written_after_edit() -> std::io::Result<()> {
        let temp = TestSettingsPath::new();
        let path = &temp.0;
        settings::save_to(path, &DockSettings::default())?;
        let baseline = settings::try_load_from(path)?;
        let mut edited = baseline.clone();
        edited.theme = AppTheme::Dark;
        edited.set_widget_enabled("Weather", true);
        edited
            .dynamic_island_placements
            .insert("Weather".to_owned(), "*".to_owned());

        let mut dock = baseline.clone();
        dock.user_pinned_apps.push("new-app.exe".to_owned());
        dock.app_groups.push(DockAppGroup {
            id: "tools".to_owned(),
            name: "Tools".to_owned(),
            executable_paths: vec!["editor.exe".to_owned(), "terminal.exe".to_owned()],
        });
        dock.set_widget_enabled("Clock", true);
        dock.focus_sessions = 6;
        dock.dynamic_island_placements
            .insert("Clock".to_owned(), "*".to_owned());
        settings::save_to(path, &dock)?;

        write_settings_change(path, &baseline, &edited, SaveMode::Merge, &[])?;
        let saved = settings::try_load_from(path)?;
        assert_eq!(saved.theme, AppTheme::Dark);
        assert_eq!(saved.user_pinned_apps, dock.user_pinned_apps);
        assert_eq!(saved.app_groups, dock.app_groups);
        assert!(saved.is_widget_enabled("Clock"));
        assert!(saved.is_widget_enabled("Weather"));
        assert_eq!(saved.focus_sessions, 6);
        assert_eq!(saved.dynamic_island_placements.len(), 2);
        assert!(saved.dynamic_island_placements.contains_key("Clock"));
        assert!(saved.dynamic_island_placements.contains_key("Weather"));
        Ok(())
    }

    #[test]
    fn restore_replaces_all_pin_fields_and_reset_clears_them() -> std::io::Result<()> {
        let temp = TestSettingsPath::new();
        let path = &temp.0;
        let previous = DockSettings {
            user_pinned_apps: vec!["old.exe".to_owned()],
            user_unpinned_apps: vec!["hidden-old.exe".to_owned()],
            user_pinned_background_apps: vec!["old-tray.exe".to_owned()],
            pin_order: Some(vec!["old.exe".to_owned()]),
            ..DockSettings::default()
        };
        settings::save_to(path, &previous)?;
        let restored = DockSettings {
            user_pinned_apps: vec!["restored.exe".to_owned()],
            user_unpinned_apps: vec!["hidden-restored.exe".to_owned()],
            user_pinned_background_apps: vec!["restored-tray.exe".to_owned()],
            pin_order: Some(vec!["restored.exe".to_owned()]),
            ..DockSettings::default()
        };
        write_settings_change(path, &previous, &restored, SaveMode::Replace, &[])?;
        let saved = settings::try_load_from(path)?;
        assert_eq!(saved.user_pinned_apps, restored.user_pinned_apps);
        assert_eq!(saved.user_unpinned_apps, restored.user_unpinned_apps);
        assert_eq!(
            saved.user_pinned_background_apps,
            restored.user_pinned_background_apps
        );
        assert_eq!(saved.pin_order, restored.pin_order);

        write_settings_change(
            path,
            &saved,
            &DockSettings::default(),
            SaveMode::Replace,
            &[],
        )?;
        let reset = settings::try_load_from(path)?;
        assert_eq!(reset.user_pinned_apps, [] as [std::string::String; 0]);
        assert_eq!(reset.user_unpinned_apps, [] as [std::string::String; 0]);
        assert_eq!(
            reset.user_pinned_background_apps,
            [] as [std::string::String; 0]
        );
        assert!(reset.pin_order.is_none());
        Ok(())
    }
}
