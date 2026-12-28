// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(
    clippy::duration_suboptimal_units,
    clippy::redundant_closure_for_method_calls
)]
use crate::*;
use opentaskbar_core::i18n::StrTranslationExt as _;

pub const GROUPS_FLYOUT_ACTION_BASE: u32 = 100;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GroupFlyoutAction {
    LaunchGroup(usize),
    LaunchMember(String),
}

pub fn apps_folder_aumid_from_spec(spec: &str) -> Option<&str> {
    const PREFIX: &str = "shell:appsfolder\\";
    let trimmed = spec.trim();
    if trimmed.len() > PREFIX.len()
        && trimmed.as_bytes()[..PREFIX.len()].eq_ignore_ascii_case(PREFIX.as_bytes())
    {
        let id = trimmed[PREFIX.len()..].trim();
        if !id.is_empty() {
            return Some(id);
        }
    }
    None
}

pub use opentaskbar_widgets::prettify_app_stem;

pub fn app_group_member_title(member_path: &str) -> String {
    let trimmed = member_path.trim();
    if let Some(aumid) = apps_folder_aumid_from_spec(trimmed) {
        if let Some(packaged) = pins::resolve_packaged_app(aumid)
            && !packaged.name.trim().is_empty()
        {
            return packaged.name;
        }
        let raw = aumid.split('!').next().unwrap_or(aumid);
        let cleaned = raw.split('_').next().unwrap_or(raw);
        let short = cleaned.rsplit('.').next().unwrap_or(cleaned).trim();
        if !short.is_empty() {
            return prettify_app_stem(short);
        }
    }
    if trimmed.to_ascii_lowercase().contains(r"\windowsapps\")
        && let Some(aumid) = pins::resolve_windowsapps_aumid(trimmed)
        && let Some(packaged) = pins::resolve_packaged_app(&aumid)
        && !packaged.name.trim().is_empty()
    {
        return packaged.name;
    }
    let stem = std::path::Path::new(trimmed)
        .file_stem()
        .and_then(|s| s.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(trimmed);
    prettify_app_stem(stem)
}

pub fn group_member_matches_running_window(
    member_path: &str,
    window: &opentaskbar_shell::tracker::RunningWindow,
) -> bool {
    let member = member_path.trim();
    if member.is_empty() {
        return false;
    }
    let w_exe = window.exe_path.trim();
    let is_frame_host = w_exe
        .to_ascii_lowercase()
        .ends_with("applicationframehost.exe");
    if !w_exe.is_empty() && !is_frame_host && w_exe.eq_ignore_ascii_case(member) {
        return true;
    }
    let w_aumid = window.aumid.trim();
    if let Some(member_aumid) = apps_folder_aumid_from_spec(member) {
        if !w_aumid.is_empty() && w_aumid.eq_ignore_ascii_case(member_aumid) {
            return true;
        }
        if !w_exe.is_empty()
            && w_exe.to_ascii_lowercase().contains(r"\windowsapps\")
            && pins::resolve_windowsapps_aumid(w_exe)
                .is_some_and(|resolved| resolved.eq_ignore_ascii_case(member_aumid))
        {
            return true;
        }
    }
    !w_aumid.is_empty()
        && member.to_ascii_lowercase().contains(r"\windowsapps\")
        && pins::resolve_windowsapps_aumid(member)
            .is_some_and(|resolved| resolved.eq_ignore_ascii_case(w_aumid))
}

pub fn build_app_groups_flyout_spec(
    groups: &[DockAppGroup],
    running_windows: &[opentaskbar_shell::tracker::RunningWindow],
    is_dark: bool,
    mut resolve_icon: impl FnMut(&str) -> Option<FlyoutIcon>,
) -> (FlyoutSpec, Vec<GroupFlyoutAction>) {
    let pal = opentaskbar_design::active_palette(is_dark);
    let mut blocks = Vec::new();
    let mut actions = Vec::new();

    for (group_idx, group) in groups.iter().enumerate() {
        if group_idx > 0 {
            blocks.push(FlyoutBlock::Separator);
        }
        let has_members = !group.executable_paths.is_empty();
        let launch_all_id = has_members.then(|| {
            let id = GROUPS_FLYOUT_ACTION_BASE + actions.len() as u32;
            actions.push(GroupFlyoutAction::LaunchGroup(group_idx));
            id
        });
        let group_title = if group.name.trim().is_empty() {
            loc::t(loc::Key::AppGroups).to_owned()
        } else {
            group.name.clone()
        };
        blocks.push(FlyoutBlock::StatusHeader {
            title: std::borrow::Cow::Owned(group_title),
            status_label: loc::t(
                loc::Key::AppGroupAppsCount.arg(&group.executable_paths.len().to_string()),
            ),
            status_color: pal.widget_accent,
            action_id: launch_all_id,
            action_label: launch_all_id.map(|_| loc::t(loc::Key::Open).to_owned()),
        });
        for member in &group.executable_paths {
            let member_id = GROUPS_FLYOUT_ACTION_BASE + actions.len() as u32;
            actions.push(GroupFlyoutAction::LaunchMember(member.clone()));
            let is_running = running_windows
                .iter()
                .any(|w| group_member_matches_running_window(member, w));
            blocks.push(FlyoutBlock::ActionRow {
                id: member_id,
                title: app_group_member_title(member),
                subtitle: None,
                badge: is_running.then(|| loc::t(loc::Key::Active).to_owned()),
                icon: resolve_icon(member),
                destructive: false,
            });
        }
    }

    if blocks.is_empty() {
        blocks.push(FlyoutBlock::Note(std::borrow::Cow::Borrowed(loc::t(
            loc::Key::WidgetGroupsHint,
        ))));
    }

    (
        FlyoutSpec {
            atmosphere: None,
            title: std::borrow::Cow::Borrowed(loc::t(loc::Key::AppGroups)),
            subtitle: None,
            width_dips: 316.0,
            blocks,
        },
        actions,
    )
}

/// Copies diagnostics text to the Windows clipboard through the shared
/// platform Win32 implementation (no child process).
pub fn copy_to_clipboard(text: &str) {
    let _ = opentaskbar_platform::clipboard::set_text(text);
}

/// `QuickSettingsWidget` radio state labels: `Loading`, `Unavailable`, `On`, `Off`.
pub fn radio_label(on: bool, loading: bool) -> String {
    if loading {
        loc::t(loc::Key::AiUsageStatusLoading).to_owned()
    } else if on {
        loc::t(loc::Key::QuickOn).to_owned()
    } else {
        loc::t(loc::Key::QuickOff).to_owned()
    }
}

pub fn parse_ai_usage_ring(value: &serde_json::Value) -> Option<AiUsageRing> {
    // Serde's catch-all variant would accept legacy periods as Unknown.
    let text = value.as_str().map(|s| s.trim().to_ascii_lowercase());
    match text.as_deref() {
        Some("highest") => Some(AiUsageRing::Highest),
        Some("session" | "5h" | "1h") => Some(AiUsageRing::Session),
        Some("weekly" | "7d" | "30d" | "monthly") => Some(AiUsageRing::Weekly),
        _ => serde_json::from_value(value.clone()).ok(),
    }
}

/// Resolves the effective `AiUsageRing` for `provider_id`: a per-provider entry in
/// `settings.extra["AiUsageRingOverrides"][canonical_id]` wins when present, otherwise the
/// global typed `settings.ai_usage_ring` applies. The per-widget drawer writes only the
/// override map entry (never the global typed field); the global field is written by the
/// global settings UI.
pub fn resolved_ai_usage_ring(settings: &DockSettings, provider_id: &str) -> AiUsageRing {
    let canonical_id = canonical_widget_id(provider_id);
    if let Some(overrides) = setting_value(settings, "AiUsageRingOverrides")
        && let Some(map) = overrides.as_object()
        && let Some(ring) = map
            .iter()
            .find(|(k, _)| {
                k.eq_ignore_ascii_case(canonical_id)
                    || canonical_widget_id(k).eq_ignore_ascii_case(canonical_id)
            })
            .and_then(|(_, v)| parse_ai_usage_ring(v))
    {
        return ring;
    }
    settings.ai_usage_ring
}

pub fn is_session_window_label(label: &str) -> bool {
    matches!(
        label.trim().to_ascii_lowercase().as_str(),
        "5h" | "1h" | "session"
    )
}

pub fn is_weekly_window_label(label: &str) -> bool {
    let lower = label.trim().to_ascii_lowercase();
    matches!(lower.as_str(), "7d" | "30d" | "weekly" | "monthly")
        || lower == loc::t(loc::Key::AiUsageMonthly).to_ascii_lowercase()
}

pub fn order_ai_windows(
    windows: &[telemetry::AiWindowData],
    ring: AiUsageRing,
) -> Vec<telemetry::AiWindowData> {
    let mut ordered = windows.to_vec();
    match ring {
        AiUsageRing::Highest | AiUsageRing::Unknown => {
            ordered.sort_by(|a, b| b.used.total_cmp(&a.used));
        }
        AiUsageRing::Session => {
            ordered.sort_by_key(|w| usize::from(!is_session_window_label(&w.label)));
        }
        AiUsageRing::Weekly => {
            ordered.sort_by_key(|w| {
                if w.label.eq_ignore_ascii_case("7d") {
                    0usize
                } else if is_weekly_window_label(&w.label) {
                    1usize
                } else {
                    2usize
                }
            });
        }
    }
    ordered
}

/// The typed `weather_unit` field is the single authority for the temperature
/// unit: chip, flyout and tooltip all read it, and the Settings page writes it.
/// Legacy `extra` copies are migrated onto the typed field and retired on load
/// (core schema), so they are never consulted here; `Unknown` behaves as the
/// Celsius default, matching the serialized-name normalization in
/// `catalog_ops::setting_value`.
pub fn weather_unit(settings: &DockSettings) -> opentaskbar_core::settings::TemperatureUnit {
    use opentaskbar_core::settings::TemperatureUnit;
    match settings.weather_unit {
        TemperatureUnit::Fahrenheit => TemperatureUnit::Fahrenheit,
        _ => TemperatureUnit::Celsius,
    }
}

pub(crate) fn weather_temperature(
    snap: &telemetry::WeatherCache,
    settings: &DockSettings,
) -> String {
    snap.temp_c_val.map_or_else(
        || snap.temp_c.clone(),
        |c| telemetry::format_temperature(c, weather_unit(settings)),
    )
}

pub(crate) fn weather_range(snap: &telemetry::WeatherCache, settings: &DockSettings) -> String {
    let unit = weather_unit(settings);
    match (snap.today_hi_c, snap.today_lo_c) {
        (Some(hi), Some(lo)) => format!(
            "{} / {}",
            telemetry::format_temperature(hi, unit),
            telemetry::format_temperature(lo, unit)
        ),
        _ => snap.today_range.clone(),
    }
}

/// Flyout temperature strings: `(temp, feels-like, today range)`.
pub fn weather_display(
    snap: &telemetry::WeatherCache,
    settings: &DockSettings,
) -> (String, String, String) {
    let feels = snap.feels_like_c_val.map_or_else(
        || snap.feels_like.clone(),
        |c| telemetry::format_temperature(c, weather_unit(settings)),
    );
    (
        weather_temperature(snap, settings),
        feels,
        weather_range(snap, settings),
    )
}

/// Native Windows 10/11 `Segoe Fluent Icons` weather glyph.
pub const fn weather_icon_glyph(kind: WeatherKind) -> u16 {
    match kind {
        WeatherKind::Storm => 0xE945,  // LightningBolt
        WeatherKind::Snow => 0xE9C8,   // Snow (E9CA is Frigid, a thermometer)
        WeatherKind::Rain => 0xEB42,   // Drop / Rain
        WeatherKind::Cloudy => 0xE753, // Cloud
        WeatherKind::Clear => 0xE706,  // Brightness / Sun
    }
}

/// Weather glyph honoring a clear night, which reads better as a moon.
pub const fn weather_icon_glyph_at(kind: WeatherKind, night: bool) -> u16 {
    match kind {
        WeatherKind::Clear if night => 0xE708, // QuietHours / Moon
        _ => weather_icon_glyph(kind),
    }
}

/// Semantic accent color for weather glyphs (warm amber sun, cool sky rain, frost snow,
/// slate cloud, amber storm) adapted for Dark and Light contrast.
pub fn weather_icon_color(kind: WeatherKind, is_dark: bool) -> Rgb {
    let pal = opentaskbar_design::active_palette(is_dark);
    match kind {
        // Warm sun and storm share the warning accent; precipitation reads as
        // the themed sky blue and clouds as secondary ink.
        WeatherKind::Storm | WeatherKind::Clear => pal.warning,
        WeatherKind::Rain | WeatherKind::Snow => pal.widget_blue,
        WeatherKind::Cloudy => pal.text_secondary,
    }
}

/// `platform::core_audio::list_devices(false)` adapter. Assumed shape is `(id, display_name)`;
/// keeping the conversion in one place makes a signature change a one-line fix.
pub fn audio_output_devices() -> Vec<(String, String)> {
    opentaskbar_platform::core_audio::list_devices(false)
}

/// Capture endpoints for the Audio flyout's input device selector.
pub fn audio_input_devices() -> Vec<(String, String)> {
    opentaskbar_platform::core_audio::list_devices(true)
}

/// Maps a Quick Settings `IconBar` shortcut ID to its `ms-settings:` URI.
pub fn shortcut_uri(id: u32) -> &'static str {
    match id {
        100 => "ms-settings:network-wifi",
        101 => "ms-settings:bluetooth",
        102 => "ms-settings:nightlight",
        103 => "ms-settings:network-airplanemode",
        104 => "ms-settings:network-cellular",
        105 => "ms-settings:display",
        106 => "ms-settings:screenrotation",
        107 => "ms-settings:batterysaver",
        108 => "ms-settings:crossdevice",
        109 => "ms-settings:easeofaccess-closedcaptioning",
        110 => "ms-settings:quiethours",
        111 => "ms-settings:camera",
        112 => "ms-settings:easeofaccess-hearingaids",
        113 => "ms-settings:display-advanced",
        114 => "ms-settings:network-mobilehotspot",
        115 => "ms-settings:easeofaccess",
        116 => "ms-settings:taskbar",
        _ => "ms-settings:",
    }
}

#[cfg(test)]
/// Number of reference Control Center shortcut tiles in the Quick Settings flyout.
pub const QUICK_SETTINGS_SHORTCUT_COUNT: u32 = 17;

// Make a long resume tick cost at most two focus/break cycles. FocusSession::tick
// still owns phase transitions and chime selection at the ends of the span.
pub fn advance_focus(session: &mut FocusSession, elapsed_secs: u64) -> FocusEvent {
    let target = session.sessions_target.max(1);
    let long_break = if session.break_minutes > 0 {
        session.long_break_minutes
    } else {
        0
    };
    let macro_cycle_secs = session
        .focus_minutes
        .saturating_mul(target)
        .saturating_add(session.break_minutes.saturating_mul(target - 1))
        .saturating_add(long_break)
        .saturating_mul(60);
    if !session.running || macro_cycle_secs == 0 || elapsed_secs <= macro_cycle_secs {
        return session.tick(elapsed_secs);
    }
    let first_event = session.tick(macro_cycle_secs);
    let left = elapsed_secs - macro_cycle_secs;
    // Leave one nonempty tail so tick handles exact phase boundaries, including zero breaks.
    let macro_cycles = (left - 1) / macro_cycle_secs;
    if macro_cycles > 0 {
        let completed_sessions = macro_cycles.saturating_mul(target);
        session.sessions_completed = session
            .sessions_completed
            .saturating_add(completed_sessions);
        session.focus_minutes_total = session
            .focus_minutes_total
            .saturating_add(session.focus_minutes.saturating_mul(completed_sessions));
        let completed_before_phase = session
            .sessions_completed
            .saturating_sub(u64::from(session.phase == FocusPhase::Break));
        session.session_number = completed_before_phase % target + 1;
    }
    let last_event = session.tick(left - macro_cycles * macro_cycle_secs);
    if first_event == FocusEvent::None {
        last_event
    } else {
        first_event
    }
}

impl WidgetRuntime {
    /// Exposes the hover coordinator's public API (already reaches it via the pub field).
    pub fn hover(&self) -> &WidgetHoverCoordinator {
        &self.hover
    }

    pub fn island_detail_row(
        label: impl Into<std::borrow::Cow<'static, str>>,
        value: impl Into<std::borrow::Cow<'static, str>>,
        progress: Option<f32>,
    ) -> IslandDetailRow {
        IslandDetailRow {
            label: label.into(),
            value: value.into(),
            progress: progress
                .filter(|p| p.is_finite())
                .map(|p| p.clamp(0.0, 1.0)),
        }
    }

    pub fn cached_ai_provider_detected(&self, provider_id: &'static str) -> bool {
        if self.is_preview() {
            return false;
        }
        const AI_DETECT_TTL: Duration = Duration::from_secs(5);
        if let Some(&(checked, detected)) = self.ai_detected_cache.borrow().get(provider_id)
            && checked.elapsed() < AI_DETECT_TTL
        {
            return detected;
        }
        let detected = telemetry::ai_provider_detected(provider_id);
        self.ai_detected_cache
            .borrow_mut()
            .insert(provider_id, (Instant::now(), detected));
        detected
    }

    pub fn cached_audio_detail(&mut self) -> (Option<String>, Option<(u32, bool)>) {
        if self.is_preview() {
            return (None, None);
        }
        // Claim a background Detail fetch without activating COM on the UI thread;
        // serve the last published snapshot immediately.
        let snap = telemetry::audio_snapshot(telemetry::AudioFetch::Detail, None);
        self.audio_detail_cache = Some(AudioDetailCache {
            checked: Instant::now(),
            out_name: snap.out_name.clone(),
            mic: snap.mic,
        });
        (snap.out_name.clone(), snap.mic)
    }

    pub fn cached_keyboard_layouts(&mut self) -> Vec<(isize, String, String)> {
        if self.is_preview() {
            return self
                .keyboard_layouts_cache
                .as_ref()
                .map_or_else(Vec::new, |cache| cache.layouts.clone());
        }
        const KB_LAYOUTS_TTL: Duration = Duration::from_secs(2);
        if let Some(ref cache) = self.keyboard_layouts_cache
            && cache.checked.elapsed() < KB_LAYOUTS_TTL
        {
            return cache.layouts.clone();
        }
        let layouts = telemetry::installed_keyboard_layouts();
        self.keyboard_layouts_cache = Some(KeyboardLayoutsCache {
            checked: Instant::now(),
            layouts: layouts.clone(),
        });
        layouts
    }

    pub fn island_detail_action(
        id: impl Into<String>,
        label: impl Into<std::borrow::Cow<'static, str>>,
        primary: bool,
    ) -> IslandDetailAction {
        IslandDetailAction {
            id: id.into(),
            label: label.into(),
            primary,
        }
    }

    pub fn build_ai_island_detail(
        &mut self,
        ai: &telemetry::AiProviderMeta,
        settings: &DockSettings,
    ) -> IslandDetailSpec {
        // The expanded card is the only consumer of the full AI payload: mark it as
        // watched so the background tick keeps it fresh, and let it go once closed.
        self.note_ai_detail_seen(ai.id);
        let snap = self
            .ai_usage
            .lock()
            .ok()
            .and_then(|g| g.providers.get(ai.id).cloned())
            .unwrap_or_default();
        let full = self.ai_full_detail(ai.id);
        let ring = resolved_ai_usage_ring(settings, ai.id);
        let ordered = order_ai_windows(&snap.windows, ring);

        let detected = snap.has_cred || self.cached_ai_provider_detected(ai.id);
        let headline = if let Some(bal) = &snap.balance_text {
            bal.clone()
        } else if let Some(w) = ordered.first() {
            format!(
                "{} · {}",
                ai_period_label(&w.label),
                format_percent(
                    (opentaskbar_design::remaining_quota_ratio(w.used) * 100.0).round() as u32
                )
            )
        } else if detected {
            loc::t(loc::Key::AiUsageConfigured).to_owned()
        } else {
            loc::t(loc::Key::AiUsageStatusSignIn).to_owned()
        };

        let subtitle = full
            .as_ref()
            .and_then(|f| f.plan.clone())
            .or_else(|| snap.plan.clone())
            .unwrap_or_else(|| ai.name.to_owned());

        let now_secs = self.now_unix_secs();
        let mut rows: Vec<IslandDetailRow> = ordered
            .iter()
            .take(4)
            .map(|w| {
                let pct = format_percent(
                    (opentaskbar_design::remaining_quota_ratio(w.used) * 100.0).round() as u32,
                );
                let reset = w.live_reset_text(now_secs);
                let val = if reset.trim().is_empty() || reset == "–" {
                    pct
                } else {
                    format!("{pct} · {reset}")
                };
                Self::island_detail_row(
                    ai_period_label(&w.label),
                    val,
                    Some(opentaskbar_design::remaining_quota_ratio(w.used)),
                )
            })
            .collect();

        if rows.is_empty()
            && let Some(bal) = &snap.balance_text
        {
            rows.push(Self::island_detail_row(
                loc::t(loc::Key::AiUsageBalance),
                bal.clone(),
                snap.credit_ratio,
            ));
        }
        if let Some(full) = &full {
            rows.extend(
                full.balance_rows.iter().map(|(label, value)| {
                    Self::island_detail_row(label.clone(), value.clone(), None)
                }),
            );
        }
        if rows.is_empty() {
            rows.push(Self::island_detail_row(
                loc::t(loc::Key::WidgetDetailStatus),
                if detected {
                    loc::t(loc::Key::AiUsageConfigured)
                } else {
                    loc::t(loc::Key::AiUsageStatusSignIn)
                },
                None,
            ));
        }
        // The card shows four rows; enabled extras replace the last ones.
        let extra = crate::insights::ai::detail_rows(self, ai.id, settings);
        rows.truncate(4_usize.saturating_sub(extra.len()).max(1));
        rows.extend(extra);
        rows.truncate(4);

        IslandDetailSpec {
            widget_id: ai.id.to_owned(),
            title: widget_name(ai.id),
            headline,
            subtitle,
            rows,
            actions: vec![
                Self::island_detail_action("refresh", loc::t(loc::Key::AiUsageRefresh), true),
                Self::island_detail_action(
                    "open_dashboard",
                    loc::t(loc::Key::AiUsageOpenDashboard),
                    false,
                ),
            ],
            has_full_flyout: widget_has_flyout(ai.id),
            stats: None,
            live: None,
            productivity: None,
            dev: None,
            empty: None,
        }
    }

    pub fn build_analytics_island_detail(
        &self,
        analytics: &telemetry::AnalyticsProviderMeta,
        settings: &DockSettings,
    ) -> IslandDetailSpec {
        let snap = self
            .analytics
            .lock()
            .ok()
            .map(|cache| cache.snapshot(analytics.id))
            .unwrap_or_default();
        let configured = if self.is_preview() {
            snap.primary_count.is_some()
        } else {
            telemetry::analytics_is_configured(analytics.id, settings)
        };
        let period = loc::t(analytics.period_key);
        let metric = loc::t(analytics.primary_metric_key);

        let headline = if let Some(count) = snap.primary_count {
            let compact = crate::format::compact_count(count);
            match snap.trend_pct.and_then(telemetry::format_trend_pct) {
                Some(trend) => format!("{compact} · {trend}"),
                None => compact,
            }
        } else if !configured {
            "–".to_owned()
        } else if snap.loading {
            "…".to_owned()
        } else {
            "–".to_owned()
        };

        let subtitle = if analytics.requires_site_id {
            let site = telemetry::plausible_site_id(settings);
            if site.is_empty() {
                loc::t(loc::Key::AnalyticsSiteMissing).to_owned()
            } else {
                format!("{site} · {period}")
            }
        } else {
            format!("{} · {period}", analytics.name)
        };

        let mut rows = Vec::new();
        if let Some(count) = snap.primary_count {
            rows.push(Self::island_detail_row(
                format!("{metric} ({period})"),
                telemetry::format_exact_count(count),
                None,
            ));
            if let Some(secondary) = snap.secondary_count {
                let pv_val = match snap
                    .secondary_trend_pct
                    .and_then(telemetry::format_trend_pct)
                {
                    Some(trend) => {
                        format!("{} ({trend})", telemetry::format_exact_count(secondary))
                    }
                    None => telemetry::format_exact_count(secondary),
                };
                rows.push(Self::island_detail_row(
                    loc::t(loc::Key::AnalyticsPageviews),
                    pv_val,
                    None,
                ));
            }
            if let Some(trend) = snap.trend_pct.and_then(telemetry::format_trend_pct) {
                rows.push(Self::island_detail_row(
                    loc::t(loc::Key::AnalyticsTrend),
                    trend,
                    None,
                ));
            }
            if !snap.daily.is_empty() {
                let max_day = snap.daily.iter().map(|p| p.count).max().unwrap_or(1).max(1);
                for point in snap
                    .daily
                    .iter()
                    .rev()
                    .take(4usize.saturating_sub(rows.len()))
                {
                    rows.push(Self::island_detail_row(
                        point.date.clone(),
                        telemetry::format_exact_count(point.count),
                        Some((point.count as f32 / max_day as f32).clamp(0.0, 1.0)),
                    ));
                }
            }
        } else {
            let status = if !self.is_preview() && !telemetry::analytics_has_api_key(analytics.id) {
                loc::t(loc::Key::AnalyticsApiKeyMissing)
            } else if self.is_preview() {
                loc::t(loc::Key::AnalyticsStatusUnavailable)
            } else if analytics.requires_site_id
                && telemetry::plausible_site_id(settings).is_empty()
            {
                loc::t(loc::Key::AnalyticsSiteMissing)
            } else if snap.loading {
                loc::t(loc::Key::AiUsageStatusLoading)
            } else if let Some(err) = snap.error {
                loc::t(err.status_key())
            } else {
                loc::t(loc::Key::AnalyticsStatusUnavailable)
            };
            rows.push(Self::island_detail_row(
                loc::t(loc::Key::WidgetDetailStatus),
                status,
                None,
            ));
        }
        rows.truncate(4);

        let actions = if configured {
            vec![
                Self::island_detail_action("refresh", loc::t(loc::Key::AiUsageRefresh), true),
                Self::island_detail_action(
                    "open_dashboard",
                    loc::t(loc::Key::AiUsageOpenDashboard),
                    false,
                ),
            ]
        } else {
            vec![
                Self::island_detail_action("open_settings", loc::t(loc::Key::Settings), true),
                Self::island_detail_action(
                    "open_dashboard",
                    loc::t(loc::Key::AiUsageOpenDashboard),
                    false,
                ),
            ]
        };

        let dev_icon = match analytics.id {
            "dev_plausible" => IslandDevIcon::Plausible,
            "dev_datafast" => IslandDevIcon::DataFast,
            _ => IslandDevIcon::Dub,
        };
        let trend_text = snap
            .primary_count
            .and_then(|_| snap.trend_pct.and_then(telemetry::format_trend_pct));
        let trend_positive = snap
            .primary_count
            .and_then(|_| telemetry::trend_is_positive(snap.trend_pct))
            .unwrap_or(false);
        let dev_meta = match &trend_text {
            Some(trend) => format!("{trend} · {period}"),
            None => period.to_owned(),
        };
        let dev_cells = if let Some(count) = snap.primary_count {
            let mut cells = vec![IslandDevStatCell {
                value: telemetry::format_exact_count(count),
                label: metric.to_owned(),
                accent_positive: false,
            }];
            if let Some(secondary) = snap.secondary_count {
                cells.push(IslandDevStatCell {
                    value: telemetry::format_exact_count(secondary),
                    label: loc::t(loc::Key::AnalyticsPageviews).to_owned(),
                    accent_positive: false,
                });
            } else if !snap.daily.is_empty() {
                let sum: u64 = snap.daily.iter().map(|p| p.count).sum();
                let avg = sum / snap.daily.len() as u64;
                cells.push(IslandDevStatCell {
                    value: telemetry::format_exact_count(avg),
                    label: loc::t(loc::Key::AnalyticsDailyAverage).to_owned(),
                    accent_positive: false,
                });
            }
            if let Some(peak) = snap.daily.iter().map(|p| p.count).max() {
                cells.push(IslandDevStatCell {
                    value: telemetry::format_exact_count(peak),
                    label: loc::t(loc::Key::AnalyticsPeakDay).to_owned(),
                    accent_positive: false,
                });
            }
            cells
        } else {
            vec![IslandDevStatCell {
                value: rows
                    .first()
                    .map_or_else(|| "–".to_owned(), |r| r.value.clone().into_owned()),
                label: loc::t(loc::Key::WidgetDetailStatus).to_owned(),
                accent_positive: false,
            }]
        };
        let sparkline = if snap.daily.len() >= 2 {
            let max_v = snap.daily.iter().map(|p| p.count).max().unwrap_or(1).max(1) as f32;
            Some(
                snap.daily
                    .iter()
                    .map(|p| (p.count as f32 / max_v).clamp(0.0, 1.0))
                    .collect(),
            )
        } else {
            None
        };
        let dev = IslandDevDetail {
            icon: dev_icon,
            title: analytics.name.to_owned(),
            meta: dev_meta,
            meta_positive: trend_positive,
            body: IslandDevBody::StatGrid {
                columns: dev_cells.len().clamp(1, 3) as u8,
                boxed: false,
                cells: dev_cells,
                progress: None,
                sparkline,
            },
        };

        // Without a count there is nothing to chart: the status is the whole card.
        let empty = snap
            .primary_count
            .is_none()
            .then(|| crate::IslandEmptyState {
                glyph: "\u{E9D2}",
                message: rows
                    .first()
                    .map_or_else(String::new, |r| r.value.clone().into_owned()),
                caption: String::new(),
                meta: period.to_owned(),
            });

        IslandDetailSpec {
            widget_id: analytics.id.to_owned(),
            title: widget_name(analytics.id),
            headline,
            subtitle,
            rows,
            actions,
            has_full_flyout: widget_has_flyout(analytics.id),
            stats: None,
            live: None,
            productivity: None,
            dev: empty.is_none().then_some(dev),
            empty,
        }
    }

    /// Expands `"email"` into per-account Dynamic Island pages (`"email:0"`, `"email:1"`, ...)
    /// when multiple email accounts are connected.
    pub fn expand_email_pages(&self, widget_ids: &[String]) -> Vec<String> {
        let display = email_activity_display_from_shared(&self.email_activity);
        email::expand_email_island_pages(widget_ids, &display.accounts)
    }

    /// Builds the dedicated Pack 7 expanded Dynamic Island detail payload when `widget_id`
    /// is one of `email` (or `email:<idx>`), `todo`, `filedrop`, `keyboard`, or `screenshot`.
    pub fn pack7_island_detail(
        &mut self,
        widget_id: &str,
        settings: &DockSettings,
    ) -> Option<crate::IslandPack7Detail> {
        use crate::{
            IslandEmailDetail, IslandEmailRow, IslandFileDropDetail, IslandFileTile,
            IslandKeyboardDetail, IslandKeyboardRow, IslandPack7Detail, IslandScreenshotDetail,
            IslandTodoDetail, IslandTodoRow,
        };

        let id = if email::is_email_widget_id(widget_id) {
            "email"
        } else {
            canonical_widget_id(widget_id)
        };
        match id {
            "email" => {
                let display = email_activity_display_from_shared(&self.email_activity);
                let account = email::email_account_for_page(&display, widget_id);
                let signed_out = email::email_page_needs_auth(&display, account);
                let provider =
                    account.map_or(telemetry::EmailProvider::Generic, |acct| acct.provider);
                let provider_name = match provider {
                    telemetry::EmailProvider::Gmail => "Gmail".to_owned(),
                    telemetry::EmailProvider::Outlook => "Outlook".to_owned(),
                    telemetry::EmailProvider::Generic => loc::t(loc::Key::WidgetEmail).to_owned(),
                };
                let address = if signed_out {
                    loc::t(loc::Key::EmailNotSignedIn).to_owned()
                } else {
                    account.map(|a| a.address.clone()).unwrap_or_default()
                };
                let unread_count =
                    account.and_then(|acct| acct.unread_count.filter(|_| !acct.stale));
                let mut rows = Vec::new();
                if !signed_out && let Some(acct) = account {
                    rows.push(IslandEmailRow {
                        sender: acct.address.clone(),
                        subject: email::email_unread_text(acct),
                        time_label: loc::t(loc::Key::EmailInboxFolder).to_owned(),
                        unread: unread_count.is_some_and(|count| count > 0),
                        initials: email::email_avatar_initials(&acct.address),
                        avatar_rgb: email::email_avatar_color(&acct.address),
                    });
                }
                Some(IslandPack7Detail::Email(IslandEmailDetail {
                    provider,
                    provider_name,
                    address,
                    unread_count,
                    signed_out,
                    setup_title: loc::t(loc::Key::EmailNotConnectedTitle).to_owned(),
                    setup_message: loc::t(loc::Key::EmailSetupDescription).to_owned(),
                    setup_button: loc::t(loc::Key::EmailGoToSettings).to_owned(),
                    rows,
                    folder_label: loc::t(loc::Key::EmailInboxFolder).to_owned(),
                    open_inbox_label: loc::t(loc::Key::EmailOpenInbox).to_owned(),
                    refresh_label: loc::t(loc::Key::AiUsageRefresh).to_owned(),
                }))
            }
            "todo" => {
                let (tasks, remaining) = self.local_widget_store.lock().map_or_else(
                    |_| (Vec::new(), 0usize),
                    |store| {
                        let all = store
                            .data()
                            .map(local_widgets::ordered_tasks)
                            .unwrap_or_default();
                        let remaining = all.iter().filter(|t| !t.completed).count();
                        let rows = all
                            .into_iter()
                            .take(4)
                            .map(|t| IslandTodoRow {
                                id: t.id,
                                title: t.title.clone(),
                                completed: t.completed,
                            })
                            .collect();
                        (rows, remaining)
                    },
                );
                let remaining_label = if remaining == 0 {
                    loc::t(loc::Key::TodoAllClear).to_owned()
                } else {
                    loc::t(loc::Key::TodoRemainingCount.arg(&remaining.to_string()))
                };
                Some(IslandPack7Detail::Todo(IslandTodoDetail {
                    title: loc::t(loc::Key::WidgetTodo).to_owned(),
                    remaining_label,
                    tasks,
                    placeholder: loc::t(loc::Key::TodoAddPlaceholder).to_owned(),
                    submit_label: loc::t(loc::Key::TodoAddEnter).to_owned(),
                    empty_label: loc::t(loc::Key::TodoEmpty).to_owned(),
                }))
            }
            "filedrop" => {
                let (files, total) = self.local_widget_store.lock().map_or_else(
                    |_| (Vec::new(), 0usize),
                    |store| {
                        let entries = store
                            .data()
                            .map(local_widgets::ordered_file_drop_entries)
                            .unwrap_or_default();
                        let total = entries.len();
                        let tiles = entries
                            .into_iter()
                            .take(3)
                            .enumerate()
                            .map(|(index, entry)| {
                                let path = std::path::Path::new(&entry.path);
                                let name = path
                                    .file_name()
                                    .map(|n| n.to_string_lossy().into_owned())
                                    .filter(|s| !s.is_empty())
                                    .unwrap_or_else(|| entry.path.clone());
                                let ext = path
                                    .extension()
                                    .and_then(|s| s.to_str())
                                    .map(str::to_ascii_lowercase)
                                    .unwrap_or_default();
                                let (ext_badge, badge_rgb) = match ext.as_str() {
                                    "pdf" => ("PDF".to_owned(), (0xd6, 0x45, 0x45)),
                                    "png" => ("PNG".to_owned(), (0x23, 0x87, 0x4a)),
                                    "jpg" | "jpeg" => ("JPG".to_owned(), (0x23, 0x87, 0x4a)),
                                    "zip" | "7z" | "rar" => ("ZIP".to_owned(), (0xb4, 0x58, 0x2a)),
                                    "md" => ("MD".to_owned(), (0x5b, 0x61, 0x6d)),
                                    "txt" => ("TXT".to_owned(), (0x5b, 0x61, 0x6d)),
                                    other if !other.is_empty() => (
                                        other
                                            .chars()
                                            .take(3)
                                            .collect::<String>()
                                            .to_ascii_uppercase(),
                                        (0x6b, 0x72, 0x80),
                                    ),
                                    _ => ("FILE".to_owned(), (0x6b, 0x72, 0x80)),
                                };
                                let size_label = ext_badge.clone();
                                IslandFileTile {
                                    id: entry.id,
                                    thumbnail: if self.is_preview() {
                                        None
                                    } else {
                                        opentaskbar_ui::file_thumbnail::request(entry, None)
                                    },
                                    index,
                                    name,
                                    size_label,
                                    ext_badge,
                                    badge_rgb,
                                }
                            })
                            .collect();
                        (tiles, total)
                    },
                );
                let [title, clear_label, drop_hint, empty_label] = loc::t([
                    loc::Key::WidgetFileDrop,
                    loc::Key::FileDropClear,
                    loc::Key::FileDropDropHere,
                    loc::Key::FileDropEmpty,
                ]);
                let count_label = if total == 0 {
                    empty_label.to_owned()
                } else {
                    loc::t("FileDropCount".count(total as i64))
                };
                Some(IslandPack7Detail::FileDrop(IslandFileDropDetail {
                    title,
                    count_label,
                    clear_label,
                    drop_hint,
                    empty_label,
                    files,
                }))
            }
            "keyboard" => {
                let active_code = self.current_keyboard_code();
                let active_lookup_code = telemetry::keyboard_layout_lookup_code(&active_code);
                let active_hkl = if self.is_preview() {
                    0
                } else {
                    telemetry::active_keyboard_hkl(self.keyboard_target_hwnd)
                };
                let layouts = self.cached_keyboard_layouts();
                let mut rows: Vec<IslandKeyboardRow> = layouts
                    .into_iter()
                    .take(4)
                    .map(|(hkl, code, display_name)| IslandKeyboardRow {
                        active: (active_hkl != 0 && hkl == active_hkl)
                            || code == active_lookup_code,
                        hkl,
                        code,
                        display_name,
                    })
                    .collect();
                if rows.is_empty() {
                    let display_name = active_lookup_code.to_owned();
                    rows.push(IslandKeyboardRow {
                        hkl: active_hkl,
                        code: active_code,
                        display_name,
                        active: true,
                    });
                }
                Some(IslandPack7Detail::Keyboard(IslandKeyboardDetail {
                    title: loc::t(loc::Key::WidgetKeyboardLayout).to_owned(),
                    rows,
                }))
            }
            "screenshot" => {
                let _ = settings;
                let [title, region, window, fullscreen, copy_label, folder_label] = loc::t([
                    loc::Key::WidgetScreenshot,
                    loc::Key::ScreenshotModeRegion,
                    loc::Key::ScreenshotModeWindow,
                    loc::Key::ScreenshotModeFullscreen,
                    loc::Key::ScreenshotCopy,
                    loc::Key::ScreenshotFolder,
                ]);
                Some(IslandPack7Detail::Screenshot(IslandScreenshotDetail {
                    title,
                    modes: [region, window, fullscreen],
                    last_filename: widget_screenshot::last_screenshot_filename(),
                    copy_label,
                    folder_label,
                }))
            }
            _ => None,
        }
    }

    /// Universal Dynamic Island expanded detail spec for every built-in and custom widget.
    pub fn island_detail_spec(
        &mut self,
        widget_id: &str,
        settings: &DockSettings,
    ) -> IslandDetailSpec {
        let canonical = if custom_widgets::is_custom(widget_id) {
            widget_id.to_owned()
        } else if email::is_email_widget_id(widget_id) {
            "email".to_owned()
        } else {
            canonical_widget_id(widget_id).to_owned()
        };
        let id = canonical.as_str();
        let title = widget_name(id);
        let has_full_flyout = widget_has_flyout(id);
        fn row(
            l: impl Into<std::borrow::Cow<'static, str>>,
            v: impl Into<std::borrow::Cow<'static, str>>,
            r: Option<f32>,
        ) -> IslandDetailRow {
            WidgetRuntime::island_detail_row(l, v, r)
        }
        fn act(
            id: impl Into<String>,
            label: impl Into<std::borrow::Cow<'static, str>>,
            primary: bool,
        ) -> IslandDetailAction {
            WidgetRuntime::island_detail_action(id, label, primary)
        }
        let dash_or = |s: &str| {
            if s.is_empty() {
                "–".to_owned()
            } else {
                s.to_owned()
            }
        };
        let run_label = |running: bool| {
            loc::t(if running {
                "WidgetDetailRunning"
            } else {
                "WidgetDetailPaused"
            })
            .to_owned()
        };
        let vol_label = |vol: u32, muted: bool| {
            if muted {
                loc::t(loc::Key::AudioMuted).to_owned()
            } else {
                format_percent(vol)
            }
        };
        // An unconfigured widget cannot refresh; its first action opens Settings instead.
        let refresh_or_setup = |unconfigured: bool| {
            vec![if unconfigured {
                act("open_settings", loc::t(loc::Key::Settings), true)
            } else {
                act("refresh", loc::t(loc::Key::AiUsageRefresh), true)
            }]
        };
        let make_spec = |headline, subtitle, rows, actions| IslandDetailSpec {
            widget_id: canonical.clone(),
            title: title.clone(),
            headline,
            subtitle,
            rows,
            actions,
            has_full_flyout,
            stats: None,
            live: None,
            productivity: None,
            dev: None,
            empty: None,
        };

        if let Some(widget) = telemetry::DeveloperWidget::from_id(id) {
            if self.is_preview()
                && let Some(data) = self.preview_dev_data.as_ref().and_then(|m| m.get(&widget))
            {
                return super::developer::island_from_data(widget, Some(data), None);
            }
            return super::developer::island(widget, settings);
        }
        if custom_widgets::is_custom(id) {
            let chip = custom_widgets::chip(id);
            let details = custom_widgets::details(id);
            let headline = chip.as_ref().map_or_else(
                || {
                    if custom_widgets::error(id).is_some() {
                        "–".to_owned()
                    } else {
                        "…".to_owned()
                    }
                },
                |c| c.value.clone(),
            );
            let subtitle = chip.as_ref().map_or_else(
                || {
                    custom_widgets::error(id)
                        .unwrap_or_else(|| loc::t(loc::Key::AiUsageStatusLoading).to_owned())
                },
                |c| c.label.clone(),
            );
            let mut rows: Vec<IslandDetailRow> = details
                .into_iter()
                .take(4)
                .map(|(k, v)| row(k, v, None))
                .collect();
            if rows.is_empty() {
                rows.push(row(
                    loc::t(loc::Key::WidgetDetailStatus),
                    headline.clone(),
                    chip.and_then(|c| c.ratio),
                ));
            }
            return make_spec(
                headline,
                subtitle,
                rows,
                vec![act("refresh", loc::t(loc::Key::AiUsageRefresh), false)],
            );
        }

        if let Some(ai) = telemetry::ai_provider_meta(id) {
            return self.build_ai_island_detail(ai, settings);
        }
        if let Some(analytics) = telemetry::analytics_provider_meta(id) {
            return self.build_analytics_island_detail(analytics, settings);
        }
        if id == "prayer" {
            let configured = self.prayer_chip_location(widget_id, settings).is_some();
            let actions = vec![act(
                "refresh",
                loc::t(if configured {
                    "AiUsageRefresh"
                } else {
                    "PrayerChooseCity"
                }),
                true,
            )];
            if let Some(moment) = self.prayer_moment_for(widget_id, settings)
                && let Some(cache) = self.prayer_cache_for(widget_id, settings)
            {
                let day = &cache.days[moment.next_day_index];
                let time = |p| {
                    let (utc, o) = day.event(p);
                    telemetry::format_prayer_time(utc, o, settings.clock_24_hour)
                };
                return make_spec(
                    time(moment.next),
                    format!(
                        "{} · {}",
                        loc::t(loc::Key::PrayerNext),
                        moment.next.localized()
                    ),
                    telemetry::PrayerPeriod::ALL
                        .into_iter()
                        .map(|p| row(p.localized(), time(p), None))
                        .collect(),
                    actions,
                );
            }
            return make_spec(
                "–".to_owned(),
                loc::t(if !configured {
                    "PrayerChooseCity"
                } else if self.prayer_fetching_for(widget_id, settings) {
                    "PrayerStatusFetching"
                } else {
                    "PrayerUnavailable"
                })
                .to_owned(),
                vec![],
                actions,
            );
        }
        if let Some((spec, _)) = self.island_quotes(id, settings) {
            return spec;
        }

        let mut spec = match id {
            "clock" => {
                let info = self.local_clock_info();
                let (time, date) = telemetry::format_clock(&info, settings);
                let (day, _, _, left) = self.day_progress_metrics();
                let date_val = if date.is_empty() {
                    info.short_date.clone()
                } else {
                    date
                };
                let mut rows = vec![
                    row(loc::t(loc::Key::Today), date_val, None),
                    row(
                        loc::t(loc::Key::WidgetDetailDay),
                        format!("{} · {}", info.tz_name, info.tz_label),
                        None,
                    ),
                    row(
                        loc::t(loc::Key::DayProgressDay),
                        format!(
                            "{} · {}",
                            day_progress_percent_text(day),
                            loc::t(loc::Key::DayProgressRemaining.arg(&left.to_string()))
                        ),
                        Some(day),
                    ),
                ];
                let today = (info.year, info.month, info.day);
                for entry in self
                    .reminders
                    .book()
                    .on_day(today)
                    .take(4usize.saturating_sub(rows.len()))
                {
                    let label = match entry.kind {
                        reminders::EntryKind::Note => loc::t(loc::Key::CalendarDayNote).to_owned(),
                        reminders::EntryKind::Reminder => {
                            format::time_of_day_text(entry.at.minute, settings.clock_24_hour)
                        }
                    };
                    rows.push(row(label, entry.text.clone(), None));
                }
                rows.truncate(4);
                // The card's gear opens the full calendar and reminder editor.
                make_spec(
                    time,
                    info.full_date,
                    rows,
                    vec![act(
                        "open_flyout",
                        loc::t(loc::Key::WidgetOpenDetails),
                        false,
                    )],
                )
            }
            "worldclock" => {
                let times = if let Some(clock) = self.preview_clock {
                    let sample = clock.clock_sample();
                    telemetry::tracked_world_cities(settings)
                        .into_iter()
                        .map(|city| sample.city_time(city))
                        .collect()
                } else {
                    telemetry::live_tracked_city_times(settings)
                };
                let active = self.worldclock_chip_city(widget_id, settings);
                let active_time = times
                    .iter()
                    .find(|t| t.city.id == active.id)
                    .or_else(|| times.first());
                let headline = active_time.map_or_else(
                    || "–".to_owned(),
                    |t| {
                        format!(
                            "{} · {}",
                            t.city.code,
                            t.formatted_time(settings.clock_24_hour)
                        )
                    },
                );
                let subtitle = active_time.map_or_else(
                    || widget_name("worldclock"),
                    |t| {
                        format!(
                            "{} · {} · {}",
                            t.city.name,
                            t.relative_day.localized(),
                            t.utc_offset_label()
                        )
                    },
                );
                let rows = times
                    .iter()
                    .take(4)
                    .map(|t| {
                        row(
                            format!("{} ({})", t.city.name, t.utc_offset_label()),
                            t.formatted_time(settings.clock_24_hour),
                            None,
                        )
                    })
                    .collect();
                make_spec(headline, subtitle, rows, Vec::new())
            }
            "weather" => {
                let snap = self.weather_snapshot_for_widget(widget_id, settings);
                let (temp, feels, range) = weather_display(&snap, settings);
                let city = if snap.city.is_empty() {
                    settings
                        .weather_city_for_widget(widget_id)
                        .unwrap_or_default()
                } else {
                    snap.city.clone()
                };
                let cond = if snap.condition.is_empty() {
                    loc::t(loc::Key::WeatherUnavailable).to_owned()
                } else {
                    snap.condition.clone()
                };
                let wind = snap.formatted_wind(weather_unit(settings));
                make_spec(
                    if snap.temp_c.is_empty() {
                        "–".to_owned()
                    } else {
                        temp
                    },
                    if city.is_empty() {
                        cond
                    } else {
                        format!("{city} · {cond}")
                    },
                    vec![
                        row(
                            loc::t(loc::Key::FeelsLikeLabel),
                            if snap.feels_like.is_empty() {
                                "–".to_owned()
                            } else {
                                feels
                            },
                            None,
                        ),
                        row(
                            loc::t(loc::Key::WeatherHumidity),
                            dash_or(&snap.humidity),
                            None,
                        ),
                        row(loc::t(loc::Key::WeatherWind), dash_or(&wind), None),
                        row(loc::t(loc::Key::WeatherToday), dash_or(&range), None),
                    ],
                    vec![act("refresh", loc::t(loc::Key::AiUsageRefresh), true)],
                )
            }
            "gitstatus" => {
                let display = self.git_status_display_for_id(widget_id);
                // Without a repository the body states why; the header keeps the widget name.
                let headline = display
                    .branch
                    .clone()
                    .or_else(|| display.repository_name.clone())
                    .unwrap_or_else(|| title.clone());
                let mut rows = Vec::new();
                if let Some(branch) = &display.branch {
                    rows.push(row(loc::t(loc::Key::GitStatusBranch), branch.clone(), None));
                }
                if let (Some(ahead), Some(behind)) = (display.ahead, display.behind) {
                    rows.push(row(
                        loc::t(loc::Key::GitStatusSync),
                        format!("↑{ahead} · ↓{behind}"),
                        None,
                    ));
                }
                if let Some(changed_files) = display.changed_files {
                    rows.push(row(
                        loc::t(loc::Key::GitStatusChanges),
                        if changed_files == 0 {
                            loc::t(loc::Key::GitStatusClean).to_owned()
                        } else {
                            loc::t(loc::Key::GitStatusChangedFiles.arg(&changed_files.to_string()))
                        },
                        None,
                    ));
                }
                if let Some(commit_sha) = &display.last_commit_sha {
                    rows.push(row(
                        loc::t(loc::Key::GitStatusLastCommit),
                        commit_sha.clone(),
                        None,
                    ));
                }
                if let Some(subject) = display.last_commit_subject {
                    rows.push(row(loc::t(loc::Key::GitStatusCommitSubject), subject, None));
                }
                if rows.is_empty() {
                    rows.push(row(
                        loc::t(loc::Key::WidgetDetailState),
                        loc::t(display.state_key),
                        None,
                    ));
                }
                let mut spec = make_spec(
                    headline.clone(),
                    display
                        .repository_name
                        .clone()
                        .unwrap_or_else(|| loc::t(display.state_key).to_owned()),
                    rows,
                    refresh_or_setup(
                        Self::git_status_path_for_id(settings, widget_id)
                            .trim()
                            .is_empty(),
                    ),
                );
                let mut cells = Vec::new();
                if let Some(changed_files) = display.changed_files {
                    cells.push(IslandDevStatCell {
                        value: if changed_files == 0 {
                            loc::t(loc::Key::GitStatusClean).to_owned()
                        } else {
                            loc::t(loc::Key::GitStatusChangedFiles.arg(&changed_files.to_string()))
                        },
                        label: loc::t(loc::Key::GitStatusChanges).to_owned(),
                        accent_positive: changed_files == 0,
                    });
                }
                if let (Some(ahead), Some(behind)) = (display.ahead, display.behind) {
                    cells.push(IslandDevStatCell {
                        value: format!("↑{ahead} · ↓{behind}"),
                        label: loc::t(loc::Key::GitStatusSync).to_owned(),
                        accent_positive: false,
                    });
                }
                if let Some(commit_sha) = &display.last_commit_sha {
                    cells.push(IslandDevStatCell {
                        value: commit_sha.clone(),
                        label: loc::t(loc::Key::GitStatusLastCommit).to_owned(),
                        accent_positive: false,
                    });
                }
                if cells.is_empty() {
                    cells.push(IslandDevStatCell {
                        value: loc::t(display.state_key).to_owned(),
                        label: loc::t(loc::Key::WidgetDetailState).to_owned(),
                        accent_positive: false,
                    });
                }
                spec.dev = Some(IslandDevDetail {
                    icon: IslandDevIcon::GitBranch,
                    title: headline,
                    meta: display.repository_name.clone().unwrap_or_default(),
                    meta_positive: false,
                    body: IslandDevBody::StatGrid {
                        columns: cells.len().clamp(1, 3) as u8,
                        boxed: false,
                        cells,
                        progress: None,
                        sparkline: None,
                    },
                });
                spec
            }
            "githubactivity" => {
                let display = self.github_activity_display_for_id(widget_id);
                let headline = display.repository.clone().unwrap_or_else(|| title.clone());
                let mut rows = Vec::new();
                if let Some(account) = &display.account_login {
                    rows.push(row(
                        loc::t(loc::Key::GitHubActivityAccount),
                        format!("@{account}"),
                        None,
                    ));
                }
                if let Some(count) = display.open_pull_requests {
                    rows.push(row(
                        loc::t(loc::Key::GitHubActivityPullRequests),
                        count.to_string(),
                        None,
                    ));
                }
                if let Some(count) = display.open_issues {
                    rows.push(row(
                        loc::t(loc::Key::GitHubActivityIssues),
                        count.to_string(),
                        None,
                    ));
                }
                if let Some(count) = display.reviews_requested {
                    rows.push(row(
                        loc::t(loc::Key::GitHubActivityReviews),
                        count.to_string(),
                        None,
                    ));
                }
                if let Some(workflow) = &display.latest_workflow {
                    rows.push(row(
                        workflow.title.clone(),
                        loc::t(workflow.status_key),
                        None,
                    ));
                }
                if display.stale || display.open_pull_requests.is_none() {
                    rows.push(row(
                        loc::t(loc::Key::WidgetDetailState),
                        loc::t(display.state_key),
                        None,
                    ));
                }
                let mut spec = make_spec(
                    headline.clone(),
                    loc::t(loc::Key::WidgetGitHubActivity).to_owned(),
                    rows,
                    refresh_or_setup(display.state_key == "GitHubActivityTokenMissing"),
                );
                let workflow_meta = display
                    .latest_workflow
                    .as_ref()
                    .map(|wf| loc::t(wf.status_key).to_owned())
                    .unwrap_or_default();
                let workflow_ok = display
                    .latest_workflow
                    .as_ref()
                    .is_some_and(|wf| wf.status_key == "GitHubActivityWorkflowPassed");
                let body = if let (Some(pr_count), Some(issue_count), Some(review_count)) = (
                    display.open_pull_requests,
                    display.open_issues,
                    display.reviews_requested,
                ) {
                    let columns = vec![
                        IslandGitHubColumn {
                            label: loc::t(loc::Key::GitHubActivityPullRequests).to_owned(),
                            count: pr_count,
                            items: display
                                .pull_requests
                                .iter()
                                .take(telemetry::GITHUB_MAX_ITEMS_PER_COLUMN)
                                .cloned()
                                .collect(),
                        },
                        IslandGitHubColumn {
                            label: loc::t(loc::Key::GitHubActivityIssues).to_owned(),
                            count: issue_count,
                            items: display
                                .issues
                                .iter()
                                .take(telemetry::GITHUB_MAX_ITEMS_PER_COLUMN)
                                .cloned()
                                .collect(),
                        },
                        IslandGitHubColumn {
                            label: loc::t(loc::Key::GitHubActivityReviews).to_owned(),
                            count: review_count,
                            items: display
                                .reviews
                                .iter()
                                .take(telemetry::GITHUB_MAX_ITEMS_PER_COLUMN)
                                .cloned()
                                .collect(),
                        },
                    ];
                    let item_tooltip = loc::t(loc::Key::GitHubActivityOpenItemTooltip);
                    for (col_idx, column) in columns.iter().enumerate() {
                        for item_idx in 0..column.items.len() {
                            spec.actions.push(IslandDetailAction {
                                id: format!("open_item:{col_idx}:{item_idx}"),
                                label: std::borrow::Cow::Borrowed(item_tooltip),
                                primary: false,
                            });
                        }
                    }
                    IslandDevBody::GitHubColumns { columns }
                } else {
                    IslandDevBody::StatGrid {
                        columns: 1,
                        boxed: false,
                        cells: vec![IslandDevStatCell {
                            value: loc::t(display.state_key).to_owned(),
                            label: loc::t(loc::Key::WidgetDetailState).to_owned(),
                            accent_positive: false,
                        }],
                        progress: None,
                        sparkline: None,
                    }
                };
                spec.dev = Some(IslandDevDetail {
                    icon: IslandDevIcon::GitHub,
                    title: headline,
                    meta: workflow_meta,
                    meta_positive: workflow_ok,
                    body,
                });
                spec
            }
            "email" => {
                let display = email_activity_display_from_shared(&self.email_activity);
                let account = email::email_account_for_page(&display, widget_id);
                let signed_out = email::email_page_needs_auth(&display, account);
                let headline = if signed_out {
                    loc::t(loc::Key::EmailNotConnectedTitle).to_owned()
                } else {
                    account.map_or_else(
                        || loc::t(display.state_key).to_owned(),
                        email::email_unread_text,
                    )
                };
                let subtitle = if signed_out {
                    loc::t(loc::Key::EmailSetupDescription).to_owned()
                } else {
                    account.map_or_else(
                        || loc::t(display.state_key).to_owned(),
                        |acct| acct.address.clone(),
                    )
                };
                let rows = if signed_out {
                    vec![row(
                        loc::t(loc::Key::WidgetDetailState),
                        loc::t(loc::Key::EmailNotConnectedTitle),
                        None,
                    )]
                } else if let Some(acct) = account {
                    vec![row(acct.address.clone(), email_account_value(acct), None)]
                } else {
                    Vec::new()
                };
                let actions = if signed_out {
                    vec![act("configure", loc::t(loc::Key::EmailGoToSettings), true)]
                } else {
                    vec![
                        act("openinbox", loc::t(loc::Key::EmailOpenInbox), false),
                        act("refresh", loc::t(loc::Key::AiUsageRefresh), true),
                    ]
                };
                make_spec(headline, subtitle, rows, actions)
            }
            "dayprogress" | "weekprogress" | "monthprogress" | "yearprogress" => {
                let detail = self.day_progress_detail();
                let (headline, subtitle) = match id {
                    "weekprogress" => (
                        day_progress_percent_text(detail.week_ratio),
                        loc::t(
                            loc::Key::PeriodProgressRemainingDays
                                .arg(&detail.week_remaining_days().to_string()),
                        ),
                    ),
                    "monthprogress" => (
                        day_progress_percent_text(detail.month_ratio),
                        loc::t(
                            loc::Key::PeriodProgressRemainingDays
                                .arg(&detail.month_remaining_days().to_string()),
                        ),
                    ),
                    "yearprogress" => (
                        day_progress_percent_text(detail.year_ratio),
                        loc::t(
                            loc::Key::PeriodProgressRemainingDays
                                .arg(&detail.year_remaining_days().to_string()),
                        ),
                    ),
                    _ => (
                        day_progress_percent_text(detail.day_ratio),
                        loc::t(
                            loc::Key::DayProgressRemaining.arg(&detail.remaining_hours.to_string()),
                        ),
                    ),
                };
                make_spec(
                    headline,
                    subtitle,
                    vec![
                        row(
                            loc::t(loc::Key::DayProgressDay),
                            day_progress_percent_text(detail.day_ratio),
                            Some(detail.day_ratio),
                        ),
                        row(
                            loc::t(loc::Key::DayProgressWeek),
                            day_progress_percent_text(detail.week_ratio),
                            Some(detail.week_ratio),
                        ),
                        row(
                            loc::t(loc::Key::DayProgressMonth),
                            day_progress_percent_text(detail.month_ratio),
                            Some(detail.month_ratio),
                        ),
                        row(
                            loc::t(loc::Key::DayProgressYear),
                            day_progress_percent_text(detail.year_ratio),
                            Some(detail.year_ratio),
                        ),
                    ],
                    Vec::new(),
                )
            }
            "stopwatch" => {
                let state = run_label(self.stopwatch_running);
                let mut rows = vec![row(
                    loc::t(loc::Key::WidgetDetailState),
                    state.clone(),
                    None,
                )];
                if self.stopwatch_laps.is_empty() {
                    rows.push(row(
                        loc::t(loc::Key::StopwatchLap),
                        loc::t(loc::Key::StopwatchNoLaps),
                        None,
                    ));
                } else {
                    for (i, &(secs, cs)) in self.stopwatch_laps.iter().rev().take(3).enumerate() {
                        let num = self.stopwatch_laps.len() - i;
                        rows.push(row(
                            format!("{} #{num:02}", loc::t(loc::Key::StopwatchLap)),
                            format_mm_ss_cs(secs, cs),
                            None,
                        ));
                    }
                }
                make_spec(
                    format_mm_ss_cs(self.stopwatch_secs, self.stopwatch_cs),
                    state,
                    rows,
                    vec![
                        act(
                            "toggle",
                            loc::t(if self.stopwatch_running {
                                "TimedWidgetPause"
                            } else {
                                "TimedWidgetStart"
                            }),
                            true,
                        ),
                        act("lap", loc::t(loc::Key::StopwatchLap), false),
                        act("reset", loc::t(loc::Key::Reset), false),
                    ],
                )
            }
            "countdown" => {
                let ratio = if self.countdown_total_secs > 0 {
                    (self.countdown_remaining_secs as f32 / self.countdown_total_secs as f32)
                        .clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let state = run_label(self.countdown_running);
                make_spec(
                    format_mm_secs(self.countdown_remaining_secs),
                    state.clone(),
                    vec![
                        row(
                            loc::t(loc::Key::WidgetCountdown),
                            format!(
                                "{} / {}",
                                format_mm_secs(self.countdown_remaining_secs),
                                format_mm_secs(self.countdown_total_secs)
                            ),
                            Some(ratio),
                        ),
                        row(loc::t(loc::Key::WidgetDetailState), state, None),
                    ],
                    vec![
                        act(
                            "toggle",
                            loc::t(if self.countdown_running {
                                "TimedWidgetPause"
                            } else {
                                "TimedWidgetStart"
                            }),
                            true,
                        ),
                        act(
                            "add_1m",
                            format!("+{}", loc::t(loc::Key::CountdownMinutesShort.arg("1"))),
                            false,
                        ),
                        act("reset", loc::t(loc::Key::Reset), false),
                    ],
                )
            }
            "awake" => {
                let snap = self.awake.snapshot(settings, self.now_instant());
                let active = snap.mood.is_active();
                let mut rows = vec![
                    row(
                        loc::t(loc::Key::AwakeSystemSleep),
                        loc::t(if active {
                            "AwakeSleepBlocked"
                        } else {
                            "AwakeSleepNormal"
                        }),
                        None,
                    ),
                    row(
                        loc::t(loc::Key::AwakeDisplay),
                        loc::t(if active && snap.keep_display {
                            "AwakeDisplayKeptOn"
                        } else {
                            "AwakeDisplayMayDim"
                        }),
                        None,
                    ),
                ];
                if let (Some(secs), Some(preset)) = (snap.remaining_secs, snap.preset_minutes) {
                    let total = (u64::from(preset) * 60).max(secs).max(1);
                    rows.push(row(
                        loc::t(loc::Key::AwakeRemaining),
                        awake::countdown_clock(secs),
                        Some(secs as f32 / total as f32),
                    ));
                }
                rows.push(row(
                    loc::t(loc::Key::AwakeDefaultDuration),
                    awake::duration_label(u64::from(snap.default_minutes)),
                    None,
                ));
                let mut actions = vec![act(
                    "toggle",
                    loc::t(if active {
                        "AwakeTurnOff"
                    } else {
                        "AwakeStayAwake"
                    }),
                    true,
                )];
                if snap.mood == CaffeineMood::ActiveTimed {
                    actions.push(act(
                        "extend",
                        loc::t(loc::Key::AwakeExtend.arg(&awake::AWAKE_EXTEND_MINUTES.to_string())),
                        false,
                    ));
                }
                make_spec(
                    awake::remaining_label(&snap)
                        .unwrap_or_else(|| loc::t(loc::Key::AwakeRemainingOff).to_owned()),
                    awake::status_badge(&snap),
                    rows,
                    actions,
                )
            }
            "screentime" => {
                let today = self.preview_clock.map_or_else(
                    || opentaskbar_widgets::screen_time::local_now().0,
                    crate::PreviewClock::civil_date,
                );
                let tracking = settings.screen_time_tracking_enabled();
                let (total_secs, avg_secs, top_apps) = self
                    .screen_time
                    .lock()
                    .ok()
                    .and_then(|guard| {
                        guard.as_ref().map(|tracker| {
                            let store = tracker.store();
                            (
                                store.day_total_secs(today),
                                store.seven_day_average_secs(today),
                                store.top_apps_for_day(today, 3),
                            )
                        })
                    })
                    .unwrap_or_else(|| (0, 0, Vec::new()));
                let top_secs = top_apps.first().map_or(1, |a| a.seconds).max(1);
                let mut rows: Vec<IslandDetailRow> = top_apps
                    .into_iter()
                    .map(|app| {
                        row(
                            app.display_name,
                            flyout::format_screen_time_duration(app.seconds),
                            Some((app.seconds as f32 / top_secs as f32).clamp(0.0, 1.0)),
                        )
                    })
                    .collect();
                if rows.is_empty() {
                    rows.push(row(
                        loc::t(loc::Key::ScreenTimeSevenDays),
                        flyout::format_screen_time_duration(avg_secs),
                        None,
                    ));
                }
                let subtitle = if tracking {
                    loc::t(loc::Key::ScreenTimeAtPcToday).to_owned()
                } else {
                    loc::t(loc::Key::ScreenTimeTrackingPaused).to_owned()
                };
                make_spec(
                    flyout::format_screen_time_duration(total_secs),
                    subtitle,
                    rows,
                    Vec::new(),
                )
            }
            "focus" => {
                self.focus.with_mut(|s| s.sync_from_settings(settings));
                self.sync_focus_mirrors();
                let snap = self.focus.snapshot();
                make_spec(
                    format_mm_secs(snap.remaining_secs),
                    snap.status_text(),
                    vec![
                        row(
                            snap.phase.label(),
                            format_mm_secs(snap.remaining_secs),
                            Some(snap.progress_ratio()),
                        ),
                        row(
                            loc::t(loc::Key::FocusSessionsLabel),
                            format!("{}/{}", snap.session_number, snap.sessions_target),
                            Some(snap.session_number as f32 / snap.sessions_target.max(1) as f32),
                        ),
                        row(
                            loc::t(loc::Key::WidgetDetailState),
                            run_label(snap.running),
                            None,
                        ),
                    ],
                    vec![
                        act(
                            "toggle",
                            loc::t(if snap.running {
                                "FocusPause"
                            } else {
                                "FocusStart"
                            }),
                            true,
                        ),
                        act("skip", loc::t(loc::Key::FocusSkip), false),
                        act("reset", loc::t(loc::Key::FocusReset), false),
                    ],
                )
            }
            "quicknotes" => {
                let summary = self.local_widget_store.lock().map_or_else(
                    |_| {
                        (
                            "–".to_owned(),
                            loc::t(loc::Key::LocalWidgetDataError).to_owned(),
                            true,
                        )
                    },
                    |store| {
                        local_widgets::local_widget_chip_text(
                            &store,
                            id,
                            setting_bool(settings, "QuickNotesShowTitle", true),
                        )
                    },
                );
                make_spec(
                    summary.0,
                    String::new(),
                    vec![row(loc::t(loc::Key::WidgetDetailStatus), summary.1, None)],
                    vec![
                        act("open_flyout", loc::t(loc::Key::QuickNotesNew), true),
                        act("open_settings", loc::t(loc::Key::Settings), false),
                    ],
                )
            }
            "todo" => {
                let (tasks, remaining) = self.local_widget_store.lock().map_or_else(
                    |_| (Vec::new(), 0usize),
                    |store| {
                        let all = store
                            .data()
                            .map(local_widgets::ordered_tasks)
                            .unwrap_or_default();
                        let remaining = all.iter().filter(|t| !t.completed).count();
                        let items: Vec<(u64, String, bool)> = all
                            .into_iter()
                            .take(4)
                            .map(|t| (t.id, t.title.clone(), t.completed))
                            .collect();
                        (items, remaining)
                    },
                );
                let remaining_label = if remaining == 0 {
                    loc::t(loc::Key::TodoAllClear).to_owned()
                } else {
                    loc::t(loc::Key::TodoRemainingCount.arg(&remaining.to_string()))
                };
                let mut actions: Vec<IslandDetailAction> = tasks
                    .iter()
                    .map(|(task_id, task_title, _)| {
                        act(format!("toggle:{task_id}"), task_title.clone(), false)
                    })
                    .collect();
                actions.push(act("open_flyout", loc::t(loc::Key::TodoAddEnter), true));
                let rows = tasks
                    .iter()
                    .map(|(_, task_title, done)| {
                        row(task_title.clone(), if *done { "✓" } else { "" }, None)
                    })
                    .collect();
                make_spec(
                    loc::t(loc::Key::WidgetTodo).to_owned(),
                    remaining_label,
                    rows,
                    actions,
                )
            }
            "filedrop" => {
                let entries = self.local_widget_store.lock().map_or_else(
                    |_| Vec::new(),
                    |store| {
                        store
                            .data()
                            .map(local_widgets::ordered_file_drop_entries)
                            .unwrap_or_default()
                            .into_iter()
                            .take(3)
                            .map(|e| (e.id, e.path.clone()))
                            .collect::<Vec<_>>()
                    },
                );
                let mut actions = vec![
                    act("clear", loc::t(loc::Key::FileDropClear), false),
                    act("open_flyout", loc::t(loc::Key::FileDropDropHere), false),
                ];
                let mut rows = Vec::new();
                for (entry_id, path) in &entries {
                    let name = std::path::Path::new(path)
                        .file_name()
                        .map_or_else(|| path.clone(), |n| n.to_string_lossy().into_owned());
                    rows.push(row(name.clone(), String::new(), None));
                    // Order matches `island_pack7_detail_layout`: remove-x before tile copy.
                    actions.push(act(
                        format!("remove_id:{entry_id}"),
                        loc::t(loc::Key::DockEditRemoveItem.arg(&name)),
                        false,
                    ));
                    actions.push(act(format!("copy_id:{entry_id}"), name, false));
                }
                let count_label = if entries.is_empty() {
                    loc::t(loc::Key::FileDropEmpty).to_owned()
                } else {
                    loc::t("FileDropCount".count(entries.len() as i64))
                };
                make_spec(
                    loc::t(loc::Key::WidgetFileDrop).to_owned(),
                    count_label,
                    rows,
                    actions,
                )
            }
            "clipboardhistory" => {
                let summary = self.local_widget_store.lock().map_or_else(
                    |_| {
                        (
                            "–".to_owned(),
                            loc::t(loc::Key::LocalWidgetDataError).to_owned(),
                            true,
                        )
                    },
                    |store| {
                        local_widgets::clipboard_history_chip_text(
                            &store,
                            settings.clipboard_history_enabled(),
                        )
                    },
                );
                let enabled = settings.clipboard_history_enabled();
                IslandDetailSpec {
                    empty: (!enabled).then(|| crate::IslandEmptyState {
                        glyph: "\u{E8C8}",
                        message: loc::t(loc::Key::DetailClipboardPaused).to_owned(),
                        caption: String::new(),
                        meta: String::new(),
                    }),
                    ..make_spec(
                        summary.0.clone(),
                        summary.1.clone(),
                        vec![row(loc::t(loc::Key::WidgetDetailStatus), summary.1, None)],
                        if enabled {
                            vec![act("open_settings", loc::t(loc::Key::Settings), false)]
                        } else {
                            // Collection needs the consent question, which the full flyout asks.
                            vec![act(
                                "open_flyout",
                                loc::t(loc::Key::ClipboardEnableHistory),
                                true,
                            )]
                        },
                    )
                }
            }
            "stats" => {
                const PREVIEW_TOTAL_RAM_GIB: f64 = 16.0;
                let (_, used_gib, total_gib) = if self.is_preview() {
                    let used = (PREVIEW_TOTAL_RAM_GIB * (f64::from(self.ram_pct) / 100.0)) as f32;
                    (self.ram_pct, used, PREVIEW_TOTAL_RAM_GIB as f32)
                } else {
                    telemetry::sample_ram_info()
                };
                let mut rows = vec![
                    row(
                        loc::t(loc::Key::Cpu),
                        format_percent(self.cpu_pct),
                        Some(self.cpu_pct as f32 / 100.0),
                    ),
                    row(
                        loc::t(loc::Key::Memory),
                        format!(
                            "{} ({}/{} GB)",
                            format_percent(self.ram_pct),
                            telemetry::culture_number(f64::from(used_gib), 1),
                            telemetry::culture_number(f64::from(total_gib), 0)
                        ),
                        Some(self.ram_pct as f32 / 100.0),
                    ),
                ];
                if gpu_metrics_visible(self.gpu_samples, self.gpu_misses) {
                    rows.push(row(
                        loc::t(loc::Key::Gpu),
                        format_percent(self.gpu_pct),
                        Some(self.gpu_pct as f32 / 100.0),
                    ));
                }
                if let Some(c) = self.gpu_temp_c {
                    rows.push(row(
                        loc::t(loc::Key::GpuTemperature),
                        telemetry::format_temperature(
                            f64::from(c),
                            settings.effective_stats_temperature_unit(),
                        ),
                        Some(c as f32 / 100.0),
                    ));
                }
                make_spec(
                    loc::t(
                        loc::Key::StatsCpuRamSummary
                            .args(&[&format_percent(self.cpu_pct), &format_percent(self.ram_pct)]),
                    ),
                    format!("{} · {}", loc::t(loc::Key::StatsUptime), self.stats_uptime),
                    rows,
                    vec![
                        act("refresh", loc::t(loc::Key::AiUsageRefresh), false),
                        act("taskmgr", loc::t(loc::Key::TaskManager), false),
                    ],
                )
            }
            "netspeed" => {
                let speed = |value| {
                    network_speed_text_with(
                        value,
                        settings.net_speed_unit,
                        settings.net_speed_show_decimals,
                    )
                };
                let down = speed(self.net.rx_bps);
                let up = speed(self.net.tx_bps);
                make_spec(
                    format!("↓ {down} · ↑ {up}"),
                    self.net.adapter_name.clone(),
                    vec![
                        row(loc::t(loc::Key::NetworkDownload), down, None),
                        row(loc::t(loc::Key::NetworkUpload), up, None),
                        row(
                            loc::t(loc::Key::NetworkSessionReceived),
                            network_total_text(self.net.session_rx, self.net.rx_bps.is_some()),
                            None,
                        ),
                        row(
                            loc::t(loc::Key::NetworkSessionSent),
                            network_total_text(self.net.session_tx, self.net.tx_bps.is_some()),
                            None,
                        ),
                    ],
                    vec![act(
                        "network_settings",
                        loc::t(loc::Key::NetworkSettings),
                        true,
                    )],
                )
            }
            "battery" => {
                let b = self.battery_info();
                let status = if !b.has_battery {
                    loc::t(loc::Key::WidgetDetailNoBattery).to_owned()
                } else if b.charging {
                    loc::t(loc::Key::Charging).to_owned()
                } else if b.saver_enabled == Some(true) {
                    loc::t(loc::Key::BatterySaver).to_owned()
                } else if b.on_ac {
                    loc::t(loc::Key::BatteryPluggedIn.arg(&b.percent.to_string()))
                } else {
                    loc::t(loc::Key::WidgetDetailOnBattery).to_owned()
                };
                let mut rows = Vec::with_capacity(3);
                if b.has_battery {
                    rows.push(row(
                        loc::t(loc::Key::WidgetDetailCharge),
                        format_percent(b.percent),
                        Some(b.percent as f32 / 100.0),
                    ));
                }
                rows.push(row(
                    loc::t(loc::Key::WidgetDetailStatus),
                    status.clone(),
                    None,
                ));
                if let Some(secs) = b
                    .life_secs
                    .filter(|&s| b.has_battery && !b.on_ac && s >= 60)
                {
                    rows.push(row(
                        loc::t(loc::Key::Battery),
                        loc::t(loc::Key::StatsUptimeHoursFormat.args(&[
                            &(secs / 3600).to_string(),
                            &format!("{:02}", (secs % 3600) / 60),
                        ])),
                        None,
                    ));
                }
                if b.has_battery {
                    make_spec(
                        format_percent(b.percent),
                        status,
                        rows,
                        vec![act("power_settings", loc::t(loc::Key::BatterySaver), false)],
                    )
                } else {
                    // A desktop has no battery to save: state the power source once.
                    let message = loc::t(loc::Key::BatteryOnAcPower).to_owned();
                    IslandDetailSpec {
                        empty: Some(crate::IslandEmptyState {
                            glyph: "\u{E945}",
                            message: message.clone(),
                            caption: status.clone(),
                            meta: "AC".to_owned(),
                        }),
                        ..make_spec(
                            message,
                            status,
                            rows,
                            vec![act("power_settings", loc::t(loc::Key::Settings), false)],
                        )
                    }
                }
            }
            "bluetoothbattery" => {
                let ignored = setting_string_list(settings, "IgnoredWirelessDevices");
                let poll_secs = wireless_poll_secs(settings);
                let low = setting_i64(
                    settings,
                    "WirelessBatteryLowThreshold",
                    i64::from(settings.wireless_battery_low_threshold.max(0)),
                )
                .max(0);
                let devices: Vec<BluetoothBatteryDevice> = self
                    .bt_battery
                    .lock()
                    .ok()
                    .map(|g| {
                        g.devices
                            .iter()
                            .filter(|d| !bt_is_ignored(&ignored, d))
                            .take(4)
                            .cloned()
                            .collect()
                    })
                    .unwrap_or_default();
                // Last-known rows are labelled "(cached)" instead of looking live.
                let shown_percent = |d: &BluetoothBatteryDevice| {
                    if d.is_live() {
                        format_percent(d.percent)
                    } else {
                        loc::t(loc::Key::WirelessBatteryStale.arg(&format_percent(d.percent)))
                    }
                };
                let headline = devices.first().map_or_else(
                    || loc::t(loc::Key::BluetoothNoDevices).to_owned(),
                    |d| format!("{} · {}", d.name, shown_percent(d)),
                );
                let mut rows: Vec<IslandDetailRow> = devices
                    .iter()
                    .map(|d| {
                        row(
                            d.name.clone(),
                            shown_percent(d),
                            Some(d.percent as f32 / 100.0),
                        )
                    })
                    .collect();
                if rows.is_empty() {
                    rows.push(row(
                        loc::t(loc::Key::BluetoothDevices),
                        loc::t(loc::Key::WirelessBatteryNoDevices),
                        None,
                    ));
                }
                let subtitle = if low > 0 {
                    loc::t(
                        loc::Key::WirelessBatterySubtitle
                            .args(&[&poll_secs.to_string(), &low.to_string()]),
                    )
                } else {
                    loc::t(loc::Key::WirelessBatteryPollInterval.arg(&poll_secs.to_string()))
                };
                make_spec(
                    headline,
                    subtitle,
                    rows,
                    vec![
                        act("refresh", loc::t(loc::Key::WirelessBatteryRefresh), true),
                        act(
                            "bluetooth_settings",
                            loc::t(loc::Key::QuickBluetoothSettings),
                            false,
                        ),
                    ],
                )
            }
            "storage" => {
                let drives = self.poll_snapshot().fixed_drives().to_vec();
                let headline = drives.first().map_or_else(
                    || loc::t(loc::Key::StorageNoFixedDrives).to_owned(),
                    |d| format!("{}: {}", d.letter, d.format_capacity_pair()),
                );
                let rows: Vec<IslandDetailRow> = if drives.is_empty() {
                    vec![row(
                        loc::t(loc::Key::WidgetStorage),
                        loc::t(loc::Key::StorageNoFixedDrives),
                        None,
                    )]
                } else if drives.len() == 1 {
                    let d = &drives[0];
                    let total = d.total_gb.max(1.0);
                    let used = (d.total_gb - d.free_gb).max(0.0);
                    let ratio = (used / total).clamp(0.0, 1.0) as f32;
                    let used_pct = (ratio * 100.0).round() as u32;
                    vec![row(
                        format!("{}:", d.letter),
                        crate::format::format_percent(used_pct),
                        Some(ratio),
                    )]
                } else {
                    drives
                        .iter()
                        .take(4)
                        .map(|d| {
                            let used = (d.total_gb - d.free_gb).max(0.0);
                            row(
                                format!("{}:", d.letter),
                                d.format_capacity_pair(),
                                Some((used / d.total_gb.max(1.0)) as f32),
                            )
                        })
                        .collect()
                };
                make_spec(
                    headline,
                    loc::t(loc::Key::WidgetStorage).to_owned(),
                    rows,
                    vec![
                        act("explorer", loc::t(loc::Key::OpenFileExplorer), false),
                        act("disk_cleanup", loc::t(loc::Key::StorageDiskCleanup), false),
                    ],
                )
            }
            "media" => {
                let snap = self.media_snapshot();
                let has_media = !snap.title.is_empty();
                let subtitle = if !has_media {
                    loc::t(loc::Key::MediaStartPlaybackHint).to_owned()
                } else if !snap.artist.is_empty() {
                    snap.artist
                } else {
                    media_ext::match_aumid_app_name(&snap.source_app_id).unwrap_or_default()
                };
                make_spec(
                    if has_media {
                        snap.title
                    } else {
                        loc::t(loc::Key::MediaNothingPlaying).to_owned()
                    },
                    subtitle,
                    Vec::new(),
                    vec![
                        act("prev", loc::t(loc::Key::MediaPrevious), false),
                        act("play_pause", loc::t(loc::Key::MediaPlayPause), true),
                        act("next", loc::t(loc::Key::MediaNext), false),
                    ],
                )
            }
            "audio" => {
                let (cached_out_name, cached_mic) = self.cached_audio_detail();
                let out_name =
                    cached_out_name.unwrap_or_else(|| loc::t(loc::Key::Speakers).to_owned());
                let vol_text = vol_label(self.audio_vol, self.audio_muted);
                let mut rows = vec![
                    row(
                        loc::t(loc::Key::AudioOutput),
                        vol_text.clone(),
                        Some(self.audio_vol as f32 / 100.0),
                    ),
                    row(loc::t(loc::Key::WidgetDetailDevice), out_name.clone(), None),
                ];
                if let Some((in_vol, in_muted)) = cached_mic {
                    rows.push(row(
                        loc::t(loc::Key::AudioInput),
                        vol_label(in_vol, in_muted),
                        Some(in_vol as f32 / 100.0),
                    ));
                }
                make_spec(
                    vol_text,
                    out_name,
                    rows,
                    vec![
                        act(
                            "mute",
                            loc::t(if self.audio_muted {
                                "AudioUnmute"
                            } else {
                                "AudioMute"
                            }),
                            true,
                        ),
                        act("vol_down", "-5%", false),
                        act("vol_up", "+5%", false),
                    ],
                )
            }
            "brightness" => {
                let snap = self.brightness.snapshot();
                let unison = settings.brightness_unison();
                let primary_pct = Self::brightness_primary_percent(&snap);
                let supported_count = snap.monitors.iter().filter(|m| m.is_supported()).count();
                let headline =
                    primary_pct.map_or_else(|| "–".to_owned(), |p| format_percent(u32::from(p)));
                let subtitle = if !snap.initialized && snap.loading {
                    loc::t(loc::Key::BrightnessDetecting).to_owned()
                } else if snap.monitors.is_empty() {
                    loc::t(loc::Key::BrightnessNoMonitors).to_owned()
                } else if snap.monitors.len() == 1 {
                    snap.monitors[0].name.clone()
                } else {
                    let count_str = loc::t(
                        loc::Key::BrightnessDisplayCount.arg(&snap.monitors.len().to_string()),
                    );
                    if unison {
                        format!("{count_str} · {}", loc::t(loc::Key::BrightnessLinked))
                    } else {
                        count_str
                    }
                };
                let mut rows: Vec<IslandDetailRow> = snap
                    .monitors
                    .iter()
                    .take(4)
                    .map(|mon| {
                        let val = if mon.is_supported() {
                            format_percent(u32::from(mon.level))
                        } else {
                            loc::t(loc::Key::BrightnessDdcUnavailable).to_owned()
                        };
                        row(
                            mon.name.clone(),
                            val,
                            mon.is_supported().then_some(f32::from(mon.level) / 100.0),
                        )
                    })
                    .collect();
                if rows.is_empty() {
                    rows.push(row(
                        loc::t(loc::Key::WidgetBrightness),
                        if !snap.initialized && snap.loading {
                            loc::t(loc::Key::BrightnessDetecting)
                        } else {
                            loc::t(loc::Key::BrightnessNoMonitors)
                        },
                        None,
                    ));
                }
                // No adjustable display: no step buttons, only a new probe.
                if supported_count == 0 && (snap.initialized || !snap.loading) {
                    let message = loc::t(if snap.monitors.is_empty() {
                        "BrightnessNoMonitors"
                    } else {
                        "BrightnessDdcUnavailable"
                    });
                    return IslandDetailSpec {
                        empty: Some(crate::IslandEmptyState {
                            glyph: "\u{E706}",
                            message: message.to_owned(),
                            caption: String::new(),
                            meta: snap
                                .monitors
                                .first()
                                .map_or_else(String::new, |m| m.name.clone()),
                        }),
                        ..make_spec(
                            headline,
                            subtitle,
                            rows,
                            vec![act("refresh", loc::t(loc::Key::AiUsageRefresh), true)],
                        )
                    };
                }
                let third_action = if supported_count >= 2 {
                    act("toggle_link", loc::t(loc::Key::BrightnessLinkAll), unison)
                } else {
                    act("refresh", loc::t(loc::Key::AiUsageRefresh), false)
                };
                make_spec(
                    headline,
                    subtitle,
                    rows,
                    vec![
                        act("bright_down", "-5%", false),
                        act("bright_up", "+5%", false),
                        third_action,
                    ],
                )
            }
            "powermode" => {
                let (headline, subtitle, active_mode, active_plan_name, overlay_supported) =
                    self.power_mode.lock().map_or_else(
                        |_| {
                            (
                                loc::t("PowerModeUnavailable").to_owned(),
                                String::new(),
                                opentaskbar_platform::power_mode::PowerMode::Balanced,
                                None,
                                false,
                            )
                        },
                        |mut ctrl| {
                            let snap = ctrl.ensure_snapshot().clone();
                            let active_plan_name = snap
                                .plans
                                .iter()
                                .find(|p| p.is_active)
                                .map(|p| p.name.clone());
                            let headline = ctrl.active_mode_label().to_owned();
                            let subtitle = ctrl.source_label().to_owned();
                            (
                                headline,
                                subtitle,
                                snap.active_mode(),
                                active_plan_name,
                                snap.overlay_supported,
                            )
                        },
                    );
                let mut rows = Vec::new();
                if let Some(plan) = active_plan_name {
                    rows.push(row(loc::t("PowerModePlanSection"), plan, None));
                }
                let actions = if overlay_supported {
                    vec![
                        act(
                            "efficiency",
                            loc::t("PowerModeShortEfficiency"),
                            active_mode
                                == opentaskbar_platform::power_mode::PowerMode::BestEfficiency,
                        ),
                        act(
                            "balanced",
                            loc::t("PowerModeShortBalanced"),
                            active_mode == opentaskbar_platform::power_mode::PowerMode::Balanced,
                        ),
                        act(
                            "performance",
                            loc::t("PowerModeShortPerformance").to_owned(),
                            active_mode
                                == opentaskbar_platform::power_mode::PowerMode::BestPerformance,
                        ),
                    ]
                } else {
                    Vec::new()
                };
                make_spec(headline, subtitle, rows, actions)
            }
            "quicksettings" => make_spec(
                title.clone(),
                String::new(),
                vec![
                    row(
                        loc::t(loc::Key::WiFi),
                        radio_label(self.wifi_on, self.radio_loading),
                        None,
                    ),
                    row(
                        loc::t(loc::Key::Bluetooth),
                        radio_label(self.bluetooth_on, self.radio_loading),
                        None,
                    ),
                    row(
                        loc::t(loc::Key::NightLight),
                        loc::t(if self.night_light_on {
                            "QuickOn"
                        } else {
                            "QuickOff"
                        }),
                        None,
                    ),
                    row(
                        loc::t(loc::Key::Volume),
                        vol_label(self.audio_vol, self.audio_muted),
                        Some(self.audio_vol as f32 / 100.0),
                    ),
                ],
                vec![
                    act("wifi", loc::t(loc::Key::WiFi), self.wifi_on),
                    act("bluetooth", loc::t(loc::Key::Bluetooth), self.bluetooth_on),
                    act(
                        "nightlight",
                        loc::t(loc::Key::NightLight),
                        self.night_light_on,
                    ),
                ],
            ),
            "keyboard" => {
                let code = self.current_keyboard_code();
                let lookup_code = telemetry::keyboard_layout_lookup_code(&code);
                let active_hkl = if self.is_preview() {
                    0
                } else {
                    telemetry::active_keyboard_hkl(self.keyboard_target_hwnd)
                };
                let layouts = self.cached_keyboard_layouts();
                let active_name = layouts
                    .iter()
                    .find(|(hkl, c, _)| (active_hkl != 0 && *hkl == active_hkl) || c == lookup_code)
                    .map_or_else(|| lookup_code.to_owned(), |(_, _, d)| d.clone());
                let mut rows: Vec<IslandDetailRow> = Vec::new();
                let mut actions: Vec<IslandDetailAction> = Vec::new();
                for (hkl, c, d) in layouts.iter().take(4) {
                    let is_active = (active_hkl != 0 && *hkl == active_hkl) || c == lookup_code;
                    rows.push(row(c.clone(), d.clone(), None));
                    actions.push(act(format!("select:{hkl}"), d.clone(), is_active));
                }
                if rows.is_empty() {
                    rows.push(row(code.clone(), active_name.clone(), None));
                    actions.push(act("next_layout", active_name.clone(), true));
                }
                make_spec(code, active_name, rows, actions)
            }
            "screenshot" => {
                let last_name = if self.is_preview() {
                    String::new()
                } else {
                    widget_screenshot::last_screenshot_filename().unwrap_or_default()
                };
                make_spec(
                    loc::t(loc::Key::WidgetScreenshot).to_owned(),
                    last_name,
                    Vec::new(),
                    vec![
                        act("mode_region", loc::t(loc::Key::ScreenshotModeRegion), true),
                        act("mode_window", loc::t(loc::Key::ScreenshotModeWindow), false),
                        act(
                            "mode_fullscreen",
                            loc::t(loc::Key::ScreenshotModeFullscreen),
                            false,
                        ),
                        act("copy_last", loc::t(loc::Key::ScreenshotCopy), false),
                        act("open_folder", loc::t(loc::Key::ScreenshotFolder), false),
                    ],
                )
            }
            "twitch" => {
                let channels = twitch_channels(settings);
                let configured = !channels.is_empty();
                let cache = self
                    .twitch
                    .lock()
                    .map(|guard| guard.clone())
                    .unwrap_or_default();
                let live_count = cache.live_count();
                let headline = twitch_primary_label(&channels, &cache);
                let subtitle = if let Some(key) = stream_empty_status(
                    &channels,
                    &cache.channels,
                    cache.error,
                    loc::Key::TwitchUnconfigured,
                ) {
                    loc::t(key).to_owned()
                } else if live_count > 0 {
                    loc::t(loc::Key::TwitchLiveNow.arg(&live_count.to_string()))
                } else {
                    loc::t(loc::Key::TwitchAllOffline).to_owned()
                };
                let mut rows: Vec<IslandDetailRow> = Vec::new();
                if !configured {
                    rows.push(row(
                        loc::t(loc::Key::WidgetDetailStatus),
                        loc::t(loc::Key::TwitchUnconfigured),
                        None,
                    ));
                } else if cache.channels.is_empty() {
                    rows.push(row(
                        loc::t(loc::Key::WidgetDetailStatus),
                        loc::t(if cache.error {
                            "SystemDataUnavailable"
                        } else {
                            "AiUsageStatusLoading"
                        }),
                        None,
                    ));
                } else {
                    for channel in cache.channels.iter().take(4) {
                        let value = if channel.is_live {
                            let viewers = format!(
                                "● {}",
                                stream_viewers(channel.viewers, channel.viewers_unknown)
                            );
                            if let Some(followers) = channel.followers {
                                format!("{viewers} · {}", format_twitch_followers(followers))
                            } else {
                                viewers
                            }
                        } else if let Some(followers) = channel.followers {
                            format_twitch_followers(followers)
                        } else {
                            loc::t(loc::Key::TwitchOfflineSection).to_owned()
                        };
                        rows.push(row(channel.display_name.clone(), value, None));
                    }
                }
                make_spec(
                    headline,
                    subtitle,
                    rows,
                    vec![
                        act("refresh", loc::t(loc::Key::AiUsageRefresh), configured),
                        act("settings", loc::t(loc::Key::Settings), !configured),
                    ],
                )
            }
            "kick" => {
                let channels = kick_channels(settings);
                let configured = !channels.is_empty();
                let cache = self
                    .kick
                    .lock()
                    .map(|guard| guard.clone())
                    .unwrap_or_default();
                let live_count = cache.live_count();
                let primary = cache.primary_channel();
                let headline = kick_chip_label(
                    configured && !cache.channels.is_empty(),
                    live_count,
                    u16::try_from(channels.len()).unwrap_or(u16::MAX),
                    primary
                        .filter(|ch| !ch.viewers_unknown)
                        .map(|ch| ch.viewers),
                    primary.and_then(|ch| ch.followers),
                );
                let subtitle = if let Some(key) = stream_empty_status(
                    &channels,
                    &cache.channels,
                    cache.error,
                    loc::Key::KickUnconfigured,
                ) {
                    loc::t(key).to_owned()
                } else if live_count > 0 {
                    loc::t(loc::Key::KickLiveNow.arg(&live_count.to_string()))
                } else {
                    loc::t(loc::Key::KickAllOffline).to_owned()
                };
                let rows = if !configured {
                    vec![row(
                        loc::t(loc::Key::WidgetDetailStatus),
                        loc::t(loc::Key::KickUnconfigured),
                        None,
                    )]
                } else if cache.channels.is_empty() {
                    vec![row(
                        loc::t(loc::Key::WidgetDetailStatus),
                        loc::t(if cache.error {
                            "SystemDataUnavailable"
                        } else {
                            "AiUsageStatusLoading"
                        }),
                        None,
                    )]
                } else {
                    cache
                        .channels
                        .iter()
                        .take(4)
                        .map(|ch| {
                            let value = if ch.is_live {
                                format!("● {}", stream_viewers(ch.viewers, ch.viewers_unknown))
                            } else if let Some(followers) = ch.followers {
                                loc::t(
                                    loc::Key::KickFollowers
                                        .arg(&telemetry::format_kick_count(followers)),
                                )
                            } else {
                                loc::t(loc::Key::KickOfflineSection).to_owned()
                            };
                            row(ch.display_name.clone(), value, None)
                        })
                        .collect()
                };
                make_spec(
                    headline,
                    subtitle,
                    rows,
                    vec![
                        act("refresh", loc::t(loc::Key::AiUsageRefresh), configured),
                        act("settings", loc::t(loc::Key::Settings), !configured),
                    ],
                )
            }
            "social_youtube" => {
                let configured = telemetry::social_is_configured(
                    telemetry::SOCIAL_YOUTUBE_ID,
                    &settings.youtube_channel_id,
                );
                let snap = self
                    .social
                    .lock()
                    .ok()
                    .map(|g| g.youtube.clone())
                    .unwrap_or_default();
                if let Some(stats) = snap.data {
                    let subs = if stats.hidden_subscriber_count {
                        "–".to_owned()
                    } else {
                        telemetry::format_social_compact_count(stats.subscriber_count)
                    };
                    let subs_full = if stats.hidden_subscriber_count {
                        "–".to_owned()
                    } else {
                        telemetry::format_grouped_count(stats.subscriber_count)
                    };
                    make_spec(
                        format!("{subs} {}", loc::t(loc::Key::SocialSubscribers)),
                        stats.title,
                        vec![
                            row(loc::t(loc::Key::SocialSubscribers), subs_full, None),
                            row(
                                loc::t(loc::Key::SocialTotalViews),
                                telemetry::format_grouped_count(stats.view_count),
                                None,
                            ),
                            row(
                                loc::t(loc::Key::SocialVideos),
                                telemetry::format_grouped_count(stats.video_count),
                                None,
                            ),
                        ],
                        vec![
                            act("refresh", loc::t(loc::Key::AiUsageRefresh), true),
                            act("settings", loc::t(loc::Key::Settings), false),
                        ],
                    )
                } else {
                    let status_key = if !configured {
                        if telemetry::normalize_social_handle(&settings.youtube_channel_id)
                            .is_some()
                        {
                            "SocialStatusApiKeyRequired"
                        } else {
                            "SocialStatusConfigure"
                        }
                    } else if snap.loading {
                        "AiUsageStatusLoading"
                    } else {
                        snap.error.map_or(
                            "SocialStatusUnavailable",
                            telemetry::SocialError::status_key,
                        )
                    };
                    let status = loc::t(status_key).to_owned();
                    let empty = (!configured
                        || matches!(snap.error, Some(telemetry::SocialError::NotConfigured)))
                    .then(|| crate::IslandEmptyState {
                        glyph: "\u{E714}",
                        message: status.clone(),
                        caption: String::new(),
                        meta: String::new(),
                    });
                    IslandDetailSpec {
                        empty,
                        ..make_spec(
                            status.clone(),
                            loc::t(loc::Key::WidgetSocialYouTube).to_owned(),
                            vec![row(loc::t(loc::Key::WidgetDetailStatus), status, None)],
                            vec![
                                act("refresh", loc::t(loc::Key::AiUsageRefresh), configured),
                                act("settings", loc::t(loc::Key::Settings), !configured),
                            ],
                        )
                    }
                }
            }
            "social_twitch" | "social_kick" | "social_instagram" | "social_x" => {
                let platform = telemetry::SocialFollowerPlatform::from_widget_id(&canonical)
                    .unwrap_or(telemetry::SocialFollowerPlatform::Twitch);
                let raw_handle = match platform {
                    telemetry::SocialFollowerPlatform::Twitch => {
                        settings.social_twitch_handle.as_str()
                    }
                    telemetry::SocialFollowerPlatform::Kick => settings.social_kick_handle.as_str(),
                    telemetry::SocialFollowerPlatform::Instagram => {
                        settings.social_instagram_handle.as_str()
                    }
                    telemetry::SocialFollowerPlatform::X => settings.social_x_handle.as_str(),
                    telemetry::SocialFollowerPlatform::YouTube => {
                        settings.youtube_channel_id.as_str()
                    }
                };
                let handle = telemetry::format_social_handle(raw_handle);
                let configured = telemetry::social_is_configured(platform.widget_id(), raw_handle);
                let snap = self
                    .social
                    .lock()
                    .ok()
                    .map(|g| match platform {
                        telemetry::SocialFollowerPlatform::Twitch => g.twitch.clone(),
                        telemetry::SocialFollowerPlatform::Kick => g.kick.clone(),
                        telemetry::SocialFollowerPlatform::Instagram => g.instagram.clone(),
                        telemetry::SocialFollowerPlatform::X => g.x.clone(),
                        telemetry::SocialFollowerPlatform::YouTube => {
                            telemetry::SocialWidgetSnapshot::default()
                        }
                    })
                    .unwrap_or_default();
                let lang = loc::language();
                if let Some(stats) = snap.data {
                    let count_full =
                        telemetry::format_grouped_count_for_locale(stats.followers, lang);
                    let mut rows = vec![row(
                        loc::t(platform.primary_label_key()),
                        count_full.clone(),
                        None,
                    )];
                    if platform.has_following() {
                        let following_full = stats.following.map_or_else(
                            || "–".to_owned(),
                            |c| telemetry::format_grouped_count_for_locale(c, lang),
                        );
                        rows.push(row(
                            loc::t(loc::Key::SocialFollowingShort),
                            following_full,
                            None,
                        ));
                    }
                    make_spec(
                        count_full,
                        stats.handle,
                        rows,
                        vec![
                            act("refresh", loc::t(loc::Key::AiUsageRefresh), true),
                            act("settings", loc::t(loc::Key::Settings), false),
                        ],
                    )
                } else {
                    let status_key = if !configured {
                        if handle.is_empty() {
                            "SocialSetupHint"
                        } else {
                            "SocialStatusApiKeyRequired"
                        }
                    } else if snap.loading {
                        "AiUsageStatusLoading"
                    } else {
                        snap.error.map_or(
                            "SocialStatusUnavailable",
                            telemetry::SocialError::status_key,
                        )
                    };
                    let status = loc::t(status_key).to_owned();
                    let needs_setup = !configured
                        || (matches!(
                            platform,
                            telemetry::SocialFollowerPlatform::Instagram
                                | telemetry::SocialFollowerPlatform::X
                        ) && !telemetry::social_is_configured(&canonical, raw_handle))
                        || matches!(snap.error, Some(telemetry::SocialError::NotConfigured));
                    let empty = needs_setup.then(|| crate::IslandEmptyState {
                        glyph: "\u{E716}",
                        message: status.clone(),
                        caption: handle.clone(),
                        meta: String::new(),
                    });
                    IslandDetailSpec {
                        empty,
                        ..make_spec(
                            status.clone(),
                            if handle.is_empty() {
                                platform.platform_name().to_owned()
                            } else {
                                handle
                            },
                            vec![row(loc::t(loc::Key::WidgetDetailStatus), status, None)],
                            vec![
                                act("refresh", loc::t(loc::Key::AiUsageRefresh), configured),
                                act("settings", loc::t(loc::Key::Settings), !configured),
                            ],
                        )
                    }
                }
            }
            _ => make_spec(
                title.clone(),
                loc::t(loc::Key::WidgetDetails).to_owned(),
                vec![row(
                    loc::t(loc::Key::WidgetDetailStatus),
                    title.clone(),
                    None,
                )],
                Vec::new(),
            ),
        };
        spec.rows.truncate(4);
        let max_actions = if matches!(
            id,
            "email" | "todo" | "filedrop" | "keyboard" | "screenshot"
        ) {
            10
        } else {
            3
        };
        spec.actions.truncate(max_actions);
        if let Some(live) = self.island_live_detail(id, settings) {
            // The live card's only control is its channel link; setup and error cards
            // without a link keep the refresh / settings actions.
            if let Some(link) = &live.link {
                spec.actions = vec![act("open", link.label.clone(), true)];
            }
            spec.live = Some(live);
        }
        spec
    }

    fn handle_preview_island_action(
        &mut self,
        id: &str,
        action_id: &str,
        settings: &DockSettings,
    ) -> bool {
        match (id, action_id) {
            ("audio", "mute") => {
                self.audio_muted = !self.audio_muted;
                self.tooltip_text = None;
                true
            }
            ("audio", "vol_down") => {
                self.audio_vol = self.audio_vol.saturating_sub(5);
                self.tooltip_text = None;
                true
            }
            ("audio", "vol_up") => {
                self.audio_vol = self.audio_vol.saturating_add(5).min(100);
                self.audio_muted = false;
                self.tooltip_text = None;
                true
            }
            ("awake", "toggle") => {
                self.awake.toggle(settings, self.now_instant());
                self.tooltip_text = None;
                true
            }
            ("awake", "extend") => {
                self.awake.extend(
                    awake::AWAKE_EXTEND_MINUTES,
                    settings.awake_keep_display,
                    self.now_instant(),
                );
                self.tooltip_text = None;
                true
            }
            ("stopwatch", "toggle") => {
                self.stopwatch_running = !self.stopwatch_running;
                true
            }
            ("stopwatch", "lap") => {
                crate::model::push_stopwatch_lap(
                    &mut self.stopwatch_laps,
                    self.stopwatch_secs,
                    self.stopwatch_cs,
                );
                true
            }
            ("stopwatch", "reset") => {
                self.stopwatch_running = false;
                self.stopwatch_secs = 0;
                self.stopwatch_cs = 0;
                self.stopwatch_laps.clear();
                true
            }
            ("countdown", "toggle") => {
                self.countdown_running = !self.countdown_running;
                true
            }
            ("countdown", "add_1m") => {
                self.countdown_remaining_secs = self.countdown_remaining_secs.saturating_add(60);
                true
            }
            ("countdown", "reset") => {
                self.countdown_running = false;
                self.countdown_remaining_secs = self.countdown_total_secs;
                true
            }
            ("focus", "toggle") => {
                self.focus_running = !self.focus_running;
                self.focus.with_mut(|f| f.running = self.focus_running);
                true
            }
            ("focus", "reset") => {
                self.focus_running = false;
                self.focus_remaining_secs = self.focus_preset_mins * 60;
                self.focus.with_mut(|f| {
                    f.running = false;
                    f.remaining_secs = self.focus_remaining_secs;
                });
                true
            }
            ("todo", action) if action.starts_with("toggle:") => {
                if let Ok(task_id) = action["toggle:".len()..].parse::<u64>()
                    && let Ok(mut store) = self.local_widget_store.lock()
                {
                    let _ = store.transact(|data| {
                        if let Some(task) = data.tasks().iter().find(|t| t.id == task_id) {
                            let next = !task.completed;
                            let _ = data.set_task_completed(task_id, next);
                        }
                        Ok(())
                    });
                    return true;
                }
                false
            }
            ("filedrop", "clear") => {
                if let Ok(mut store) = self.local_widget_store.lock() {
                    let _ = store.transact(|data| {
                        data.clear_file_references();
                        Ok(())
                    });
                }
                true
            }
            ("filedrop", action) if action.starts_with("remove_id:") => {
                if let Ok(entry_id) = action["remove_id:".len()..].parse::<u64>()
                    && let Ok(mut store) = self.local_widget_store.lock()
                {
                    return store
                        .transact(|data| data.delete_file_reference(entry_id))
                        .is_ok();
                }
                false
            }
            _ => false,
        }
    }

    /// Dispatches a quick action emitted from a Dynamic Island expanded detail card.
    pub fn handle_island_detail_action(
        &mut self,
        widget_id: &str,
        action_id: &str,
        settings: &DockSettings,
    ) -> bool {
        let id = if custom_widgets::is_custom(widget_id) {
            widget_id
        } else if email::is_email_widget_id(widget_id) {
            "email"
        } else {
            canonical_widget_id(widget_id)
        };
        if self.is_preview() {
            // Fail-closed allowlist: only pure ephemeral in-memory actions run
            // in preview; OS/process/URL/COM/DPAPI/radio/network actions are denied.
            return self.handle_preview_island_action(id, action_id, settings);
        }
        if custom_widgets::is_custom(id) {
            if action_id == "refresh" {
                custom_widgets::poll_widget(id, settings);
                return true;
            }
            return false;
        }
        if let Some(ai) = telemetry::ai_provider_meta(id) {
            return match action_id {
                "refresh" => {
                    telemetry::refresh_ai_provider(&self.ai_usage, ai.id, true);
                    self.refresh_ai_full(ai.id);
                    true
                }
                "open_dashboard" => {
                    pins::launch(ai.dashboard_url.to_owned());
                    true
                }
                _ => false,
            };
        }
        if let Some(analytics) = telemetry::analytics_provider_meta(id) {
            return match action_id {
                "refresh" => {
                    if telemetry::analytics_is_configured(analytics.id, settings) {
                        self.refresh_analytics_provider(analytics.id, settings, true);
                    } else {
                        self.open_settings_for_widget(analytics.id);
                    }
                    true
                }
                "open_dashboard" => {
                    let url = telemetry::analytics_dashboard_url(analytics.id, settings);
                    if !url.is_empty() {
                        pins::launch(url);
                    }
                    true
                }
                "open_settings" => {
                    self.open_settings_for_widget(analytics.id);
                    true
                }
                _ => false,
            };
        }
        match (id, action_id) {
            ("prayer", "refresh") => {
                if self.prayer_chip_location(widget_id, settings).is_some() {
                    self.request_prayer_manual_refresh_for(widget_id, settings);
                } else {
                    self.open_settings_for_widget("prayer");
                }
                true
            }
            ("markets", "refresh") => {
                self.request_markets_manual_refresh(settings);
                true
            }
            ("clock", "open_settings") => {
                pins::launch("ms-settings:dateandtime".to_owned());
                true
            }
            (
                "quicknotes" | "todo" | "filedrop" | "clipboardhistory" | "gitstatus"
                | "githubactivity",
                "open_settings",
            ) => {
                self.open_settings_for_widget(id);
                true
            }
            (_, "open_settings") if telemetry::DeveloperWidget::from_id(id).is_some() => {
                self.open_settings_for_widget(id);
                true
            }
            ("weather", "refresh") => {
                let city = settings
                    .weather_city_for_widget(widget_id)
                    .unwrap_or_default();
                let primary = city.eq_ignore_ascii_case(settings.weather_city.trim());
                let place = if primary {
                    settings.weather_place.as_ref()
                } else {
                    None
                };
                telemetry::refresh_weather(
                    &self.weather_cache_for_widget(widget_id, settings),
                    &city,
                    place,
                    true,
                );
                let retry_at = Instant::now() + Duration::from_secs(30 * 60);
                // A click on an extra city must not push the primary city's
                // background retry window out by 30 minutes; each city keeps
                // its own retry slot.
                if primary {
                    self.weather_retry_at = Some(retry_at);
                } else {
                    self.weather_extra_retry
                        .insert(city.to_lowercase(), retry_at);
                }
                true
            }
            ("githubactivity", "refresh") => {
                self.refresh_github_activity_instance(widget_id, settings, true);
                true
            }
            ("githubactivity", act_id) if act_id.starts_with("open_item:") => {
                let Some((col_str, idx_str)) = act_id
                    .strip_prefix("open_item:")
                    .and_then(|rest| rest.split_once(':'))
                else {
                    return false;
                };
                let (Ok(col), Ok(idx)) = (col_str.parse::<usize>(), idx_str.parse::<usize>())
                else {
                    return false;
                };
                let display = self.github_activity_display_for_id(widget_id);
                let Some(url) = display.item_url(col, idx) else {
                    return false;
                };
                if !telemetry::is_safe_github_html_url(url) {
                    return false;
                }
                pins::launch(url.to_owned());
                true
            }
            ("gitstatus", "refresh") => {
                self.refresh_git_status_instance(widget_id, settings, true);
                true
            }
            ("email", "refresh") => {
                telemetry::refresh_email_activity(
                    &self.email_activity,
                    &settings.email_client_id(),
                    &settings.google_email_client_id(),
                    settings.email_credential_revision(),
                    settings.email_refresh_minutes(),
                    true,
                );
                true
            }
            ("email", "openinbox") => {
                let display = email_activity_display_from_shared(&self.email_activity);
                let account = email::email_account_for_page(&display, widget_id);
                let address = account.map_or("", |acct| acct.address.as_str());
                let gmail_index = account.map_or(0, |target| {
                    display
                        .accounts
                        .iter()
                        .take_while(|a| !std::ptr::eq(*a, target))
                        .filter(|a| a.provider == telemetry::EmailProvider::Gmail)
                        .count()
                });
                pins::launch(telemetry::email_inbox_url_for_account(
                    account.map_or(telemetry::EmailProvider::Generic, |acct| acct.provider),
                    address,
                    gmail_index,
                ));
                true
            }
            ("email", "configure") => {
                self.open_settings_for_widget("email");
                true
            }
            ("todo", act_id) if act_id.starts_with("toggle:") => {
                let Some(task_id) = act_id
                    .strip_prefix("toggle:")
                    .and_then(|s| s.parse::<u64>().ok())
                else {
                    return false;
                };
                if let Ok(mut store) = self.local_widget_store.lock() {
                    let _ = store.transact(|data| {
                        if let Some(task) = data.tasks().iter().find(|t| t.id == task_id) {
                            let next = !task.completed;
                            let _ = data.set_task_completed(task_id, next);
                        }
                        Ok(())
                    });
                    return true;
                }
                false
            }
            ("filedrop", "clear") => {
                if let Ok(mut store) = self.local_widget_store.lock() {
                    let _ = store.transact(|data| {
                        data.clear_file_references();
                        Ok(())
                    });
                    return true;
                }
                false
            }
            ("filedrop", act_id) if act_id.starts_with("remove_id:") => {
                let Some(entry_id) = act_id
                    .strip_prefix("remove_id:")
                    .and_then(|s| s.parse::<u64>().ok())
                else {
                    return false;
                };
                if let Ok(mut store) = self.local_widget_store.lock() {
                    return store
                        .transact(|data| data.delete_file_reference(entry_id))
                        .is_ok();
                }
                false
            }
            ("filedrop", act_id) if act_id.starts_with("copy_id:") => {
                let Some(entry_id) = act_id
                    .strip_prefix("copy_id:")
                    .and_then(|s| s.parse::<u64>().ok())
                else {
                    return false;
                };
                if let Ok(store) = self.local_widget_store.lock()
                    && let Some(entry) = store.data().and_then(|data| {
                        data.file_drop_entries()
                            .iter()
                            .find(|entry| entry.id == entry_id)
                    })
                {
                    copy_to_clipboard(&entry.path);
                    return true;
                }
                false
            }
            ("screenshot", "mode_region") => widget_screenshot::handle_screenshot_flyout_action(
                widget_screenshot::SCREENSHOT_ACTION_SNIP,
            ),
            ("screenshot", "mode_window") => widget_screenshot::handle_screenshot_flyout_action(
                widget_screenshot::SCREENSHOT_ACTION_WINDOW,
            ),
            ("screenshot", "mode_fullscreen") => {
                widget_screenshot::handle_screenshot_flyout_action(
                    widget_screenshot::SCREENSHOT_ACTION_INSTANT,
                )
            }
            ("screenshot", "copy_last") => widget_screenshot::copy_last_screenshot_to_clipboard(),
            ("screenshot", "open_folder") => widget_screenshot::open_screenshots_folder(),
            // Every timer action first books the time since the last tick, so the change
            // neither drops a running fraction nor credits paused time.
            ("stopwatch", "toggle") => {
                self.tick_timers(settings);
                self.stopwatch_running = !self.stopwatch_running;
                true
            }
            ("stopwatch", "lap") => {
                self.tick_timers(settings);
                crate::model::push_stopwatch_lap(
                    &mut self.stopwatch_laps,
                    self.stopwatch_secs,
                    self.stopwatch_cs,
                );
                true
            }
            ("stopwatch", "reset") => {
                self.tick_timers(settings);
                self.stopwatch_running = false;
                self.stopwatch_secs = 0;
                self.stopwatch_cs = 0;
                self.stopwatch_debt_secs = 0.0;
                self.stopwatch_laps.clear();
                true
            }
            ("countdown", "toggle") => {
                self.tick_timers(settings);
                if self.countdown_remaining_secs == 0 {
                    self.countdown_remaining_secs = self.countdown_total_secs;
                }
                self.countdown_running = !self.countdown_running;
                true
            }
            ("countdown", preset) if preset.starts_with("preset:") => {
                let Some(minutes) = preset["preset:".len()..]
                    .parse::<u32>()
                    .ok()
                    .filter(|m| crate::island_system::COUNTDOWN_PRESETS.contains(m))
                else {
                    return false;
                };
                // A preset only sets up the next run; starting it stays a separate press.
                self.countdown_running = false;
                self.countdown_total_secs = u64::from(minutes) * 60;
                self.countdown_remaining_secs = self.countdown_total_secs;
                true
            }
            ("countdown", "add_1m") => {
                self.countdown_total_secs =
                    self.countdown_total_secs.saturating_add(60).min(1440 * 60);
                self.countdown_remaining_secs = self
                    .countdown_remaining_secs
                    .saturating_add(60)
                    .min(1440 * 60);
                true
            }
            ("countdown", "add_5m") => {
                self.countdown_total_secs =
                    self.countdown_total_secs.saturating_add(300).min(1440 * 60);
                self.countdown_remaining_secs = self
                    .countdown_remaining_secs
                    .saturating_add(300)
                    .min(1440 * 60);
                true
            }
            ("countdown", "reset") => {
                self.tick_timers(settings);
                self.countdown_running = false;
                self.countdown_remaining_secs = self.countdown_total_secs;
                true
            }
            ("awake", "toggle") => {
                self.awake.toggle(settings, Instant::now());
                true
            }
            ("awake", "extend") => {
                self.awake.extend(
                    awake::AWAKE_EXTEND_MINUTES,
                    settings.awake_keep_display,
                    Instant::now(),
                );
                true
            }
            ("focus", "toggle") => {
                self.tick_timers(settings);
                self.focus.with_mut(|s| s.toggle());
                self.sync_focus_mirrors();
                true
            }
            ("focus", "skip") => {
                self.tick_timers(settings);
                let event = self.focus.with_mut(|s| {
                    s.skip_phase();
                    FocusEvent::PhaseEnded(s.phase)
                });
                if matches!(event, Some(FocusEvent::PhaseEnded(_))) {
                    play_break_chime();
                }
                self.sync_focus_mirrors();
                true
            }
            ("focus", "reset") => {
                self.tick_timers(settings);
                self.focus.with_mut(|s| s.reset());
                self.sync_focus_mirrors();
                true
            }
            ("stats", "refresh") => {
                (self.cpu_pct, self.ram_pct) = self.stats.sample();
                telemetry::update_system_uptime_string(&mut self.stats_uptime);
                self.invalidate_top_processes();
                true
            }
            ("stats", "taskmgr") => {
                pins::launch("taskmgr.exe".to_owned());
                true
            }
            ("netspeed", "network_settings") => {
                pins::launch("ms-settings:network".to_owned());
                true
            }
            ("battery", "power_settings") => {
                pins::launch("ms-settings:batterysaver".to_owned());
                true
            }
            ("bluetoothbattery", "refresh") => {
                self.refresh_bluetooth_devices_forced(settings);
                true
            }
            ("bluetoothbattery", "bluetooth_settings") => {
                pins::launch("ms-settings:bluetooth".to_owned());
                true
            }
            ("storage", "explorer") => {
                pins::launch("explorer.exe".to_owned());
                true
            }
            ("storage", "disk_cleanup") => {
                let first_drive = self
                    .poll_snapshot()
                    .fixed_drives()
                    .first()
                    .map(|d| d.letter);
                pins::launch_disk_cleanup(first_drive);
                true
            }
            ("media", "prev") => {
                self.dispatch_media_command(VK_MEDIA_PREV_TRACK);
                true
            }
            ("media", "play_pause") => {
                self.dispatch_media_command(VK_MEDIA_PLAY_PAUSE);
                true
            }
            ("media", "next") => {
                self.dispatch_media_command(VK_MEDIA_NEXT_TRACK);
                true
            }
            ("audio", "mute") => {
                toggle_audio_mute();
                if !self.is_preview() {
                    (self.audio_vol, self.audio_muted) = telemetry::audio_snapshot_peek().audio;
                }
                self.tooltip_text = None;
                true
            }
            ("audio", "vol_down") => {
                adjust_audio_volume(-5);
                if !self.is_preview() {
                    (self.audio_vol, self.audio_muted) = telemetry::audio_snapshot_peek().audio;
                }
                self.tooltip_text = None;
                true
            }
            ("audio", "vol_up") => {
                adjust_audio_volume(5);
                if !self.is_preview() {
                    (self.audio_vol, self.audio_muted) = telemetry::audio_snapshot_peek().audio;
                }
                self.tooltip_text = None;
                true
            }
            ("audio", "sound_settings") => {
                pins::launch("ms-settings:sound".to_owned());
                true
            }
            ("brightness", "bright_down") => {
                if self
                    .brightness
                    .step_brightness(None, -5, settings.brightness_unison())
                    .is_some()
                {
                    self.tooltip_text = None;
                }
                true
            }
            ("brightness", "bright_up") => {
                if self
                    .brightness
                    .step_brightness(None, 5, settings.brightness_unison())
                    .is_some()
                {
                    self.tooltip_text = None;
                }
                true
            }
            ("brightness", "refresh") => {
                self.refresh_brightness_forced();
                true
            }
            ("brightness", "toggle_link") => true,
            ("powermode", action @ ("efficiency" | "balanced" | "performance")) => {
                let mode = match action {
                    "efficiency" => opentaskbar_platform::power_mode::PowerMode::BestEfficiency,
                    "performance" => opentaskbar_platform::power_mode::PowerMode::BestPerformance,
                    _ => opentaskbar_platform::power_mode::PowerMode::Balanced,
                };
                let ok = self
                    .power_mode
                    .lock()
                    .map(|mut ctrl| {
                        let source = ctrl.ensure_snapshot().source;
                        ctrl.set_power_mode(source, mode).is_ok()
                    })
                    .unwrap_or(false);
                if ok {
                    self.tooltip_text = None;
                }
                ok
            }
            ("quicksettings", "wifi") => {
                self.toggle_radio("wifi");
                true
            }
            ("quicksettings", "bluetooth") => {
                self.toggle_radio("bluetooth");
                true
            }
            ("quicksettings", "nightlight") => {
                if telemetry::toggle_night_light() {
                    self.night_light_on =
                        telemetry::read_night_light().unwrap_or(!self.night_light_on);
                    self.last_night_light_check = Some(Instant::now());
                } else {
                    pins::launch("ms-settings:nightlight".to_owned());
                }
                true
            }
            // Windows exposes no public Do Not Disturb toggle; open its settings page.
            ("quicksettings", "dnd") => {
                pins::launch("ms-settings:notifications".to_owned());
                true
            }
            ("keyboard", "next_layout") => {
                self.cycle_keyboard_layout(true);
                true
            }
            ("twitch" | "kick" | "social_youtube", "open") => {
                let Some(link) = self
                    .island_live_detail(id, settings)
                    .and_then(|live| live.link)
                else {
                    return false;
                };
                pins::launch(link.url);
                true
            }
            ("keyboard", act_id) if act_id.starts_with("select:") => {
                let Some(hkl) = act_id
                    .strip_prefix("select:")
                    .and_then(|s| s.parse::<isize>().ok())
                else {
                    return false;
                };
                if let Some(target) = self.keyboard_target_hwnd
                    && target != 0
                {
                    telemetry::activate_keyboard_layout_for(target, hkl);
                } else {
                    telemetry::activate_keyboard_layout(hkl);
                }
                self.keyboard_layouts_cache = None;
                true
            }
            ("social_youtube", "refresh") => {
                telemetry::refresh_youtube(&self.social, &settings.youtube_channel_id, true);
                true
            }
            ("social_youtube", "settings") => {
                self.open_settings_for_widget("social_youtube");
                true
            }
            ("social_twitch" | "social_kick" | "social_instagram" | "social_x", "refresh") => {
                if let Some(platform) = telemetry::SocialFollowerPlatform::from_widget_id(id) {
                    let handle = match platform {
                        telemetry::SocialFollowerPlatform::Twitch => {
                            settings.social_twitch_handle.as_str()
                        }
                        telemetry::SocialFollowerPlatform::Kick => {
                            settings.social_kick_handle.as_str()
                        }
                        telemetry::SocialFollowerPlatform::Instagram => {
                            settings.social_instagram_handle.as_str()
                        }
                        telemetry::SocialFollowerPlatform::X => settings.social_x_handle.as_str(),
                        telemetry::SocialFollowerPlatform::YouTube => {
                            settings.youtube_channel_id.as_str()
                        }
                    };
                    telemetry::refresh_social_follower(&self.social, platform, handle, true);
                }
                true
            }
            ("social_twitch" | "social_kick" | "social_instagram" | "social_x", "settings") => {
                self.open_settings_for_widget(id);
                true
            }
            ("twitch", "refresh") => {
                telemetry::refresh_twitch(&self.twitch, &twitch_channels(settings), true);
                true
            }
            ("twitch", "settings") => {
                self.open_settings_for_widget("twitch");
                true
            }
            ("kick", "refresh") => {
                telemetry::refresh_kick(&self.kick, &kick_channels(settings), true);
                true
            }
            ("kick", "settings") => {
                self.open_settings_for_widget("kick");
                true
            }
            _ => false,
        }
    }
}
