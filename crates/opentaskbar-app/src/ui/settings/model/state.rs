// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
// Legacy lint debt in this module; new code must satisfy the workspace lints.
#![allow(clippy::map_unwrap_or)]
use crate::ui::settings::pages::weather::weather_picker_selection;
use crate::ui::settings::*;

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
) -> std::io::Result<DockSettings> {
    settings_for_save_from_latest(settings::try_load_from(path), baseline, edited, mode, &[])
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
                crate::dock::migrate_monitor_bindings(snapshot, monitors);
            }
            settings::merge_edited_settings(&baseline, &edited, latest)
                .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(edited.clone()),
        Err(err) => Err(err),
    }
}

/// Baseline after an action-scoped save: the previous saved snapshot with only
/// the action's own diff (`pre_action` -> `edited`) applied. Pending edits made
/// before the action are not in the baseline, so they stay dirty against it and
/// Cancel can still revert them; the action's fields match the baseline because
/// they were just persisted.
fn scoped_saved_baseline(
    pre_action: &DockSettings,
    edited: &DockSettings,
    saved: &DockSettings,
    monitors: &[win32::MonitorInfo],
) -> DockSettings {
    let mut pre_action = pre_action.clone();
    let mut edited = edited.clone();
    let mut saved = saved.clone();
    for snapshot in [&mut pre_action, &mut edited, &mut saved] {
        crate::dock::migrate_monitor_bindings(snapshot, monitors);
    }
    settings::merge_edited_settings(&pre_action, &edited, saved.clone()).unwrap_or(saved)
}

fn write_settings_change(
    path: &Path,
    baseline: &DockSettings,
    edited: &DockSettings,
    mode: SaveMode,
    monitors: &[win32::MonitorInfo],
) -> std::io::Result<DockSettings> {
    settings::update_settings(path, |latest| {
        let mut next = settings_for_save_from_latest(latest, baseline, edited, mode, monitors)?;
        crate::dock::migrate_monitor_bindings(&mut next, monitors);
        next.canonicalize_widget_keys();
        Ok(Some(next))
    })?
    .ok_or_else(|| std::io::Error::other("settings update did not produce a snapshot"))
}

impl SettingsView {
    pub(crate) fn new(settings: DockSettings, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::new_with_recovery(settings, None, size(px(WIN_W), px(WIN_H)), window, cx)
    }

    pub(crate) fn new_with_recovery(
        settings: DockSettings,
        settings_unreadable: Option<opentaskbar_core::settings::UnreadableSettings>,
        settings_window_size: gpui::Size<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        fonts::apply_settings(&settings);
        sync_from_settings(&settings);
        let focus = cx.focus_handle();
        focus.focus(window);
        let mut disabled_hint_focus = HashMap::new();
        let mut hint_ids = Vec::new();
        for (prefix, count) in [
            ("hint-displays-", 8),
            ("hint-island-", 25),
            ("hint-page-", 8),
            ("hint-drawer-", 4),
            ("hint-animations-mag-", 4),
            ("hint-animations-card-", 8),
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
        cx.on_window_closed(move |app| {
            if !app
                .windows()
                .iter()
                .any(|open| open.window_id().as_u64() == window_id)
            {
                remove_window_focus_modality(window_id, app);
            }
        })
        .detach();
        let widget_runtime = widgets::WidgetRuntime::with_settings(&settings);
        // Settings previews render cached values and fixtures; do not start widget
        // telemetry polling just because the Settings window was opened.
        let is_dark = match settings.theme {
            AppTheme::Dark => true,
            AppTheme::Light => false,
            AppTheme::System | AppTheme::Unknown => win32::read_system_is_dark(),
        };
        let (tint_rgb, rim_rgb) = theme_surface_tint("SettingsBackground", "AccentBrush");
        let glass_cfg = SpatialGlassConfig::from_settings(
            &settings,
            settings.settings_background,
            settings.settings_opacity,
            is_dark,
            false,
        )
        .with_theme_tint(tint_rgb, rim_rgb);
        let hwnd = configure_settings_glass_hwnd(window, is_dark, glass_cfg.enabled);
        // Rounded Win11 chrome / no phantom NC skirt (after the backdrop margins are set),
        // the real app icon and the cross-process single-instance marker.
        window_chrome::apply_window_chrome(hwnd);
        window_chrome::apply_app_icon(hwnd);
        window_chrome::mark_settings_window(hwnd);
        let initial_glass_hwnd_state = Some((is_dark, glass_cfg.enabled));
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
        let installed_fonts = fonts::installed_fonts().to_vec();
        let (weather_country, weather_cities, weather_city_index) =
            weather_picker_selection(&settings);
        let accent = crate::design::active_palette(is_dark).accent;
        let brush_color = crate::design::tokens::Rgba::from_rgb(accent.0, accent.1, accent.2);
        let (startup_enabled, startup_error) = startup_registration::read();
        let uri_protocol_registered = crate::platform::uri_protocol::is_registered();
        let mut widget_input_focus = HashMap::new();
        for meta in widgets::telemetry::AI_PROVIDERS {
            widget_input_focus.insert(meta.id, cx.focus_handle());
        }
        for key in finance_setting_target_ids() {
            widget_input_focus
                .entry(key)
                .or_insert_with(|| cx.focus_handle());
        }
        // Site Uptime drawer URL input.
        widget_input_focus.insert("uptime_url", cx.focus_handle());
        for key in widgets::telemetry::DeveloperWidget::ALL
            .into_iter()
            .filter_map(widgets::telemetry::DeveloperWidget::secret_key)
            .chain(DEVELOPER_ACCOUNT_FIELDS)
            .chain([widgets::TWITCH_CHANNELS_SETTING])
            .chain([CALENDAR_SOURCE_INPUT_KEY, widgets::KICK_CHANNELS_SETTING])
        {
            widget_input_focus
                .entry(key)
                .or_insert_with(|| cx.focus_handle());
        }
        let stock_market_secret_focus = cx.focus_handle();
        let github_activity_secret_focus = cx.focus_handle();
        let email_credentials_present = widgets::telemetry::outlook_credentials_present();
        let email_client_id = settings.email_client_id();
        let (email_accounts, email_client_id_changed, email_status) = if email_client_id.is_empty()
        {
            (Vec::new(), false, Some(loc::t("EmailClientIdMissing")))
        } else {
            match widgets::telemetry::outlook_connected_accounts(&email_client_id) {
                Ok(accounts) => {
                    let status = accounts.is_empty().then(|| loc::t("EmailNotConnected"));
                    (accounts, false, status)
                }
                Err(state) => (
                    Vec::new(),
                    state == widgets::telemetry::EmailActivityState::ClientIdChanged,
                    Some(loc::t(widgets::email_activity_state_key(state))),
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
        let initial_theme_name = if !settings.theme_pack.trim().is_empty()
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
        let cli_args: Vec<String> = std::env::args().skip(1).collect();
        let deep_link_widget = settings_widget_deep_link(cli_args.iter().cloned());
        let deep_link_page =
            opentaskbar_core::external_command::parse_settings_section_arg(cli_args.iter())
                .map(settings_page_for_section);
        let initial_page = if deep_link_widget.is_some() {
            SettingsPage::Widgets
        } else {
            deep_link_page.unwrap_or(SettingsPage::Dock)
        };
        let scroll_handle = ScrollHandle::new();
        let scroll_anchor =
            deep_link_widget.map(|_| ScrollAnchor::for_handle(scroll_handle.clone()));
        let mut view = Self {
            widget_tree_open: true,
            widget_category: "All",
            page: initial_page,
            selected_account_provider: "aiusage_codex",
            focus,
            settings_window_size,
            disabled_hint_focus,
            active_disabled_hint: None,
            search_text: String::new(),
            search_selection: 0..0,
            search_focus: cx.focus_handle(),
            ime_marked: None,
            stepper_edit: None,
            stepper_edit_focus: cx.focus_handle(),
            custom_theme_name: initial_theme_name,
            custom_theme_name_selection: initial_theme_name_len..initial_theme_name_len,
            custom_theme_name_focus: cx.focus_handle(),
            advanced_tokens_open: false,
            widget_input_buffers: HashMap::new(),
            widget_input_selections: HashMap::new(),
            widget_input_focus,
            stock_market_secret_buffer: String::new(),
            stock_market_secret_selection: 0..0,
            stock_market_secret_focus,
            stock_market_key_status: None,
            github_activity_secret_buffer: String::new(),
            github_activity_secret_selection: 0..0,
            github_activity_secret_focus,
            github_activity_key_status: None,
            github_activity_repository_status: None,
            email_accounts,
            email_credentials_present,
            email_client_id_changed,
            email_status,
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
            ai_auth_probe_cache: widgets::telemetry::AI_PROVIDERS
                .iter()
                .map(|meta| (meta.id, widgets::telemetry::ai_auth_probe(meta.id)))
                .collect(),
            ai_identity_dirty: widgets::telemetry::AI_PROVIDERS
                .iter()
                .map(|meta| meta.id)
                .collect(),
            ai_identity_page_visible: false,
            saved_settings: settings.clone(),
            settings,
            widget_runtime,
            custom_widget_errors: HashMap::new(),
            expanded_widget: deep_link_widget,
            collapsing_widget: None,
            widget_card_animations: HashMap::new(),
            widget_card_animation_generation: 0,
            widget_card_animation_start: HashMap::new(),
            widget_card_drawer_heights: HashMap::new(),
            last_rendered_page: initial_page,
            page_transition_generation: 0,
            page_slide_direction: 1.0,
            open_dropdown: None,
            startup_enabled,
            startup_status: startup_error.map(loc::t).unwrap_or_default(),
            uri_protocol_registered,
            uri_protocol_status: String::new(),
            scroll_handle,
            sidebar_scroll_handle: ScrollHandle::new(),
            scrollbar_drag: None,
            sidebar_scrollbar_drag: None,
            highlight_row: deep_link_widget.map(|id| format!("widget-{id}")),
            scroll_anchor,
            // Surface a rejected settings file from the first frame: saving is
            // blocked for the session, so the banner (with "Start clean")
            // must not wait for a failed Save attempt to appear.
            save_error: settings_unreadable
                .map(|reason| loc::t_fmt("SettingsFileUnreadableReason", &[reason.kind()])),
            saved_confirmation: false,
            saved_confirmation_generation: 0,
            saved_confirmation_task: None,
            settings_unreadable,
            installed_fonts,
            font_picker: SearchableDropdownState::new(),
            font_picker_focus: cx.focus_handle(),
            recording_hotkey: None,
            recording_generation: 0,
            hotkey_error: None,
            theme_status: String::new(),
            save_pending: false,
            close_confirm_pending: false,
            stepper_repeat_generation: 0,
            stepper_repeat_task: None,
            stepper_repeat_dirty: false,
            update_status: String::new(),
            update_release: None,
            widget_panel: None,
            panel_opened_at: None,
            flyout_preview: true,
            backup_status: String::new(),
            backup_preview: None,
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
            theme_category: 0,
            token_name: "AccentBrush".to_owned(),
            token_apply_status: loc::t("TokenApplyHint"),
            brush_picker_open: false,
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
            spatial_glass,
            last_glass_hwnd_state: initial_glass_hwnd_state,
            ai_status: loc::t(if cursor_auth::has_session() {
                "AiCursorSignedIn"
            } else {
                "AiCursorNotSignedIn"
            }),
            display_monitors: win32::enumerate_display_monitors(),
            display_friendly_names: win32::friendly_monitor_names(),
            selected_display: None,
            island_drag_grab_offset: None,
        };
        // Populate countries and the selected (or displayed default) country's
        // cities in the background; flags are bundled, so the picker needs no
        // network for images.
        view.refresh_weather_countries(cx);
        view.ensure_weather_cities_loaded(cx);
        view.ensure_prayer_cities_loaded(cx);
        cx.on_blur(&view.stepper_edit_focus, window, |view, _, cx| {
            if !view.commit_stepper_edit(cx) {
                view.cancel_stepper_edit(cx);
            }
        })
        .detach();
        // A dock context menu can switch profiles while this separate process is inactive.
        cx.observe_window_activation(window, Self::reload_on_activation)
            .detach();
        // Handle native display and theme broadcasts outside the window procedure.
        window_chrome::reset_window_change_signal();
        cx.spawn(async move |this, cx| {
            while let Some(changes) = window_chrome::next_window_change().await {
                if this
                    .update(cx, |view, cx| {
                        if changes.display {
                            view.refresh_display_monitors(cx);
                        }
                        if changes.theme
                            && view.settings.theme == AppTheme::System
                            && view.resolve_is_dark()
                                != (crate::design::theme::ThemeManager::effective_theme()
                                    == AppTheme::Dark)
                        {
                            sync_from_settings(&view.settings);
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        view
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
        if !window.is_window_active() {
            // Focus loss must stop a held stepper so no repeat timer keeps running in the
            // background; the accumulated value is persisted once here.
            self.end_stepper_repeat(cx);
            return;
        }
        // Returning from an external CLI/OAuth sign-in is the only reliable moment to
        // re-read local account identity without polling. Refresh once per activation.
        self.invalidate_ai_auth_probe_cache();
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
        fonts::apply_settings(&self.settings);
        loc::set_language(&self.settings.language);
        sync_from_settings(&self.settings);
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
            let len = edit.value.encode_utf16().count();
            let start = range.start.min(len);
            let end = range.end.clamp(start, len);
            let start_byte = Self::byte_index_for_utf16(&edit.value, start);
            let end_byte = Self::byte_index_for_utf16(&edit.value, end);
            let mut next = String::with_capacity(edit.value.len() + clean.len());
            next.push_str(&edit.value[..start_byte]);
            next.push_str(&clean);
            next.push_str(&edit.value[end_byte..]);
            if valid_stepper_buffer(&next, edit.min < 0) {
                let cursor = start + clean.encode_utf16().count();
                edit.value = next;
                edit.selection = cursor..cursor;
            }
            return;
        }
        let (buf, sel) = match field {
            ActiveTextField::Search => (&mut self.search_text, &mut self.search_selection),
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
        let len = buf.encode_utf16().count();
        let start = range.start.min(len);
        let end = range.end.clamp(start, len);
        let start_byte = Self::byte_index_for_utf16(buf, start);
        let end_byte = Self::byte_index_for_utf16(buf, end);

        let mut next = String::with_capacity(buf.len() + clean.len());
        next.push_str(&buf[..start_byte]);
        next.push_str(&clean);
        next.push_str(&buf[end_byte..]);

        if field == ActiveTextField::StockMarketSecret && next.len() > 4096 {
            self.stock_market_key_status = Some(loc::t("StockMarketApiKeyTooLong"));
            return;
        }
        if field == ActiveTextField::GitHubActivitySecret && next.len() > 4096 {
            self.github_activity_key_status = Some(loc::t("GitHubActivityTokenTooLong"));
            return;
        }

        let cursor = start + clean.encode_utf16().count();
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
        self.stepper_edit_focus.focus(window);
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

    pub(crate) fn handle_text_field_key_down(
        &mut self,
        field: ActiveTextField,
        event: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = event.keystroke.key.as_str();
        if event.keystroke.modifiers.control {
            if key.eq_ignore_ascii_case("v") {
                if let Some(pasted) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    let (_, sel) = self.text_field_ref(field);
                    self.replace_text_field_range(field, sel, &pasted);
                    cx.notify();
                }
                return true;
            }
            if key.eq_ignore_ascii_case("a") {
                let (text, _) = self.text_field_ref(field);
                let len = text.encode_utf16().count();
                match field {
                    ActiveTextField::Search => self.search_selection = 0..len,
                    ActiveTextField::CustomThemeName => self.custom_theme_name_selection = 0..len,
                    ActiveTextField::WidgetInput(pid) => {
                        self.widget_input_selections.insert(pid, 0..len);
                    }
                    ActiveTextField::Stepper(id) => {
                        if let Some(edit) = self.stepper_edit.as_mut().filter(|edit| edit.id == id)
                        {
                            edit.selection = 0..len;
                        }
                    }
                    ActiveTextField::StockMarketSecret => {
                        self.stock_market_secret_selection = 0..len;
                    }
                    ActiveTextField::GitHubActivitySecret => {
                        self.github_activity_secret_selection = 0..len;
                    }
                    ActiveTextField::AnalyticsSecret(pid) => {
                        self.analytics_secret_selections.insert(pid, 0..len);
                    }
                    ActiveTextField::PlausibleSiteId => {
                        self.plausible_site_id_selection = 0..len;
                    }
                    ActiveTextField::SocialId(wid) => {
                        self.social_id_selections.insert(wid, 0..len);
                    }
                    ActiveTextField::SocialSecret(wid) => {
                        self.social_secret_selections.insert(wid, 0..len);
                    }
                }
                cx.notify();
                return true;
            }
        }
        if let ActiveTextField::Stepper(id) = field
            && matches!(key, "left" | "right" | "home" | "end")
        {
            if let Some(edit) = self.stepper_edit.as_mut().filter(|edit| edit.id == id) {
                let len = edit.value.encode_utf16().count();
                let selection = edit.selection.clone();
                let cursor = match key {
                    "left" if selection.start != selection.end => selection.start,
                    "left" => selection.start.saturating_sub(1),
                    "right" if selection.start != selection.end => selection.end,
                    "right" => selection.end.saturating_add(1).min(len),
                    "home" => 0,
                    "end" => len,
                    _ => selection.end,
                };
                edit.selection = if event.keystroke.modifiers.shift {
                    let anchor = if selection.start == selection.end {
                        selection.start
                    } else if cursor < selection.start {
                        selection.end
                    } else {
                        selection.start
                    };
                    anchor.min(cursor)..anchor.max(cursor)
                } else {
                    cursor..cursor
                };
            }
            cx.notify();
            return true;
        }
        match key {
            "backspace" => {
                let (text, sel) = self.text_field_ref(field);
                let len = text.encode_utf16().count();
                let end = sel.end.min(len);
                if end > sel.start {
                    self.replace_text_field_range(field, sel.start..end, "");
                } else if end > 0 {
                    self.replace_text_field_range(field, end - 1..end, "");
                }
                cx.notify();
                true
            }
            "delete" => {
                let (text, sel) = self.text_field_ref(field);
                let len = text.encode_utf16().count();
                let start = sel.start.min(len);
                let end = sel.end.clamp(start, len);
                if end > start {
                    self.replace_text_field_range(field, start..end, "");
                } else if start < len {
                    self.replace_text_field_range(field, start..start + 1, "");
                }
                cx.notify();
                true
            }
            _ => false,
        }
    }

    pub(crate) fn byte_index_for_utf16(text: &str, offset: usize) -> usize {
        let mut units = 0;
        for (index, ch) in text.char_indices() {
            if units >= offset {
                return index;
            }
            units += ch.len_utf16();
        }
        text.len()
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
    }

    /// The single setting-row entry point for every Settings page and widget card.
    ///
    /// `id` is the stable id shared with the search catalog: with `Some(id)` the row is a
    /// search target (element id + scroll anchor, accent highlight while it is the active
    /// target); `None` renders a plain row. `description` is always the caller's explicit
    /// choice — `Some` wins as given, and only `None` together with `Some(id)` resolves the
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
        let description = match description {
            Some(description) => Some(description),
            None => id
                .and_then(setting_description_key)
                .map(|key| SharedString::from(loc::t(key))),
        };
        let highlighted = id.is_some_and(|id| self.highlight_row.as_deref() == Some(id));
        let anchor = if highlighted {
            self.scroll_anchor.clone()
        } else {
            None
        };
        crate::ui::components::build_setting_row(
            t,
            id.map(SharedString::from),
            anchor,
            highlighted,
            icon,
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
            AppTheme::System | AppTheme::Unknown => win32::read_system_is_dark(),
        }
    }

    /// Restores keyboard focus to the control that opened an overlay, falling back
    /// to the Settings root when no prior handle was captured.
    pub(crate) fn restore_overlay_focus(&mut self, window: &mut Window) {
        if let Some(previous) = self.overlay_return_focus.take() {
            previous.focus(window);
        } else {
            self.focus.focus(window);
        }
    }

    pub(crate) fn close_brush_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.brush_picker_open {
            self.brush_picker_open = false;
            self.restore_overlay_focus(window);
            cx.notify();
        }
    }

    /// `WidgetPanelHost`: Escape/focus return plus 300 ms suppress after close.
    pub(crate) fn close_widget_panel(&mut self, window: &mut Window) {
        if self.widget_panel.take().is_some() {
            self.panel_opened_at = Some(Instant::now());
            self.restore_overlay_focus(window);
        }
    }

    /// Marks the in-memory edits dirty without writing anything. Explicit-save
    /// model: edits reach disk only through the footer Save button (or an
    /// explicit immediate action), never on a debounce timer.
    pub(crate) fn auto_save(&mut self, cx: &mut Context<Self>) {
        self.clear_saved_confirmation();
        self.widget_runtime.tick_timers(&self.settings);
        self.save_pending = true;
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
        kind: crate::ui::components::StepKind,
        direction: i32,
        read: std::rc::Rc<StepperRead>,
        write: std::rc::Rc<StepperWrite>,
        cx: &mut Context<Self>,
    ) {
        if self.stepper_edit.is_some() && !self.commit_stepper_edit(cx) {
            return;
        }
        let delta = crate::ui::components::step_amount(base_step, kind) * direction.signum();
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
                        .timer(crate::ui::components::repeat_delay(tick))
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
    /// use this; immediate actions must use [`Self::save_immediately_scoped`] so
    /// unrelated pending edits are not silently committed past Cancel.
    pub(crate) fn save_immediately(&mut self, cx: &mut Context<Self>) {
        self.save_settings(cx);
    }

    /// Persists only the changes made since `pre_action` (a snapshot of
    /// `self.settings` taken before the immediate action mutated it). Other
    /// pending edits stay in `self.settings`, stay dirty against the updated
    /// saved baseline, and remain revertable by Cancel.
    pub(crate) fn save_immediately_scoped(
        &mut self,
        pre_action: &DockSettings,
        cx: &mut Context<Self>,
    ) {
        if let Some(reason) = self.settings_unreadable {
            self.save_error = Some(loc::t_fmt("SettingsFileUnreadableReason", &[reason.kind()]));
            cx.notify();
            return;
        }
        let result = write_settings_change(
            &settings::settings_path(),
            pre_action,
            &self.settings,
            SaveMode::Merge,
            &self.display_monitors,
        );
        match result {
            Ok(_) => self.finish_scoped_save(pre_action, cx),
            Err(err) => self.report_save_error(err, cx),
        }
    }

    fn finish_scoped_save(&mut self, pre_action: &DockSettings, cx: &mut Context<Self>) {
        let old_saved = self.saved_settings.clone();
        let new_baseline = scoped_saved_baseline(
            pre_action,
            &self.settings,
            &old_saved,
            &self.display_monitors,
        );
        let weather_changed = old_saved.weather_city != new_baseline.weather_city
            || old_saved.active_profile != new_baseline.active_profile
            || old_saved.language != new_baseline.language;
        let prayer_changed = old_saved.prayer_country != new_baseline.prayer_country
            || old_saved.active_profile != new_baseline.active_profile;
        let persisted_changed = new_baseline != old_saved;
        // `self.settings` is deliberately left untouched: pending edits remain
        // visible and dirty against the new baseline.
        self.saved_settings = new_baseline;
        self.save_pending = self.settings != self.saved_settings;
        self.save_error = None;
        if weather_changed {
            self.sync_weather_picker(cx);
        }
        if prayer_changed {
            self.ensure_prayer_cities_loaded(cx);
        }
        if persisted_changed {
            notify_docks_reload();
        }
        cx.notify();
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
            crate::platform::uri_protocol::register()
        } else {
            crate::platform::uri_protocol::unregister()
        };
        self.uri_protocol_registered = crate::platform::uri_protocol::is_registered();
        self.uri_protocol_status = match result {
            Ok(()) => loc::t(if enabled {
                "UriProtocolRegistered"
            } else {
                "UriProtocolUnregistered"
            }),
            Err(err_key) => loc::t(err_key),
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
        if self.settings == self.saved_settings {
            self.discard_pending_changes(cx);
            return true;
        }
        if self.close_confirm_pending {
            return false;
        }
        self.close_confirm_pending = true;
        let title = loc::t("SettingsCloseConfirmTitle");
        let message = loc::t("SettingsCloseConfirmMessage");
        cx.spawn(async move |this, cx| {
            let confirmed = cx
                .background_executor()
                .spawn(async move { prompt::confirm_replace(&title, &message) })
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
        self.save_pending = false;
        self.clear_saved_confirmation();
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
        self.uri_protocol_registered = crate::platform::uri_protocol::is_registered();
        cx.notify();
    }

    pub(crate) fn settings_for_export(&self) -> DockSettings {
        settings_for_save(
            &settings::settings_path(),
            &self.saved_settings,
            &self.settings,
            SaveMode::Merge,
        )
        .unwrap_or_else(|_| self.settings.clone())
    }

    pub(crate) fn save_settings(&mut self, cx: &mut Context<Self>) {
        self.save_pending = false;
        if let Some(reason) = self.settings_unreadable {
            // The session runs on defaults; writing them would erase the recoverable
            // file. Surface the reason and keep blocking until "Start clean".
            self.save_error = Some(loc::t_fmt("SettingsFileUnreadableReason", &[reason.kind()]));
            cx.notify();
            return;
        }
        let result = write_settings_change(
            &settings::settings_path(),
            &self.saved_settings,
            &self.settings,
            SaveMode::Merge,
            &self.display_monitors,
        );
        let saved = match result {
            Ok(saved) => saved,
            Err(err) => {
                self.report_save_error(err, cx);
                return;
            }
        };
        self.finish_save(saved, false, cx);
    }

    pub(crate) fn replace_settings(
        &mut self,
        replacement: DockSettings,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(reason) = self.settings_unreadable {
            self.save_error = Some(loc::t_fmt("SettingsFileUnreadableReason", &[reason.kind()]));
            cx.notify();
            return false;
        }
        match write_settings_change(
            &settings::settings_path(),
            &self.saved_settings,
            &replacement,
            SaveMode::Replace,
            &self.display_monitors,
        ) {
            Ok(saved) => {
                self.save_pending = false;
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
        let path = settings::settings_path();
        self.save_pending = false;
        match settings::overwrite_rejected_settings(&path, &self.settings) {
            Ok(()) => {
                self.settings_unreadable = None;
                self.save_error = None;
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

    // ---- WidgetPanelHost -----------------------------------------------------
    pub(crate) fn preview_flyout(&self, id: &str, owner_hwnd: usize) {
        if !self.flyout_preview {
            return;
        }
        use crate::ui::flyout::{FlyoutBlock, FlyoutSpec};
        let is_dark = self.resolve_is_dark();
        let (anchor_x, anchor_y) =
            window_chrome::window_flyout_anchor(owner_hwnd).unwrap_or((0, 0));
        let spec = FlyoutSpec {
            atmosphere: None,
            title: loc::t_fmt("FlyoutDemoTitle", &[id]),
            subtitle: Some(loc::t("FlyoutDemoSubtitle")),
            width_dips: 320.0,
            blocks: vec![
                FlyoutBlock::Hero {
                    value: loc::t("UiFontPreview"),
                    caption: Some(loc::t("FlyoutDemoCaption")),
                    centered: false,
                    large: true,
                    right_meta: None,
                },
                FlyoutBlock::SeekSlider {
                    id: 1,
                    label: loc::t("Position"),
                    position_secs: 42,
                    duration_secs: 180,
                    ratio: 42.0 / 180.0,
                },
                FlyoutBlock::Chart {
                    label: loc::t("FlyoutDemoTrend"),
                    series: vec![(loc::t("FlyoutDemoLive"), vec![0.2, 0.5, 0.35, 0.8, 0.6])],
                    accent: (0x2d, 0xd4, 0xbf),
                },
                FlyoutBlock::IconBar {
                    buttons: vec![(2, loc::t("Reset"), 0xE72C, false)],
                    columns: 4,
                },
            ],
        };
        // Own modal message loop: run it off the GPUI thread to avoid nesting loops.
        let border = crate::ui::flyout::settings_border_style(is_dark, &self.settings);
        std::thread::spawn(move || {
            let _ = crate::ui::flyout::show_settings_flyout(
                owner_hwnd, is_dark, anchor_x, anchor_y, spec, border,
            );
        });
    }

    pub(crate) fn preview_widget_flyout(&mut self, id: &str, owner_hwnd: usize) {
        let is_dark = self.resolve_is_dark();
        let (anchor_x, anchor_y) =
            window_chrome::window_flyout_anchor(owner_hwnd).unwrap_or((0, 0));
        self.widget_runtime.tick_timers(&self.settings);
        let spec = self.widget_runtime.live_spec(id, &self.settings, is_dark);
        let border = crate::ui::flyout::settings_border_style(is_dark, &self.settings);
        std::thread::spawn(move || {
            let _ = crate::ui::flyout::show_settings_flyout(
                owner_hwnd, is_dark, anchor_x, anchor_y, spec, border,
            );
        });
    }

    pub(crate) fn render_widget_panel_overlay(
        &self,
        t: &UiTheme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let id = self.widget_panel?;
        let ring = t.line_strong;
        Some(
            div()
                .id("widget-panel-host")
                .absolute()
                .inset_0()
                // Keep the scrim inside the rounded window outline.
                .rounded(px(settings_corner_radius(window_chrome::is_windows_11())))
                .flex()
                .items_center()
                .justify_center()
                .bg(rgba(0x9900_0000))
                .child(
                    div()
                        .id("widget-panel-card")
                        .track_focus(&self.widget_panel_focus)
                        .tab_group()
                        .w(px(460.0))
                        .max_w_full()
                        .p(px(18.0))
                        .flex()
                        .flex_col()
                        .gap(px(14.0))
                        .rounded(px(14.0))
                        .bg(rgba(t.surface))
                        .border_1()
                        .border_color(rgba(ring))
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(px(fonts::scaled_size(16.0)))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .child(widgets::widget_name(id)),
                                )
                                .child(button(
                                    "btn-panel-close",
                                    t,
                                    loc::t("Close"),
                                    ButtonVariant::Secondary,
                                    cx.listener(|this, _, window, cx| {
                                        this.close_widget_panel(window);
                                        cx.notify();
                                    }),
                                )),
                        )
                        .child(
                            div()
                                .text_size(px(fonts::scaled_size(12.0)))
                                .text_color(rgba(t.text_secondary))
                                .child(loc::t("WidgetPanelHint")),
                        ),
                )
                .into_any_element(),
        )
    }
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
                        crate::dock::migrate_saved_monitor_bindings(path, &monitors);
                    });
                    start.wait();
                    write_settings_change(path, &baseline, &edited, SaveMode::Merge, &monitors)?;
                    Ok(())
                })?;
            } else {
                crate::dock::migrate_saved_monitor_bindings(path, &monitors);
                write_settings_change(path, &baseline, &edited, SaveMode::Merge, &monitors)?;
            }
            let saved = settings::try_load_from(path)?;
            assert_eq!(saved.theme, AppTheme::Dark);
            assert_eq!(saved.target_display.as_deref(), Some("monitor-aabb"));
            assert!(saved.dynamic_island_widget_orders.is_empty());
        }

        // An unreadable file must remain available for recovery.
        std::fs::write(path, b"{broken")?;
        crate::dock::migrate_saved_monitor_bindings(path, &monitors);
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
    fn scoped_save_persists_only_the_action_delta_and_keeps_pending_edits_dirty()
    -> std::io::Result<()> {
        let temp = TestSettingsPath::new();
        let path = &temp.0;
        settings::save_to(path, &DockSettings::default())?;
        let saved = settings::try_load_from(path)?;

        // Pending edit made before the immediate action (e.g. a dock toggle).
        let mut pre_action = saved.clone();
        pre_action.command_palette_compat_enabled = !saved.command_palette_compat_enabled;
        // The immediate action's own edit (e.g. applying a theme pack).
        let mut edited = pre_action.clone();
        edited.theme_pack = "my-theme".to_owned();

        // What reaches disk contains the theme change but not the pending edit.
        let _ = write_settings_change(path, &pre_action, &edited, SaveMode::Merge, &[])?;
        let on_disk = settings::try_load_from(path)?;
        assert_eq!(on_disk.theme_pack, "my-theme");
        assert_eq!(
            on_disk.command_palette_compat_enabled,
            saved.command_palette_compat_enabled
        );

        // The new baseline carries the persisted theme change only, so the
        // pending toggle edit is still dirty against it and Cancel can revert it.
        let baseline = scoped_saved_baseline(&pre_action, &edited, &saved, &[]);
        assert_eq!(baseline.theme_pack, "my-theme");
        assert_eq!(
            baseline.command_palette_compat_enabled,
            saved.command_palette_compat_enabled
        );
        assert_ne!(baseline, edited);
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
