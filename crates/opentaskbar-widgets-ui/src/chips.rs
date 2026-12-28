// Legacy paths assume invariants established by the caller; migration tracked separately.
#![allow(clippy::unwrap_used)]
#![allow(
    clippy::duration_suboptimal_units,
    clippy::implicit_clone,
    clippy::redundant_closure_for_method_calls,
    clippy::single_match_else
)]
use crate::*;
use opentaskbar_core::i18n::StrTranslationExt as _;
use opentaskbar_core::settings::QuickSettingsGroup;
use opentaskbar_ui::atmosphere::SkyTime;
use opentaskbar_ui::chip_look::TailAction;
use opentaskbar_ui::media_style::MediaButtonAction;

pub const STOPWATCH_MIN_WIDTH_DIPS: f32 = 110.0;
pub const STOPWATCH_TEXT_LEFT_DIPS: f32 = 28.0;
pub const STOPWATCH_TEXT_GAP_DIPS: f32 = 2.0;
pub const TIMED_CHIP_BUTTON_MAX_DIPS: f32 = 25.0;
pub const TIMED_CHIP_BUTTON_INSET_DIPS: f32 = 7.0;

/// Resolves the localized layout display name for a chip badge code.
/// Japanese IME conversion-mode glyphs map back to ISO `"JA"` so the cached
/// layout table stays valid without re-querying `installed_keyboard_layouts()`.
pub(crate) fn keyboard_display_name(
    cached_layouts: Option<&[(isize, String, String)]>,
    code: &str,
    is_preview: bool,
    load_layouts: impl FnOnce() -> Vec<(isize, String, String)>,
) -> String {
    let lookup_code = telemetry::keyboard_layout_lookup_code(code);
    cached_layouts
        .and_then(|layouts| {
            layouts
                .iter()
                .find(|(_, c, _)| c == lookup_code)
                .map(|(_, _, d)| d.clone())
        })
        .unwrap_or_else(|| {
            if is_preview {
                return lookup_code.to_owned();
            }
            load_layouts()
                .into_iter()
                .find(|(_, c, _)| c == lookup_code)
                .map_or_else(|| lookup_code.to_owned(), |(_, _, d)| d)
        })
}

fn weather_tooltip(
    cache: &Mutex<telemetry::WeatherCache>,
    settings: &DockSettings,
) -> Option<String> {
    cache.lock().ok().and_then(|snap| {
        (!snap.temp_c.is_empty()).then(|| {
            let temp = weather_temperature(&snap, settings);
            format!("{} · {} · {}", snap.city, temp, snap.condition)
        })
    })
}

/// Formats a configured YouTube handle or `UC...` channel ID as the chip's fallback
/// label while live channel statistics are unavailable or awaiting an API token.
pub(crate) fn format_youtube_channel_label(channel_id: &str) -> String {
    let trimmed = channel_id.trim();
    if telemetry::normalize_social_handle(trimmed).is_none() {
        return loc::t(loc::Key::WidgetSocialYouTube).to_owned();
    }
    if trimmed.starts_with("UC") {
        trimmed.to_owned()
    } else {
        telemetry::format_social_handle(trimmed)
    }
}

/// Builds the `githubactivity` Dynamic Island pill with both PR and Issue counts.
/// Uses explicit [`IssueCount`] semantics: `Known(0)` always renders `"0"`, while
/// `Unknown` falls back to `last_known_issues` if present or `"–"` (en-dash), never `"0"`.
pub(crate) fn githubactivity_dev_pill_from_display(
    display: &GitHubActivityDisplay,
    last_known_issues: Option<u64>,
) -> WidgetChipSpec {
    let issue_count = display.issue_count();
    let (primary, secondary) = match (display.open_pull_requests, issue_count) {
        (Some(prs), IssueCount::Known(issues)) => (
            format::compact_count(u64::from(prs)),
            Some(format::compact_count(issues)),
        ),
        (Some(prs), IssueCount::Unknown) => {
            let (issues_text, _) =
                issue_count.display_text(last_known_issues, format::compact_count);
            (format::compact_count(u64::from(prs)), Some(issues_text))
        }
        (None, IssueCount::Known(issues)) => ("–".to_owned(), Some(format::compact_count(issues))),
        (None, IssueCount::Unknown) => {
            if display.state_key == "GitHubActivityLoading" {
                ("…".to_owned(), Some("…".to_owned()))
            } else {
                let (issues_text, _) =
                    issue_count.display_text(last_known_issues, format::compact_count);
                ("–".to_owned(), Some(issues_text))
            }
        }
    };
    WidgetChipSpec::IslandDevPill {
        icon: IslandDevIcon::PullRequest,
        primary,
        secondary,
        secondary_icon: Some(IslandDevIcon::Issue),
        secondary_positive: false,
        primary_mono: false,
        progress: None,
        heatmap_strip: None,
    }
}

/// Builds the `githubactivity` Dock PR & Issues chip using explicit [`IssueCount`] semantics.
/// Never fabricates `"0"` when `open_issues` is missing (`(Some, None)` -> `"–"` or last known muted).
pub(crate) fn githubactivity_pr_issues_chip_from_display(
    display: &GitHubActivityDisplay,
    last_known_issues: Option<u64>,
) -> WidgetChipSpec {
    let issue_count = display.issue_count();
    match (display.open_pull_requests, issue_count) {
        (Some(prs), IssueCount::Known(issues)) => WidgetChipSpec::GitHubPrIssues {
            prs: format::compact_count(u64::from(prs)),
            issues: format::compact_count(issues),
            available: true,
            issues_muted: display.stale,
        },
        (Some(prs), IssueCount::Unknown) => {
            let (issues, issues_muted) =
                issue_count.display_text(last_known_issues, format::compact_count);
            WidgetChipSpec::GitHubPrIssues {
                prs: format::compact_count(u64::from(prs)),
                issues,
                available: true,
                issues_muted,
            }
        }
        (None, IssueCount::Known(issues)) => WidgetChipSpec::GitHubPrIssues {
            prs: "–".to_owned(),
            issues: format::compact_count(issues),
            available: true,
            issues_muted: display.stale,
        },
        (None, IssueCount::Unknown) => {
            let (issues, _) = issue_count.display_text(last_known_issues, format::compact_count);
            WidgetChipSpec::GitHubPrIssues {
                prs: "–".to_owned(),
                issues,
                available: false,
                issues_muted: true,
            }
        }
    }
}

/// Horizontal span of the dock Media chip's seek bar, in chip-relative DIP.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MediaSeekBar {
    pub left: f32,
    pub width: f32,
}

impl MediaSeekBar {
    /// Seek ratio for a chip-relative x; presses on the time labels snap to the start or end.
    pub fn ratio_at(self, rel_x: f32) -> f32 {
        ((rel_x - self.left) / self.width).clamp(0.0, 1.0)
    }
}

/// The seek bar under a pointer at (`rel_x`, `rel_y`) DIP inside the dock Media chip, or `None`
/// outside the bottom timeline row. Hit-testing runs without DirectWrite, so the time labels use
/// the menu's width estimate; the painter's tabular digits stay within a DIP or two of it.
fn media_chip_seek_bar(
    width_dips: f32,
    height_dips: f32,
    elapsed_text: &str,
    duration_text: &str,
    rel_x: f32,
    rel_y: f32,
) -> Option<MediaSeekBar> {
    let font = opentaskbar_design::fonts::scaled_size(9.0);
    let row = media_timeline_row_layout(
        width_dips,
        height_dips,
        opentaskbar_ui::menu::estimate_text_width_dips(elapsed_text, font),
        opentaskbar_ui::menu::estimate_text_width_dips(duration_text, font),
    );
    // The row starts at the text band; the transport buttons sit above it, so
    // no upward slop may intercept their lower edge as a seek.
    let in_row = rel_y >= row.text_top && (row.elapsed_left..=row.duration_right).contains(&rel_x);
    (in_row && row.bar_width > 4.0).then_some(MediaSeekBar {
        left: row.bar_left,
        width: row.bar_width,
    })
}

pub use opentaskbar_ui::chip_spec::{
    CHIP_COUNTDOWN_RATIO_BITS, CHIP_FOCUS_IS_BREAK, CHIP_FOCUS_RATIO_BITS, CHIP_MEDIA_HINT,
    CHIP_STORAGE_RATIOS, MediaChipHint, chip_countdown_ratio, chip_focus_hint, chip_media_hint,
    chip_storage_ratio, set_chip_countdown_ratio, set_chip_focus_hint, set_chip_media_hint,
    set_chip_storage_ratios,
};

/// Formats fixed drives for `WidgetChipSpec::Storage`, separating `StorageCompactMode`
/// (`primary_only`: show only primary drive `C:`) from `WidgetDensityMode::Compact`
/// (`density_compact`: keep all drives up to 3 in a compact `C: 48%  D: 53%` layout without
/// verbose `240 / 465 GB` subtitles).
pub fn build_storage_chip_drives(
    fixed_drives: &[telemetry::DriveSpace],
    primary_only: bool,
    density_compact: bool,
) -> (Vec<(String, String)>, HashMap<String, f32>) {
    let mut ratios = HashMap::new();
    let max_drives = if primary_only { 1 } else { 3 };
    let drives = fixed_drives
        .iter()
        .take(max_drives)
        .map(|d| {
            let key = format!("{}:", d.letter);
            let used = (d.total_gb - d.free_gb).max(0.0);
            let used_ratio = (used / d.total_gb.max(1.0)).clamp(0.0, 1.0) as f32;
            ratios.insert(key.clone(), used_ratio);
            let subtitle = if density_compact {
                // Dock painter draws `C:` + `48%` + usage bar; omitting the capacity pair keeps
                // multiple drives compact (`C: 48%  D: 53%`) instead of dropping `D:`.
                String::new()
            } else {
                let pair = d.format_capacity_pair();
                if primary_only {
                    pair.split(" / ").next().unwrap_or(&pair).to_owned()
                } else {
                    pair
                }
            };
            (key, subtitle)
        })
        .collect();
    (drives, ratios)
}

/// Returns the single configured channel's cached status when exactly one channel is configured.
pub fn twitch_single_channel<'a>(
    configured_channels: &[String],
    cache: &'a telemetry::TwitchCache,
) -> Option<&'a telemetry::TwitchChannelStatus> {
    if configured_channels.len() != 1 {
        return None;
    }
    cache
        .channels
        .iter()
        .find(|channel| channel.login == configured_channels[0])
}

/// Formats a localized compact follower readout (e.g. `4.8M followers`).
pub fn format_twitch_followers(followers: u64) -> String {
    loc::t(loc::Key::TwitchFollowers.arg(&telemetry::format_twitch_count(followers)))
}

pub(crate) fn stream_empty_status<T>(
    configured: &[String],
    cached: &[T],
    failed: bool,
    setup: loc::Key,
) -> Option<loc::Key> {
    if configured.is_empty() {
        Some(setup)
    } else if cached.is_empty() {
        Some(if failed {
            loc::Key::SystemDataUnavailable
        } else {
            loc::Key::AiUsageStatusLoading
        })
    } else {
        None
    }
}

pub(crate) fn stream_viewers(count: u64, unknown: bool) -> String {
    if unknown {
        "–".to_owned()
    } else {
        telemetry::format_social_compact_count(count)
    }
}

/// Primary compact label shown on the Twitch dock chip and Dynamic Island headline:
/// - Unconfigured or before the first poll completes: `–`
/// - 1 channel configured: `● <viewers>` when live, `<followers>` when offline & known, else `–`
/// - Multiple channels: `● <live_count>` when any live, else `0`
pub fn twitch_primary_label(
    configured_channels: &[String],
    cache: &telemetry::TwitchCache,
) -> String {
    if configured_channels.is_empty() || cache.channels.is_empty() {
        return "–".to_owned();
    }
    if configured_channels.len() == 1 {
        return match twitch_single_channel(configured_channels, cache) {
            Some(channel) if channel.is_live => {
                format!(
                    "● {}",
                    stream_viewers(channel.viewers, channel.viewers_unknown)
                )
            }
            Some(channel) => channel
                .followers
                .map_or_else(|| "–".to_owned(), telemetry::format_twitch_count),
            None => "–".to_owned(),
        };
    }
    let live_count = cache.live_count();
    if live_count > 0 {
        format!("● {live_count}")
    } else {
        "0".to_owned()
    }
}

fn quote_chip_status(key: &str) -> String {
    match key {
        "CurrencyLoading" | "CryptoLoading" => loc::t(loc::Key::AiUsageStatusLoading).to_owned(),
        _ => loc::t(key).to_owned(),
    }
}

pub(crate) fn currency_spec(display: CurrencyDisplay) -> WidgetChipSpec {
    WidgetChipSpec::Currency {
        pair: display.pair,
        rate: display.rate,
        change: display.change,
        change_positive: display.change_positive,
        stale: display.stale,
        status: quote_chip_status(display.status_key),
    }
}

pub(crate) fn crypto_spec(display: CryptoDisplay) -> WidgetChipSpec {
    let icon = opentaskbar_design::brand_paths::crypto_brand_path(&display.symbol)
        .or_else(|| opentaskbar_design::icons::lucide("IconZap"))
        .map_or(WidgetIcon::Glyph(0xE945), |path| {
            WidgetIcon::PathData(path.to_owned())
        });
    WidgetChipSpec::Crypto {
        icon,
        symbol: display.symbol,
        pair: display.pair,
        price: display.price,
        change: display.change,
        period: display.period_label,
        change_positive: display.change_positive,
        stale: display.stale,
        status: quote_chip_status(display.status_key),
    }
}

pub(crate) fn stock_market_spec(display: StockMarketDisplay) -> WidgetChipSpec {
    let icon = opentaskbar_design::brand_paths::stock_brand_path(&display.symbol)
        .map_or(WidgetIcon::Glyph(0xE9D9), |path| {
            WidgetIcon::PathData(path.to_owned())
        });
    WidgetChipSpec::StockMarket {
        icon,
        symbol: display.symbol,
        price: display.price,
        change: display.change,
        change_positive: display.change_positive,
        freshness: display.freshness,
        stale: display.stale,
        status: quote_chip_status(display.status_key),
    }
}

/// Reason why an analytics chip has no count yet.
pub(crate) fn analytics_status(
    analytics: &telemetry::AnalyticsProviderMeta,
    snap: &telemetry::AnalyticsSnapshot,
    settings: &DockSettings,
) -> &'static str {
    loc::t(if !telemetry::analytics_has_api_key(analytics.id) {
        "AnalyticsApiKeyMissing"
    } else if analytics.requires_site_id && telemetry::plausible_site_id(settings).is_empty() {
        "AnalyticsSiteMissing"
    } else if snap.loading {
        "AiUsageStatusLoading"
    } else if let Some(err) = snap.error {
        err.status_key()
    } else {
        "AnalyticsStatusUnavailable"
    })
}

impl WidgetRuntime {
    fn crypto_chip(&self, raw_id: &str, settings: &DockSettings, daily: bool) -> WidgetChipSpec {
        let mut display =
            crypto_display_for_widget_from_shared(&self.crypto, raw_id, settings, false);
        if daily {
            display.change = display
                .watchlist
                .iter()
                .find(|asset| asset.symbol == display.symbol)
                .and_then(|asset| asset.day_change.clone());
            display.change_positive = display
                .change
                .as_deref()
                .is_some_and(|change| change.starts_with('+'));
        }
        crypto_spec(display)
    }

    fn gitstatus_dev_pill(&self, id: &str) -> WidgetChipSpec {
        let display = self.git_status_display_for_id(id);
        let primary = display
            .branch
            .clone()
            .or_else(|| display.repository_name.clone())
            .unwrap_or_else(|| loc::t(loc::Key::WidgetGitStatus).to_owned());
        let secondary = display.changed_files.map(|changed| {
            if changed == 0 {
                loc::t(loc::Key::GitStatusClean).to_owned()
            } else {
                loc::t(loc::Key::GitStatusChangedFiles.arg(&changed.to_string()))
            }
        });
        WidgetChipSpec::IslandDevPill {
            icon: IslandDevIcon::GitBranch,
            primary,
            secondary,
            secondary_icon: None,
            secondary_positive: false,
            primary_mono: true,
            progress: None,
            heatmap_strip: None,
        }
    }

    fn githubactivity_dev_pill(&self, id: &str) -> WidgetChipSpec {
        let display = self.github_activity_display_for_id(id);
        githubactivity_dev_pill_from_display(&display, None)
    }

    fn githubactivity_pr_issues_chip(&self, id: &str) -> WidgetChipSpec {
        let display = self.github_activity_display_for_id(id);
        githubactivity_pr_issues_chip_from_display(&display, None)
    }

    /// Resolve instance-specific productivity pages before falling back to generic Dock chips.
    pub fn island_chip_spec(
        &self,
        id: &str,
        settings: &DockSettings,
        is_dark: bool,
    ) -> WidgetChipSpec {
        if let Some(chip) = self.productivity_chip(id, settings) {
            return WidgetChipSpec::IslandProductivity(chip);
        }
        if let Some(widget) = telemetry::DeveloperWidget::from_id(id) {
            if self.is_preview()
                && let Some(data) = self.preview_dev_data.as_ref().and_then(|m| m.get(&widget))
            {
                return super::developer::island_chip_from_data(widget, Some(data), None);
            }
            return super::developer::island_chip(widget, settings);
        }
        let canonical = canonical_widget_id(id);
        if let Some(analytics) = telemetry::analytics_provider_meta(canonical) {
            let snap = self
                .analytics
                .lock()
                .ok()
                .map(|cache| cache.snapshot(analytics.id))
                .unwrap_or_default();
            let value_text = match snap.primary_count {
                Some(count) => crate::format::compact_count(count),
                None if snap.loading => "…".to_owned(),
                None => "–".to_owned(),
            };
            let icon = match analytics.id {
                "dev_plausible" => IslandDevIcon::Plausible,
                "dev_datafast" => IslandDevIcon::DataFast,
                _ => IslandDevIcon::Dub,
            };
            return WidgetChipSpec::IslandDevPill {
                icon,
                primary: analytics.short.to_owned(),
                secondary: Some(value_text),
                secondary_icon: None,
                secondary_positive: false,
                primary_mono: false,
                progress: None,
                heatmap_strip: None,
            };
        }
        match canonical {
            "gitstatus" => self.gitstatus_dev_pill(id),
            "githubactivity" => self.githubactivity_dev_pill(id),
            "crypto" => self.crypto_chip("crypto", settings, true),
            // The island keeps the original chip, whatever the dock look is.
            _ => self.original_chip_spec(id, settings, is_dark),
        }
    }

    pub(super) fn youtube_chip(
        &self,
        configured: bool,
        channel_id: &str,
        is_dark: bool,
    ) -> WidgetChipSpec {
        let snap = self
            .social
            .lock()
            .ok()
            .map(|g| g.youtube.clone())
            .unwrap_or_default();
        let (playback, ambient) = if configured && snap.data.is_some() {
            let media = self.media_snapshot();
            let detail = youtube_live_detail(configured, channel_id, &snap, &media);
            let ambient = detail.active.then(|| LiveAmbient {
                playing: media.playing,
                palette: self
                    .media_palette
                    .lock()
                    .unwrap_or_else(|err| err.into_inner())
                    .resolve(detail.thumbnail_revision, detail.thumbnail.as_deref())
                    .unwrap_or_else(|| live_brand_palette(detail.platform)),
            });
            (video_playback_pill(&detail), ambient)
        } else {
            (None, None)
        };
        let (label, value_text) = if let Some(stats) = snap.data {
            let count = if stats.hidden_subscriber_count {
                "–".to_owned()
            } else {
                telemetry::format_social_compact_count(stats.subscriber_count)
            };
            (stats.title, count)
        } else {
            (format_youtube_channel_label(channel_id), "–".to_owned())
        };
        WidgetChipSpec::Social {
            widget_id: telemetry::SOCIAL_YOUTUBE_ID,
            brand_color: ai_provider_color_for_theme(telemetry::SOCIAL_YOUTUBE_ID, is_dark),
            label,
            value_text,
            configured,
            playback,
            ambient,
        }
    }

    /// Shared per-refresh wall clock: every world-clock chip and tooltip in one refresh
    /// reuses one `GetLocalTime`/`GetSystemTime` pair instead of re-querying per widget.
    pub(crate) fn live_city_time(&self, city: telemetry::WorldCity) -> telemetry::WorldCityTime {
        self.clock_sample_now().city_time(city)
    }

    /// Shared per-refresh battery reading for the chip, its tooltip and `tick`.
    pub(crate) fn battery_info(&self) -> telemetry::BatteryInfo {
        if self.is_preview() {
            if let Ok(guard) = self.preview_battery.lock()
                && let Some(override_info) = *guard
            {
                return override_info;
            }
            return telemetry::BatteryInfo {
                has_battery: false,
                percent: 100,
                on_ac: true,
                charging: false,
                saver_enabled: None,
                life_secs: None,
            };
        }
        self.battery_sample.get_or_sample(telemetry::sample_battery)
    }

    /// Sets a synthetic battery override for isolated preview runtimes only.
    pub fn set_preview_battery(&self, info: Option<telemetry::BatteryInfo>) {
        if !self.is_preview() {
            return;
        }
        if let Ok(mut guard) = self.preview_battery.lock() {
            *guard = info;
        }
    }

    /// Chip of a widget without its opt-in dock look.
    pub(crate) fn original_chip_spec(
        &self,
        id: &str,
        settings: &DockSettings,
        is_dark: bool,
    ) -> WidgetChipSpec {
        let pal = opentaskbar_design::active_palette(is_dark);
        if let Some(widget) = telemetry::DeveloperWidget::from_id(id) {
            return super::developer::chip(widget, settings, is_dark);
        }
        if custom_widgets::is_custom(id) {
            let pal = opentaskbar_design::active_palette(is_dark);
            let details = custom_widgets::details(id);
            let fallback_icon =
                custom_widgets::icon_for(&custom_widgets::CustomChip::default(), id, settings);
            if !custom_widgets::is_approved(id, settings) {
                return WidgetChipSpec::Custom {
                    label: loc::t(loc::Key::WidgetApprovalRequired).to_owned(),
                    value: "!".to_owned(),
                    ratio: None,
                    icon: fallback_icon,
                    color: pal.warning,
                    details,
                };
            }
            return match custom_widgets::chip(id) {
                Some(chip) => {
                    let icon = custom_widgets::icon_for(&chip, id, settings);
                    WidgetChipSpec::Custom {
                        label: chip.label,
                        value: chip.value,
                        ratio: chip.ratio,
                        icon,
                        color: pal.widget_accent,
                        details,
                    }
                }
                None => {
                    let error = custom_widgets::error(id);
                    WidgetChipSpec::Custom {
                        label: error
                            .clone()
                            .unwrap_or_else(|| loc::t(loc::Key::AiUsageStatusLoading).to_owned()),
                        value: if error.is_some() { "–" } else { "…" }.to_owned(),
                        ratio: None,
                        icon: fallback_icon,
                        color: pal.danger,
                        details,
                    }
                }
            };
        }
        let raw_id = id;
        let id = if email::is_email_widget_id(raw_id) {
            "email"
        } else {
            canonical_widget_id(raw_id)
        };
        if let Some(analytics) = telemetry::analytics_provider_meta(id) {
            let snap = self
                .analytics
                .lock()
                .ok()
                .map(|cache| cache.snapshot(analytics.id))
                .unwrap_or_default();
            let value_text = match snap.primary_count {
                Some(count) => crate::format::compact_count(count),
                None if snap.loading => "…".to_owned(),
                None => "–".to_owned(),
            };
            let trend_text = snap
                .primary_count
                .and_then(|_| snap.trend_pct.and_then(telemetry::format_trend_pct));
            let trend_positive = snap
                .primary_count
                .and_then(|_| telemetry::trend_is_positive(snap.trend_pct));
            return WidgetChipSpec::Analytics {
                provider_id: analytics.id,
                brand_color: ai_provider_color_for_theme(analytics.id, is_dark),
                label: format!("{} · {}", analytics.short, analytics.period_short),
                value_text,
                trend_text,
                trend_positive,
                active: telemetry::analytics_snapshot_is_active(&snap),
            };
        }
        if let Some(ai) = telemetry::ai_provider_meta(id) {
            let pal = opentaskbar_design::active_palette(is_dark);
            let snap = self
                .ai_usage
                .lock()
                .ok()
                .and_then(|g| g.providers.get(ai.id).cloned())
                .unwrap_or_default();
            let ring = resolved_ai_usage_ring(settings, ai.id);
            let ordered = order_ai_windows(&snap.windows, ring);
            let bar_accent = |used: f32| -> Rgb {
                opentaskbar_design::level_color(
                    &pal,
                    opentaskbar_design::remaining_quota_ratio(used),
                )
            };
            let spec = match ai.id {
                "aiusage_claude" | "aiusage_codex" | "aiusage_ollama"
                    if ai.id != "aiusage_ollama" || !snap.windows.is_empty() =>
                {
                    let s_win = snap.windows.iter().find(|w| w.label == "5h");
                    let w_win = snap.windows.iter().find(|w| w.label == "7d");
                    let s_used = s_win.map(|w| w.used);
                    let w_used = w_win.map(|w| w.used);
                    let now_secs = self.unix_secs_now();
                    let reset = |win: Option<&telemetry::AiWindowData>| {
                        win.map_or_else(|| "–".to_owned(), |w| w.live_reset_text(now_secs))
                    };
                    let s_row = (
                        loc::t(loc::Key::AiUsageSessionShort).to_owned(),
                        s_used,
                        s_used.map_or(pal.text_secondary, bar_accent),
                        reset(s_win),
                    );
                    let w_row = (
                        loc::t(loc::Key::AiUsageWeeklyShort).to_owned(),
                        w_used,
                        w_used.map_or(pal.text_secondary, bar_accent),
                        reset(w_win),
                    );
                    let (rows, session_row) = match ring {
                        AiUsageRing::Session => (vec![s_row, w_row], 0),
                        AiUsageRing::Weekly => (vec![w_row, s_row], 1),
                        AiUsageRing::Highest | AiUsageRing::Unknown => {
                            if match (w_used, s_used) {
                                (Some(w), Some(s)) => w > s,
                                (Some(_), None) => true,
                                _ => false,
                            } {
                                (vec![w_row, s_row], 1)
                            } else {
                                (vec![s_row, w_row], 0)
                            }
                        }
                    };
                    WidgetChipSpec::AiDual {
                        provider_id: ai.id,
                        brand_color: Some(ai_provider_color_for_theme(ai.id, is_dark)),
                        rows,
                        session_row,
                        percent: telemetry::AiPercentMode::for_provider(settings, ai.id),
                    }
                }
                "aiusage_cursor" => {
                    // Exact reference AiUsageWidget.cs: Cursor shows a single long window row (`30d` / `7d`).
                    let win = ordered.first();
                    let used = win.map(|w| w.used);
                    let default_lbl = match ring {
                        AiUsageRing::Session => "5h",
                        AiUsageRing::Weekly => "7d",
                        AiUsageRing::Highest | AiUsageRing::Unknown => "30d",
                    };
                    WidgetChipSpec::AiDual {
                        provider_id: ai.id,
                        brand_color: Some(ai_provider_color_for_theme(ai.id, is_dark)),
                        rows: vec![(
                            ai_period_label(win.map_or(default_lbl, |w| w.label.as_str())),
                            used,
                            used.map_or(pal.text_secondary, bar_accent),
                            win.map_or_else(
                                || "–".to_owned(),
                                |w| w.live_reset_text(self.now_unix_secs()),
                            ),
                        )],
                        session_row: 0,
                        percent: telemetry::AiPercentMode::Off,
                    }
                }
                "aiusage_opencode" => {
                    crate::opencode::build_opencode_chip_spec(&snap, settings, &pal)
                }
                "aiusage_copilot" => {
                    let brand = ai_provider_color_for_theme("aiusage_copilot", is_dark);
                    if let Some(w) = ordered.first() {
                        let col = bar_accent(w.used);
                        WidgetChipSpec::AiCopilot {
                            value_text: format_percent(
                                (opentaskbar_design::remaining_quota_ratio(w.used) * 100.0).round()
                                    as u32,
                            ),
                            meta_text: w.live_reset_text(self.now_unix_secs()),
                            used: Some(w.used),
                            bar_color: col,
                        }
                    } else {
                        WidgetChipSpec::AiCopilot {
                            value_text: "–".to_owned(),
                            meta_text: if snap.has_cred {
                                loc::t(loc::Key::SystemDataUnavailable).to_owned()
                            } else {
                                loc::t(loc::Key::AiUsageStatusSignIn).to_owned()
                            },
                            used: None,
                            bar_color: brand,
                        }
                    }
                }
                "aiusage_deepseek" | "aiusage_kimi" | "aiusage_ollama" | "aiusage_openrouter" => {
                    WidgetChipSpec::AiBalance {
                        credit_ratio: snap.credit_ratio,
                        provider_id: ai.id,
                        name: ai.short,
                        brand_color: ai_provider_color_for_theme(ai.id, is_dark),
                        value_text: snap.balance_text.unwrap_or_else(|| "–".to_owned()),
                    }
                }
                _ => WidgetChipSpec::AiDual {
                    provider_id: ai.id,
                    brand_color: Some(ai_provider_color_for_theme(ai.id, is_dark)),
                    rows: vec![(
                        ai_period_label("5h"),
                        None,
                        pal.text_secondary,
                        "–".to_owned(),
                    )],
                    session_row: 0,
                    percent: telemetry::AiPercentMode::Off,
                },
            };
            let style = settings.ai_widget_style(ai.id);
            if style.appearance.is_original() {
                return spec;
            }
            return WidgetChipSpec::AiStyled {
                base: Box::new(spec),
                appearance: style.appearance,
                show_reset: style.show_reset,
            };
        }

        match id {
            "worldclock" => {
                let city = self.worldclock_chip_city(raw_id, settings);
                let now = self.live_city_time(city);
                WidgetChipSpec::WorldClock {
                    code: now.city.code.to_owned(),
                    city: now.city.name.to_owned(),
                    time: now.formatted_time(settings.clock_24_hour),
                    utc_offset: now.utc_offset_label(),
                    is_night: now.is_night,
                    hour_bucket: now.hour,
                }
            }
            "clock" => clock_chip_spec_at(settings, self.local_clock_info()),
            "weather" => {
                // Opt-in styled appearances read cached metrics already fetched for the flyout.
                let cache = self.weather_cache_for_widget(raw_id, settings);
                let (
                    available,
                    loading,
                    kind,
                    city,
                    condition,
                    formatted_temp,
                    formatted_range,
                    style,
                ) = cache
                    .lock()
                    .map(|snap| {
                        (
                            !snap.temp_c.is_empty(),
                            snap.loading,
                            snap.kind,
                            snap.city.clone(),
                            snap.condition.clone(),
                            weather_temperature(&snap, settings),
                            weather_range(&snap, settings),
                            crate::weather_style::build_weather_style_data(&snap, settings),
                        )
                    })
                    .unwrap_or_default();
                let place = if city.is_empty() {
                    settings.weather_city_for_widget(raw_id).unwrap_or_default()
                } else {
                    city
                };
                let condition = if available {
                    condition
                } else if place.is_empty() && !loading {
                    loc::t(loc::Key::PrayerCityLabel).to_owned()
                } else if loading {
                    loc::t(loc::Key::WeatherLoading).to_owned()
                } else {
                    loc::t(loc::Key::WeatherUnavailable).to_owned()
                };
                let icon_color = weather_icon_color(kind, is_dark);
                WidgetChipSpec::Weather {
                    sky_time: if available {
                        SkyTime::from_minutes(telemetry::local_minutes_of_day())
                    } else {
                        SkyTime::default()
                    },
                    available,
                    icon_only: weather_icon_only(settings),
                    icon_color,
                    kind,
                    temp: formatted_temp,
                    place,
                    condition,
                    today_range: (!formatted_range.is_empty()).then_some(formatted_range),
                    style,
                }
            }
            "currency" => {
                // `raw_id` keeps the pair of an additional `currency:<BASE>-<QUOTE>` chip.
                currency_spec(self.currency_widget_display(raw_id, settings))
            }
            "crypto" => self.crypto_chip(raw_id, settings, false),
            "stockmarket" => {
                stock_market_spec(self.stock_market_widget_display(raw_id, settings, false))
            }
            "gitstatus" => self.gitstatus_dev_pill(raw_id),
            "githubactivity" => self.githubactivity_pr_issues_chip(raw_id),
            "email" => {
                let display = email_activity_display_from_shared(&self.email_activity);
                let account = email::email_account_for_page(&display, raw_id);
                let signed_out = email::email_page_needs_auth(&display, account);
                let provider =
                    account.map_or(telemetry::EmailProvider::Generic, |acct| acct.provider);
                let address = account.map(|acct| acct.address.clone()).unwrap_or_default();
                let unread_count =
                    account.and_then(|acct| acct.unread_count.filter(|_| !acct.stale));
                let [sign_in_label, settings_label] = loc::t([
                    loc::Key::GitHubActivityConnectButton,
                    loc::Key::EmailGoToSettingsShort,
                ]);
                WidgetChipSpec::Email {
                    provider,
                    address,
                    unread_count,
                    signed_out,
                    sign_in_label,
                    settings_label,
                }
            }
            "dayprogress" => {
                let (day, _, _, left) = self.day_progress_metrics();
                let left_suffix = loc::t(loc::Key::WidgetDurationHour.arg(&left.to_string()));
                WidgetChipSpec::DayProgress {
                    ratio: day,
                    percent: day_progress_percent_text(day),
                    unit: format!("{} · {left_suffix}", loc::t(loc::Key::DayProgressUnit)),
                    mode: settings.period_progress_chip_mode("dayprogress"),
                }
            }
            "weekprogress" | "monthprogress" | "yearprogress" => {
                let detail = self.day_progress_detail();
                let (ratio, unit_key, left_days) = match id {
                    "weekprogress" => (
                        detail.week_ratio,
                        "WeekProgressUnit",
                        detail.week_remaining_days(),
                    ),
                    "monthprogress" => (
                        detail.month_ratio,
                        "MonthProgressUnit",
                        detail.month_remaining_days(),
                    ),
                    _ => (
                        detail.year_ratio,
                        "YearProgressUnit",
                        detail.year_remaining_days(),
                    ),
                };
                let left_suffix = loc::t(loc::Key::WidgetDurationDay.arg(&left_days.to_string()));
                WidgetChipSpec::DayProgress {
                    ratio,
                    percent: day_progress_percent_text(ratio),
                    unit: format!("{} · {left_suffix}", loc::t(unit_key)),
                    mode: settings.period_progress_chip_mode(id),
                }
            }
            "prayer" => {
                let configured = self.prayer_chip_location(raw_id, settings).is_some();
                let moment = self.prayer_moment_for(raw_id, settings);
                let cache = self.prayer_cache_for(raw_id, settings);
                let (next_name, next_time, countdown, city) = match (&moment, &cache) {
                    (Some(m), Some(c)) => {
                        let day = &c.days[m.next_day_index];
                        let offset = day.event(m.next).1;
                        (
                            m.next.localized(),
                            telemetry::format_prayer_time(
                                m.next_utc_min,
                                offset,
                                settings.clock_24_hour,
                            ),
                            Some(telemetry::prayer_remaining_text(settings, m.remaining_min)),
                            if c.city.is_empty() {
                                self.prayer_chip_location(raw_id, settings)
                                    .map(|(_, city)| city)
                                    .unwrap_or_default()
                            } else {
                                c.city.clone()
                            },
                        )
                    }
                    _ => (
                        String::new(),
                        String::new(),
                        None,
                        self.prayer_chip_location(raw_id, settings)
                            .map(|(_, city)| city)
                            .unwrap_or_default(),
                    ),
                };
                let available = moment.is_some();
                let status = if !configured {
                    Some(loc::t(loc::Key::PrayerCityLabel).to_owned())
                } else if !available && self.prayer_fetching_for(raw_id, settings) {
                    Some(loc::t(loc::Key::PrayerStatusFetching).to_owned())
                } else if !available {
                    let key = self
                        .prayer_error_status_key_for(raw_id, settings)
                        .unwrap_or("PrayerUnavailable");
                    Some(loc::t(key).to_owned())
                } else {
                    None
                };
                WidgetChipSpec::Prayer {
                    available,
                    period: moment.map(|m| m.period),
                    next_name,
                    next_time,
                    countdown,
                    city,
                    status,
                }
            }
            "stopwatch" => WidgetChipSpec::Timed {
                is_focus: false,
                running: self.stopwatch_running,
                text: format_mm_ss_cs(self.stopwatch_secs, self.stopwatch_cs),
            },
            "countdown" => {
                let ratio = if self.countdown_total_secs > 0 {
                    (self.countdown_remaining_secs as f32 / self.countdown_total_secs as f32)
                        .clamp(0.0, 1.0)
                } else {
                    0.0
                };
                set_chip_countdown_ratio(ratio);
                WidgetChipSpec::Timed {
                    is_focus: false,
                    running: self.countdown_running,
                    text: format_mm_secs(self.countdown_remaining_secs),
                }
            }
            "focus" => {
                let snapshot = self.focus.snapshot();
                let is_break = snapshot.phase == FocusPhase::Break;
                let total = if is_break {
                    snapshot.break_minutes.max(1) * 60
                } else {
                    snapshot.focus_minutes.max(1) * 60
                };
                let ratio = (snapshot.remaining_secs as f32 / total as f32).clamp(0.0, 1.0);
                set_chip_focus_hint(is_break, ratio);
                // Chip text stays tabular; phase/session are exposed in the flyout/island.
                WidgetChipSpec::Timed {
                    is_focus: true,
                    running: snapshot.running,
                    text: format_mm_secs(snapshot.remaining_secs),
                }
            }
            "stats" => {
                let pal = opentaskbar_design::active_palette(is_dark);
                let appearance = settings.stats_appearance.resolved();
                let alert_colors = settings.stats_alert_colors;
                let show_cpu = settings.stats_meters & 1 != 0;
                let show_ram = settings.stats_meters & 2 != 0;
                let show_gpu = settings.stats_meters & 16 != 0;
                let show_gpu_temp = settings.stats_meters & 32 != 0;
                let gpu_ready = gpu_metrics_visible(self.gpu_samples, self.gpu_misses);
                let [cpu_label, ram_label, gpu_label] = loc::t([
                    loc::Key::StatsCpuShort,
                    loc::Key::StatsRamShort,
                    loc::Key::StatsGpuShort,
                ]);
                let unit = settings.effective_stats_temperature_unit();
                let mut columns = Vec::with_capacity(4);
                let mut histories = Vec::new();
                let mut temp_text = None;

                if appearance.is_original() {
                    if show_cpu {
                        columns.push(SystemStatColumn {
                            label: cpu_label,
                            value_text: format_percent(self.cpu_pct),
                            ratio: (self.cpu_pct as f32 / 100.0).clamp(0.0, 1.0),
                            bar_color: threshold_color(&pal, self.cpu_pct, pal.widget_blue),
                            warm_text: self.cpu_pct >= 85,
                        });
                    }
                    if show_ram {
                        columns.push(SystemStatColumn {
                            label: ram_label,
                            value_text: format_percent(self.ram_pct),
                            ratio: (self.ram_pct as f32 / 100.0).clamp(0.0, 1.0),
                            bar_color: threshold_color(&pal, self.ram_pct, pal.widget_accent),
                            warm_text: self.ram_pct >= 85,
                        });
                    }
                    if show_gpu && gpu_ready {
                        columns.push(SystemStatColumn {
                            label: gpu_label,
                            value_text: format_percent(self.gpu_pct),
                            ratio: (self.gpu_pct as f32 / 100.0).clamp(0.0, 1.0),
                            bar_color: threshold_color(&pal, self.gpu_pct, pal.success),
                            warm_text: self.gpu_pct >= 85,
                        });
                    }
                    if show_gpu_temp && let Some(c) = self.gpu_temp_c {
                        let unit_lbl = match unit {
                            opentaskbar_core::settings::TemperatureUnit::Celsius
                            | opentaskbar_core::settings::TemperatureUnit::Unknown => {
                                loc::t(loc::Key::GpuCelsius)
                            }
                            opentaskbar_core::settings::TemperatureUnit::Fahrenheit => {
                                loc::t(loc::Key::GpuFahrenheit)
                            }
                        };
                        let temp_bar_color = match self.gpu_thermal_state {
                            2 => pal.danger,
                            1 => pal.warning,
                            _ => pal.success,
                        };
                        columns.push(SystemStatColumn {
                            label: unit_lbl,
                            value_text: telemetry::format_temperature(f64::from(c), unit),
                            ratio: (c as f32 / 100.0).clamp(0.0, 1.0),
                            bar_color: temp_bar_color,
                            warm_text: self.gpu_thermal_state >= 1,
                        });
                    }
                } else {
                    let want_history =
                        appearance == opentaskbar_core::settings::SystemStatsAppearance::Sparklines;
                    let cpu_base = (0x3b, 0x8e, 0xf3);
                    let ram_base = (0x2a, 0xb5, 0x8a);
                    let gpu_base = (0x8b, 0x75, 0xf6);
                    if show_cpu {
                        columns.push(SystemStatColumn {
                            label: cpu_label,
                            value_text: format_percent(self.cpu_pct),
                            ratio: (self.cpu_pct as f32 / 100.0).clamp(0.0, 1.0),
                            bar_color: resource_styles::stats_opt_in_tone(
                                &pal,
                                self.cpu_pct,
                                cpu_base,
                                alert_colors,
                            ),
                            warm_text: alert_colors && self.cpu_pct >= 80,
                        });
                        if want_history {
                            histories.push(resource_styles::trailing_sparkline_samples(
                                &self.stats.cpu_history.as_vec(),
                            ));
                        }
                    }
                    if show_ram {
                        columns.push(SystemStatColumn {
                            label: ram_label,
                            value_text: format_percent(self.ram_pct),
                            ratio: (self.ram_pct as f32 / 100.0).clamp(0.0, 1.0),
                            bar_color: resource_styles::stats_opt_in_tone(
                                &pal,
                                self.ram_pct,
                                ram_base,
                                alert_colors,
                            ),
                            warm_text: alert_colors && self.ram_pct >= 80,
                        });
                        if want_history {
                            histories.push(resource_styles::trailing_sparkline_samples(
                                &self.stats.ram_history.as_vec(),
                            ));
                        }
                    }
                    if show_gpu && gpu_ready {
                        columns.push(SystemStatColumn {
                            label: gpu_label,
                            value_text: format_percent(self.gpu_pct),
                            ratio: (self.gpu_pct as f32 / 100.0).clamp(0.0, 1.0),
                            bar_color: resource_styles::stats_opt_in_tone(
                                &pal,
                                self.gpu_pct,
                                gpu_base,
                                alert_colors,
                            ),
                            warm_text: alert_colors && self.gpu_pct >= 80,
                        });
                        if want_history {
                            histories.push(resource_styles::trailing_sparkline_samples(
                                &self.stats.gpu_history.as_vec(),
                            ));
                        }
                    }
                    if show_gpu_temp && let Some(c) = self.gpu_temp_c {
                        temp_text = Some(telemetry::format_temperature(f64::from(c), unit));
                    }
                }
                WidgetChipSpec::SystemStats {
                    columns,
                    appearance,
                    alert_colors,
                    temp_text,
                    temp_alert: self.gpu_thermal_state,
                    histories,
                }
            }
            "netspeed" => {
                let unit = settings.net_speed_unit.resolved();
                let decimals = settings.net_speed_show_decimals;
                let rate = |sample: Option<u64>| {
                    sample.map_or_else(
                        || "–".to_owned(),
                        |bps| network_speed_text_with(Some(bps), unit, decimals),
                    )
                };
                let down = rate(self.net.rx_bps);
                let up = rate(self.net.tx_bps);
                let peak = self
                    .net_down_history
                    .iter()
                    .chain(&self.net_up_history)
                    .copied()
                    .max()
                    .unwrap_or(0)
                    .max(64 * 1024) as f32;
                let down_history: Vec<f32> = self
                    .net_down_history
                    .iter()
                    .map(|&v| (v as f32 / peak).clamp(0.0, 1.0))
                    .collect();
                let up_history: Vec<f32> = self
                    .net_up_history
                    .iter()
                    .map(|&v| (v as f32 / peak).clamp(0.0, 1.0))
                    .collect();
                let down_ratio = down_history
                    .last()
                    .copied()
                    .or_else(|| self.net.rx_bps.map(|v| (v as f32 / peak).clamp(0.0, 1.0)))
                    .unwrap_or(0.0);
                let up_ratio = up_history
                    .last()
                    .copied()
                    .or_else(|| self.net.tx_bps.map(|v| (v as f32 / peak).clamp(0.0, 1.0)))
                    .unwrap_or(0.0);
                let down_dominant = self.net.rx_bps.unwrap_or(0) >= self.net.tx_bps.unwrap_or(0);
                WidgetChipSpec::NetSpeed {
                    down,
                    up,
                    down_history,
                    up_history,
                    compact: netspeed_compact(settings),
                    appearance: settings.net_speed_appearance.resolved(),
                    show_icon: settings.net_speed_show_icon,
                    down_ratio,
                    up_ratio,
                    down_dominant,
                }
            }
            "battery" => {
                let b = self.battery_info();
                let wave_phase = battery_wave_phase(
                    settings,
                    b.has_battery,
                    b.charging,
                    self.battery_anim_start.elapsed(),
                );
                WidgetChipSpec::BatteryLiquid {
                    present: b.has_battery,
                    percent: b.percent,
                    charging: b.charging,
                    wave_phase,
                }
            }
            "bluetoothbattery" => {
                let appearance = settings.wireless_battery_appearance.resolved();
                let shelf = opentaskbar_ui::layout::size_profile(settings).shelf;
                let tier =
                    opentaskbar_ui::chip_spec::WirelessBatterySizeTier::from_shelf_dips(shelf);
                let devices = self.bluetooth_chip_devices(settings);
                WidgetChipSpec::Bluetooth {
                    appearance,
                    tier,
                    devices,
                }
            }
            "storage" => {
                let appearance = settings.storage_appearance.resolved();
                let primary_only = setting_bool(settings, "StorageCompactMode", false);
                let density_compact =
                    opentaskbar_core::settings::resolve_widget_density(settings, "storage")
                        == WidgetDensityMode::Compact;
                let (drives, ratios, entries, all_entries, show_all_drives) = {
                    let snapshot = self.poll_snapshot();
                    let fixed = snapshot.fixed_drives();
                    let (drives, ratios) =
                        build_storage_chip_drives(fixed, primary_only, density_compact);
                    let (entries, all_entries, show_all_drives) = if appearance.is_original() {
                        (Vec::new(), Vec::new(), false)
                    } else {
                        resource_styles::build_storage_entries(fixed, settings)
                    };
                    drop(snapshot);
                    (drives, ratios, entries, all_entries, show_all_drives)
                };
                set_chip_storage_ratios(ratios);
                WidgetChipSpec::Storage {
                    drives,
                    appearance,
                    entries,
                    all_entries,
                    alert_colors: settings.storage_alert_colors,
                    show_all_drives,
                }
            }
            "media" => {
                let snap = self.media_snapshot();
                let has_media = !snap.title.is_empty();
                let dur_f64 = snap.effective_duration_secs_f64();
                let pos_f64 = snap.effective_position_secs_f64();
                let timeline_ready = media_timeline_ready(&snap);
                let progress = if timeline_ready {
                    media_ext::progress_ratio(pos_f64, dur_f64)
                } else {
                    0.0
                };
                let palette = if has_media {
                    self.media_ambient_palette()
                } else {
                    None
                };
                let ambient_active = has_media
                    && palette.is_some()
                    && settings.media_adaptive_background_enabled()
                    && settings.media_color_intensity() > 0;
                set_chip_media_hint(MediaChipHint {
                    playing: snap.playing,
                    progress,
                    cover_path: if has_media {
                        media_ext::find_cover_art(&snap.title, &snap.artist)
                    } else {
                        None
                    },
                    cover_pixels: snap.cover_pixels,
                    artwork_revision: snap.artwork_revision,
                    timeline_status: snap.timeline_status,
                    has_media,
                    adaptive_backdrop_active: ambient_active,
                    ambient_accent: if ambient_active {
                        palette.map(|p| p.accent)
                    } else {
                        None
                    },
                    progress_accent: if settings.insight_enabled(
                        opentaskbar_core::settings::WidgetInsight::MediaCoverProgress,
                    ) {
                        palette.map(|p| p.accent)
                    } else {
                        None
                    },
                    style: settings.media_chip_style(),
                    title_width: settings.media_title_width(),
                    adaptive_bg_enabled: settings.media_adaptive_background_enabled(),
                    color_intensity: settings.media_color_intensity(),
                });
                let title = if has_media {
                    snap.title
                } else {
                    loc::t(loc::Key::DynamicIslandShortMedia).to_owned()
                };
                let (position_text, duration_text) = if timeline_ready {
                    let dur_u64 = dur_f64.round().max(0.0) as u64;
                    let pos_u64 = (pos_f64.floor().max(0.0) as u64).min(dur_u64);
                    (
                        media_ext::format_clock(pos_u64),
                        media_ext::format_clock(dur_u64),
                    )
                } else if has_media && snap.timeline_status.is_live() {
                    (loc::t(loc::Key::MediaLive).to_owned(), String::new())
                } else {
                    (String::new(), String::new())
                };
                WidgetChipSpec::Media {
                    title,
                    artist: snap.artist,
                    position_text,
                    duration_text,
                    progress,
                }
            }
            "audio" => WidgetChipSpec::Audio {
                volume: self.audio_vol,
                muted: self.audio_muted,
            },
            "brightness" => {
                let snap = self.brightness.snapshot();
                let percent = Self::brightness_primary_percent(&snap);
                let monitor_count = u8::try_from(snap.monitors.len()).unwrap_or(u8::MAX);
                WidgetChipSpec::Brightness {
                    percent,
                    monitor_count,
                    linked: settings.brightness_unison(),
                    show_percent: settings.brightness_show_percent(),
                }
            }
            "powermode" => self
                .power_mode
                .lock()
                .map(|mut ctrl| ctrl.chip_spec_for(settings))
                .unwrap_or_else(|_| WidgetChipSpec::PowerMode {
                    mode: opentaskbar_ui::chip_spec::PowerModeChipLevel::Balanced,
                    appearance: settings.power_mode_appearance.resolved(),
                    color_emphasis: settings.power_mode_color_emphasis,
                    label: "–".into(),
                    source_label: "".into(),
                    available: false,
                }),
            "quicksettings" => {
                let (wifi, bt) = if self.radio_loading {
                    (false, false)
                } else {
                    (self.wifi_on, self.bluetooth_on)
                };
                WidgetChipSpec::QuickSettings {
                    pills: [
                        ("\u{E701}".to_owned(), wifi),
                        ("\u{E702}".to_owned(), bt),
                        ("\u{E708}".to_owned(), self.night_light_on),
                    ],
                    order: QuickSettingsGroup::ALL,
                }
            }
            "quicknotes" => {
                let show_title = setting_bool(settings, "QuickNotesShowTitle", true);
                let store = self.local_widget_store.lock().ok();
                let notes = store
                    .as_ref()
                    .and_then(|s| s.data())
                    .map(|data| data.notes())
                    .unwrap_or_default();
                let latest = if show_title {
                    notes
                        .iter()
                        .max_by_key(|note| (note.pinned, note.updated_at_unix_ms, note.id))
                        .and_then(|note| {
                            let title = note.title.trim();
                            if title.is_empty() {
                                note.body.trim().lines().next()
                            } else {
                                Some(title)
                            }
                        })
                        .map(|title| title.chars().take(48).collect())
                } else {
                    None
                };
                let count = notes.len();
                drop(store);
                WidgetChipSpec::IslandProductivity(island_productivity::ProductivityChip::Notes {
                    latest: latest.unwrap_or_else(|| loc::t(loc::Key::WidgetQuickNotes).to_owned()),
                    count,
                })
            }
            "todo" => {
                let (active_task, remaining_count) = self.local_widget_store.lock().map_or_else(
                    |_| (loc::t(loc::Key::LocalWidgetDataError).to_owned(), 0usize),
                    |store| {
                        let tasks = store
                            .data()
                            .map(local_widgets::ordered_tasks)
                            .unwrap_or_default();
                        let remaining: Vec<_> =
                            tasks.iter().filter(|task| !task.completed).collect();
                        let title = remaining
                            .first()
                            .map_or_else(|| 0.to_string(), |task| task.title.clone());
                        (title, remaining.len())
                    },
                );
                let remaining_label = if remaining_count == 0 {
                    loc::t(loc::Key::TodoAllClear).to_owned()
                } else {
                    loc::t(loc::Key::TodoRemainingCount.arg(&remaining_count.to_string()))
                };
                WidgetChipSpec::Todo {
                    active_task,
                    remaining_label,
                    has_remaining: remaining_count > 0,
                }
            }
            "filedrop" => {
                let (count_label, types_summary) = self.local_widget_store.lock().map_or_else(
                    |_| {
                        (
                            loc::t(loc::Key::LocalWidgetDataError).to_owned(),
                            String::new(),
                        )
                    },
                    |store| {
                        let entries = store
                            .data()
                            .map(local_widgets::ordered_file_drop_entries)
                            .unwrap_or_default();
                        let count = entries.len();
                        let count_label = if count == 0 {
                            loc::t(loc::Key::WidgetFileDrop).to_owned()
                        } else {
                            loc::t("FileDropCount".count(count as i64))
                        };
                        let mut exts: Vec<String> = Vec::new();
                        for entry in &entries {
                            let ext = std::path::Path::new(&entry.path)
                                .extension()
                                .and_then(|s| s.to_str())
                                .map(str::to_ascii_uppercase)
                                .filter(|s| !s.is_empty())
                                .unwrap_or_else(|| "FILE".to_owned());
                            if !exts.contains(&ext) {
                                exts.push(ext);
                                if exts.len() == 3 {
                                    break;
                                }
                            }
                        }
                        (count_label, exts.join(" · "))
                    },
                );
                WidgetChipSpec::FileDrop {
                    count_label,
                    types_summary,
                }
            }
            "clipboardhistory" => {
                if let Some(chip) = self.productivity_chip(id, settings) {
                    WidgetChipSpec::IslandProductivity(chip)
                } else {
                    WidgetChipSpec::IslandProductivity(
                        island_productivity::ProductivityChip::Clipboard { count: None },
                    )
                }
            }
            "keyboard" => {
                let code = self.current_keyboard_code();
                let cached = self
                    .keyboard_layouts_cache
                    .as_ref()
                    .map(|cache| cache.layouts.as_slice());
                let display_name = keyboard_display_name(
                    cached,
                    &code,
                    self.is_preview(),
                    telemetry::installed_keyboard_layouts,
                );
                WidgetChipSpec::Keyboard { code, display_name }
            }
            "awake" => {
                let snapshot = self.awake.snapshot(settings, self.now_instant());
                WidgetChipSpec::Awake {
                    mood: snapshot.mood,
                    label: loc::t(loc::Key::AwakeChipLabel),
                    remaining: awake::remaining_label(&snapshot),
                    keep_display: snapshot.keep_display,
                }
            }
            "screentime" => {
                let today = self.preview_clock.map_or_else(
                    || opentaskbar_widgets::screen_time::local_now().0,
                    crate::PreviewClock::civil_date,
                );
                let icon_rev = self.screen_time_icon_rev.load(Ordering::Relaxed);
                let guard = self
                    .screen_time
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                self.screen_time_chip
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .get(guard.as_ref(), today, icon_rev, settings)
            }
            "twitch" => {
                let configured_channels = twitch_channels(settings);
                let configured = !configured_channels.is_empty();
                let (live_count, label, live) = if !configured {
                    (0, "–".to_owned(), None)
                } else {
                    let cache = self
                        .twitch
                        .lock()
                        .map(|guard| guard.clone())
                        .unwrap_or_default();
                    let live_count = cache.live_count();
                    let label = twitch_primary_label(&configured_channels, &cache);
                    let detail =
                        twitch_live_detail(&configured_channels, &cache, self.now_unix_secs_i64());
                    (live_count, label, live_channel_pill(&detail))
                };
                WidgetChipSpec::Twitch {
                    live_count,
                    configured,
                    label,
                    live,
                }
            }
            "kick" => {
                let channels = kick_channels(settings);
                let configured = !channels.is_empty();
                let channel_count = u16::try_from(channels.len()).unwrap_or(u16::MAX);
                let (live_count, primary_viewers, primary_followers, live) =
                    self.kick.lock().map_or((0, None, None, None), |cache| {
                        let primary = cache.primary_channel();
                        let detail = kick_live_detail(&channels, &cache, self.now_unix_secs_i64());
                        (
                            cache.live_count(),
                            primary
                                .filter(|ch| !ch.viewers_unknown)
                                .map(|ch| ch.viewers),
                            primary.and_then(|ch| ch.followers),
                            live_channel_pill(&detail),
                        )
                    });
                WidgetChipSpec::Kick {
                    live_count,
                    configured,
                    channel_count,
                    primary_viewers,
                    primary_followers,
                    live,
                }
            }
            "screenshot" => {
                let [region_label, window_label, fullscreen_label] =
                    widget_screenshot::CHIP_MODES.map(|(key, _)| loc::t(key));
                WidgetChipSpec::Screenshot {
                    region_label,
                    window_label,
                    fullscreen_label,
                }
            }
            "social_youtube" => {
                let configured = telemetry::social_is_configured(
                    telemetry::SOCIAL_YOUTUBE_ID,
                    &settings.youtube_channel_id,
                );
                self.youtube_chip(configured, &settings.youtube_channel_id, is_dark)
            }
            "social_twitch" | "social_kick" | "social_instagram" | "social_x" => {
                let platform = telemetry::SocialFollowerPlatform::from_widget_id(id)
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
                let (primary_count, secondary_count) = if let Some(stats) = snap.data {
                    let primary =
                        telemetry::format_social_compact_count_for_locale(stats.followers, lang);
                    let secondary = platform.has_following().then(|| {
                        stats.following.map_or_else(
                            || "–".to_owned(),
                            |c| telemetry::format_social_compact_count_for_locale(c, lang),
                        )
                    });
                    (primary, secondary)
                } else {
                    ("–".to_owned(), None)
                };
                WidgetChipSpec::SocialFollowers {
                    widget_id: platform.widget_id(),
                    platform,
                    brand_color: ai_provider_color_for_theme(platform.widget_id(), is_dark),
                    handle,
                    primary_count,
                    primary_label: loc::t(platform.primary_label_key()).to_owned(),
                    secondary_count,
                    secondary_label: platform
                        .has_following()
                        .then(|| loc::t(loc::Key::SocialFollowingShort).to_owned()),
                    configured,
                }
            }
            sticky_notes::WIDGET_ID => {
                let book = self.sticky_notes.loaded();
                WidgetChipSpec::Simple {
                    icon: widget_icons::resolve_widget_icon(
                        id,
                        settings,
                        WidgetIcon::Glyph(sticky_notes::NOTE_GLYPH),
                    ),
                    icon_color: pal.warning,
                    top: sticky_notes::chip_text(book),
                    bottom: sticky_notes::count_text(book.map_or(0, |b| b.notes().len())),
                }
            }
            _ => WidgetChipSpec::Keyboard {
                code: id.chars().take(3).collect::<String>().to_uppercase(),
                display_name: String::new(),
            },
        }
    }
    /// Concise reference-style tooltip above each hovered widget.
    /// Per-frame accessor. The expensive path (COM device name, disk queries, file checks)
    /// runs at most twice per second for the same sub-button instead of on every VSync.
    pub fn hover_tooltip(&mut self, id: &str, sub: Option<u8>, settings: &DockSettings) -> &str {
        let now = Instant::now();
        let settings_key = tooltip_settings_key(settings);
        let cached = self.tooltip_text.as_ref().is_some_and(|c| {
            c.id == id
                && c.sub == sub
                && !c.details
                && c.settings_key == settings_key
                && now.duration_since(c.checked) < Duration::from_millis(500)
        });
        if !cached {
            let text = self.build_hover_tooltip(id, sub, settings);
            self.tooltip_text = Some(TooltipTextCache {
                id: id.to_owned(),
                sub,
                details: false,
                settings_key,
                text,
                checked: now,
            });
        }
        self.tooltip_text
            .as_ref()
            .map_or("", |cache| cache.text.as_str())
    }

    /// [`Self::hover_tooltip`] plus the lines an expanded chip shows, for a dock where the
    /// chip cannot grow.
    pub fn detail_tooltip(&mut self, id: &str, settings: &DockSettings, is_dark: bool) -> &str {
        let now = Instant::now();
        let settings_key = tooltip_settings_key(settings);
        let cached = self.tooltip_text.as_ref().is_some_and(|c| {
            c.id == id
                && c.details
                && c.settings_key == settings_key
                && now.duration_since(c.checked) < Duration::from_millis(500)
        });
        if !cached {
            let mut text = self.build_hover_tooltip(id, None, settings);
            let mut spec = self.chip_spec(id, settings, is_dark);
            spec.order_buttons(settings.quick_settings_order());
            let lines = personalize::expansion_lines(spec.unstyled(), self.expansion_extra(id));
            append_detail_lines(&mut text, lines);
            self.tooltip_text = Some(TooltipTextCache {
                id: id.to_owned(),
                sub: None,
                details: true,
                settings_key,
                text,
                checked: now,
            });
        }
        self.tooltip_text
            .as_ref()
            .map_or("", |cache| cache.text.as_str())
    }

    /// Builds the grouped, filtered wireless device rows shared by the dock chip,
    /// width calculator, and hover tooltips across all 6 appearances.
    pub fn bluetooth_chip_devices(
        &self,
        settings: &DockSettings,
    ) -> Vec<opentaskbar_ui::chip_spec::BluetoothChipDevice> {
        use opentaskbar_ui::chip_spec::{BluetoothChipDevice, WirelessChipState};
        let ignored = &settings.ignored_wireless_devices;
        let low_threshold = settings.wireless_battery_low_threshold.max(0) as u32;
        let kind_overrides = telemetry::parse_bluetooth_kind_overrides(
            setting_value(settings, "WirelessBatteryKindOverrides").as_ref(),
        );
        let (revision, raw_visible): (u64, Vec<telemetry::BluetoothBatteryDevice>) = self
            .bt_battery
            .lock()
            .ok()
            .map(|g| {
                (
                    g.revision,
                    g.devices
                        .iter()
                        .filter(|d| !bt_is_ignored(ignored, d))
                        .cloned()
                        .collect(),
                )
            })
            .unwrap_or_default();
        if raw_visible.is_empty() {
            return Vec::new();
        }
        if let Ok(cached) = self.bt_chip_devices.lock()
            && let Some(cached) = cached.as_ref()
            && cached.revision == revision
            && cached.low_threshold == low_threshold
            && cached.ignored == *ignored
            && cached.kind_overrides == kind_overrides
        {
            return cached.devices.clone();
        }
        let grouped = opentaskbar_widgets::wireless_history::group_wireless_devices(&raw_visible);
        let devices: Vec<BluetoothChipDevice> = grouped
            .into_iter()
            .map(|g| {
                let probe = telemetry::BluetoothBatteryDevice {
                    id: g.id.clone(),
                    name: g.name.clone(),
                    percent: u32::from(g.percent),
                    kind: g.kind,
                    source_label: g.source_label.clone(),
                    charging: g.charging,
                    stale: g.stale,
                    connected: g.connected,
                    sampled_at: g.sampled_at,
                    secondary_level: None,
                };
                let kind = telemetry::resolve_bluetooth_device_kind(&probe, &kind_overrides);
                let live = g.connected && !g.stale;
                let pct = u32::from(g.percent);
                let classic_low = live && low_threshold > 0 && pct <= low_threshold;
                let state = if !live {
                    if g.stale {
                        WirelessChipState::Sleeping
                    } else {
                        WirelessChipState::Disconnected
                    }
                } else if g.charging {
                    WirelessChipState::Charging
                } else if pct <= 10 {
                    WirelessChipState::Critical
                } else if low_threshold > 0 && pct <= low_threshold {
                    WirelessChipState::Low
                } else {
                    WirelessChipState::Normal
                };
                BluetoothChipDevice {
                    id: g.id,
                    name: g.name,
                    kind,
                    is_earbuds: g.is_earbuds,
                    percent: pct,
                    state,
                    classic_low,
                    coarse: g.coarse,
                }
            })
            .collect();
        if let Ok(mut cached) = self.bt_chip_devices.lock() {
            *cached = Some(BluetoothChipDevicesCache {
                revision,
                low_threshold,
                ignored: ignored.clone(),
                kind_overrides,
                devices: devices.clone(),
            });
        }
        devices
    }
    /// Names of the devices the BluetoothBattery chip shows, in device order.
    pub fn shown_bluetooth_device_names(&self, settings: &DockSettings) -> Vec<String> {
        self.bluetooth_chip_devices(settings)
            .into_iter()
            .map(|d| d.name)
            .collect()
    }

    /// Hover sub-tile index into [`Self::bluetooth_chip_devices`] under `rel_x` DIPs.
    pub fn bluetooth_tile_at_for(
        &self,
        settings: &DockSettings,
        rel_x: f32,
        width: f32,
    ) -> Option<u8> {
        // An arranged chip has no tiles.
        if personalize::has_layout(settings, "bluetoothbattery") {
            return None;
        }
        let appearance = settings.wireless_battery_appearance.resolved();
        let tier = opentaskbar_ui::chip_spec::WirelessBatterySizeTier::from_shelf_dips(
            opentaskbar_ui::layout::size_profile(settings).shelf,
        );
        let devices = self.bluetooth_chip_devices(settings);
        opentaskbar_ui::chip_spec::bluetooth_chip_tile_at(appearance, tier, &devices, rel_x, width)
            .and_then(|idx| u8::try_from(idx).ok())
    }

    pub fn build_hover_tooltip(
        &self,
        id: &str,
        sub: Option<u8>,
        settings: &DockSettings,
    ) -> String {
        if let Some(widget) = telemetry::DeveloperWidget::from_id(id) {
            return super::developer::tooltip(widget, settings);
        }
        if opentaskbar_core::settings::parse_currency_instance_id(id).is_some() {
            return self.currency_tooltip(id, settings);
        }
        if opentaskbar_core::settings::parse_markets_instance_id(id).is_some() {
            let symbol = self.market_symbol_for_widget(id, settings);
            let snap = self.markets_snapshot();
            return if let Some(quote) = snap.quote(&symbol) {
                format!(
                    "{} · {} ({})",
                    telemetry::market_display_ticker(&symbol),
                    quote.full_price(),
                    quote.signed_delta()
                )
            } else {
                format!(
                    "{} · {}",
                    telemetry::market_display_ticker(&symbol),
                    loc::t(loc::Key::MarketsLoading)
                )
            };
        }
        if opentaskbar_core::settings::parse_crypto_instance_id(id).is_some() {
            let display = crypto_display_for_widget_from_shared(&self.crypto, id, settings, false);
            let freshness = if display.stale {
                format!(" · {}", loc::t(display.status_key))
            } else {
                String::new()
            };
            return match (display.price, display.change) {
                (Some(price), Some(change)) => format!(
                    "{} · {price} · {change} · {}{freshness}",
                    display.pair, display.period_label
                ),
                (Some(price), None) => format!("{} · {price}{freshness}", display.pair),
                (None, _) => format!("{} · {}", display.pair, loc::t(display.status_key)),
            };
        }
        if opentaskbar_core::settings::parse_stock_market_instance_id(id).is_some() {
            let display = self.stock_market_widget_display(id, settings, false);
            return match (display.price, display.freshness) {
                (Some(price), Some(freshness)) => {
                    format!("{} · {price} · {freshness}", display.symbol)
                }
                (Some(price), None) => format!("{} · {price}", display.symbol),
                (None, _) => format!("{} · {}", display.symbol, loc::t(display.status_key)),
            };
        }
        // Per-instance chips (`gitstatus:<n>`, `githubactivity:<n>`) keep their
        // own id here, so resolve them before the literal-id match below.
        if opentaskbar_core::settings::parse_git_status_instance_id(id).is_some() {
            let display = self.git_status_display_for_id(id);
            let (top, bottom) = git_status_chip_text(&display, settings);
            return format!("{top} · {bottom}");
        }
        if opentaskbar_core::settings::parse_github_activity_instance_id(id).is_some() {
            let display = self.github_activity_display_for_id(id);
            return github_activity_tooltip(&display);
        }
        if let Some(analytics) = telemetry::analytics_provider_meta(id) {
            let snap = self
                .analytics
                .lock()
                .ok()
                .map(|cache| cache.snapshot(analytics.id))
                .unwrap_or_default();
            if let Some(count) = snap.primary_count {
                let count_text = crate::format::compact_count(count);
                let metric = loc::t(analytics.primary_metric_key);
                if let Some(trend) = snap.trend_pct.and_then(telemetry::format_trend_pct) {
                    return format!("{} · {count_text} {metric} ({trend})", analytics.name);
                }
                return format!("{} · {count_text} {metric}", analytics.name);
            }
            let status = analytics_status(analytics, &snap, settings);
            return format!("{} · {status}", analytics.name);
        }
        if let Some(ai) = telemetry::ai_provider_meta(id) {
            let status = if self.cached_ai_provider_detected(ai.id) {
                loc::t(loc::Key::AiUsageAccountConnected)
            } else {
                loc::t(loc::Key::AiUsageStatusSignIn)
            };
            return format!("{} · {status}", ai.name);
        }
        // Per-city chips (`worldclock@<city>`) keep their own instance id here,
        // so resolve them before the literal-id match below.
        if canonical_widget_id(id) == "worldclock" {
            let city = self.worldclock_chip_city(id, settings);
            let now = self.live_city_time(city);
            return format!(
                "{} · {} ({}) · {}",
                now.city.name,
                now.formatted_time(settings.clock_24_hour),
                now.utc_offset_label(),
                now.relative_day.localized()
            );
        }
        // Per-account email chips (`email:<n>`) name their own account, like
        // the per-city World Clock chips above.
        if is_email_widget_id(id) {
            let display = email_activity_display_from_shared(&self.email_activity);
            return match email::email_account_for_page(&display, id) {
                Some(account) => format!("{} · {}", account.address, email_unread_text(account)),
                None => loc::t(display.state_key).to_owned(),
            };
        }
        // Per-location chips (`weather@<slug>`, `prayer@<slug>`) keep their own
        // instance id here, so resolve them before the literal-id match below.
        if opentaskbar_core::settings::split_location_instance(id).is_some() {
            match canonical_widget_id(id) {
                "weather" => {
                    let cache = self.weather_cache_for_widget(id, settings);
                    return weather_tooltip(&cache, settings).unwrap_or_else(|| {
                        let city = settings.weather_city_for_widget(id).unwrap_or_default();
                        loc::t(loc::Key::WeatherTooltip.arg(&city))
                    });
                }
                "prayer" => {
                    if let Some(moment) = self.prayer_moment_for(id, settings)
                        && let Some(cache) = self.prayer_cache_for(id, settings)
                    {
                        let offset = cache.days[moment.next_day_index].event(moment.next).1;
                        let time = telemetry::format_prayer_time(
                            moment.next_utc_min,
                            offset,
                            settings.clock_24_hour,
                        );
                        let remaining =
                            telemetry::prayer_remaining_text(settings, moment.remaining_min);
                        let city = if cache.city.is_empty() {
                            self.prayer_chip_location(id, settings)
                                .map(|(_, c)| c)
                                .unwrap_or_default()
                        } else {
                            cache.city.clone()
                        };
                        return format!(
                            "{} · {} · {remaining} · {city}",
                            moment.next.localized(),
                            time
                        );
                    }
                    return if self.prayer_chip_location(id, settings).is_some() {
                        if self.prayer_fetching_for(id, settings) {
                            loc::t(loc::Key::PrayerStatusFetching).to_owned()
                        } else {
                            loc::t(loc::Key::PrayerUnavailable).to_owned()
                        }
                    } else {
                        loc::t(loc::Key::PrayerChooseCity).to_owned()
                    };
                }
                _ => {}
            }
        }
        match id {
            "clock" => self.local_clock_info().full_date,
            "media" => {
                let has_media = self.has_media_title();
                if !has_media {
                    match sub {
                        Some(2 | 3) => loc::t(loc::Key::MediaPlay).to_owned(),
                        _ => loc::t(loc::Key::DynamicIslandShortMedia).to_owned(),
                    }
                } else {
                    match sub {
                        Some(0) => loc::t(loc::Key::MediaPrevious).to_owned(),
                        Some(1) => loc::t(loc::Key::MediaPlayPause).to_owned(),
                        Some(2) => loc::t(loc::Key::MediaNext).to_owned(),
                        _ => loc::t(loc::Key::DynamicIslandShortMedia).to_owned(),
                    }
                }
            }
            // Zones follow `quick_settings_zone`: each radio toggle is followed by its
            // picker chevron, then Night light and the full-flyout chevron.
            "quicksettings" => match sub {
                Some(0) => loc::t(
                    loc::Key::RadioWifiStatus.arg(&radio_label(self.wifi_on, self.radio_loading)),
                ),
                Some(1) => loc::t(loc::Key::QuickAvailableNetworks).to_owned(),
                Some(2) => loc::t(
                    loc::Key::RadioBluetoothStatus
                        .arg(&radio_label(self.bluetooth_on, self.radio_loading)),
                ),
                Some(3) => loc::t(loc::Key::BluetoothDevices).to_owned(),
                Some(4) => loc::t(loc::Key::NightLightStatus.arg(if self.night_light_on {
                    loc::t(loc::Key::QuickOn)
                } else {
                    loc::t(loc::Key::QuickOff)
                })),
                Some(5) => loc::t(loc::Key::QuickSettingsPanel).to_owned(),
                _ => loc::t(loc::Key::WidgetQuickSettings).to_owned(),
            },
            "screenshot" => match sub.and_then(TailAction::from_zone) {
                Some(TailAction::Expand) => loc::t(loc::Key::WidgetOpenDetails),
                Some(TailAction::CopyScreenshot) => loc::t(loc::Key::ScreenshotCopy),
                Some(TailAction::OpenScreenshotFolder) => loc::t(loc::Key::ScreenshotFolder),
                None => sub
                    .and_then(|zone| widget_screenshot::CHIP_MODES.get(usize::from(zone)))
                    .map_or_else(
                        || loc::t(loc::Key::WidgetScreenshot),
                        |(label, _)| loc::t(label),
                    ),
            }
            .to_owned(),
            "quicknotes" | "todo" | "filedrop" => self.local_widget_store.lock().map_or_else(
                |_| loc::t(loc::Key::LocalWidgetDataError).to_owned(),
                |store| {
                    let (value, label, _) = local_widgets::local_widget_chip_text(
                        &store,
                        id,
                        setting_bool(settings, "QuickNotesShowTitle", true),
                    );
                    format!("{label} · {value}")
                },
            ),
            "clipboardhistory" => self.local_widget_store.lock().map_or_else(
                |_| loc::t(loc::Key::LocalWidgetDataError).to_owned(),
                |store| {
                    let (count, summary, _) = local_widgets::clipboard_history_chip_text(
                        &store,
                        settings.clipboard_history_enabled(),
                    );
                    format!("{summary} · {count}")
                },
            ),
            "audio" => {
                let dev = if self.is_preview() {
                    loc::t(loc::Key::AudioOutput).to_owned()
                } else {
                    telemetry::audio_snapshot(telemetry::AudioFetch::Detail, None)
                        .out_name
                        .clone()
                        .unwrap_or_else(|| loc::t(loc::Key::AudioOutput).to_owned())
                };
                if self.audio_muted {
                    loc::t(loc::Key::AudioDeviceMuted.arg(&dev))
                } else {
                    loc::t(loc::Key::AudioDeviceVolume.args(&[&dev, &self.audio_vol.to_string()]))
                }
            }
            "brightness" => {
                let snap = self.brightness.snapshot();
                let supported: Vec<&brightness::MonitorBrightness> =
                    snap.monitors.iter().filter(|m| m.is_supported()).collect();
                match supported.as_slice() {
                    [] => loc::t(loc::Key::BrightnessDdcUnavailable).to_owned(),
                    [only] => format!("{} · {}", only.name, format_percent(u32::from(only.level))),
                    _ => {
                        let primary_pct = Self::brightness_primary_percent(&snap).unwrap_or(0);
                        let base = format!(
                            "{} · {}",
                            loc::t(
                                loc::Key::BrightnessDisplayCount
                                    .arg(&snap.monitors.len().to_string())
                            ),
                            format_percent(u32::from(primary_pct))
                        );
                        if settings.brightness_unison() {
                            format!("{base} · {}", loc::t(loc::Key::BrightnessLinked))
                        } else {
                            base
                        }
                    }
                }
            }
            "weather" => weather_tooltip(&self.weather, settings)
                .unwrap_or_else(|| loc::t(loc::Key::WeatherTooltip.arg(&settings.weather_city))),
            "currency" => self.currency_tooltip("currency", settings),
            "crypto" => {
                let display = crypto_display_from_shared(&self.crypto, settings);
                let freshness = if display.stale {
                    format!(" · {}", loc::t(display.status_key))
                } else {
                    String::new()
                };
                match (display.price, display.change) {
                    (Some(price), Some(change)) => format!(
                        "{} · {price} · {change} · {}{freshness}",
                        display.pair, display.period_label
                    ),
                    (Some(price), None) => format!("{} · {price}{freshness}", display.pair),
                    (None, _) => format!("{} · {}", display.pair, loc::t(display.status_key)),
                }
            }
            "stockmarket" => {
                let display = stock_market_display_from_shared(&self.stock_market, settings);
                match (display.price, display.freshness) {
                    (Some(price), Some(freshness)) => {
                        format!("{} · {price} · {freshness}", display.symbol)
                    }
                    (Some(price), None) => format!("{} · {price}", display.symbol),
                    (None, _) => format!("{} · {}", display.symbol, loc::t(display.status_key)),
                }
            }
            "gitstatus" => {
                let display = git_status_display_from_shared(&self.git_status);
                let (top, bottom) = git_status_chip_text(&display, settings);
                format!("{top} · {bottom}")
            }
            "githubactivity" => {
                let display = github_activity_display_from_shared(&self.github_activity);
                github_activity_tooltip(&display)
            }
            "email" => {
                let display = email_activity_display_from_shared(&self.email_activity);
                let (top, bottom) = email_chip_text(&display);
                format!("{top} · {bottom}")
            }
            "stats" => {
                // One metric per line: the dock tooltip surface is a multi-line
                // DirectWrite layout, and a vertical list scans faster than the
                // single horizontal line (issue #668).
                let percent = |value: u32| loc::t(loc::Key::Percent.arg(&value.to_string()));
                let mut lines = vec![format!(
                    "{} {}",
                    loc::t(loc::Key::StatsUptime),
                    self.stats_uptime
                )];
                lines.push(format!(
                    "{} {}",
                    loc::t(loc::Key::StatsCpuShort),
                    percent(self.cpu_pct)
                ));
                lines.push(format!(
                    "{} {}",
                    loc::t(loc::Key::StatsRamShort),
                    percent(self.ram_pct)
                ));
                if gpu_metrics_visible(self.gpu_samples, self.gpu_misses) {
                    lines.push(match self.gpu_temp_c {
                        Some(t) => loc::t(loc::Key::StatsGpuTooltipWithTemp.args(&[
                            &self.gpu_pct.to_string(),
                            &telemetry::format_temperature(
                                f64::from(t),
                                settings.effective_stats_temperature_unit(),
                            ),
                        ])),
                        None => loc::t(loc::Key::StatsGpuTooltip.arg(&self.gpu_pct.to_string())),
                    });
                }
                lines.join("\n")
            }
            "dayprogress" => {
                let (day, _, _, left) = self.day_progress_metrics();
                format!(
                    "{} · {}",
                    loc::t(loc::Key::DayProgressUnit),
                    loc::t(
                        loc::Key::WidgetDayProgressTooltip
                            .args(&[&format!("{:.0}", day * 100.0), &left.to_string()])
                    )
                )
            }
            "weekprogress" | "monthprogress" | "yearprogress" => {
                let detail = self.day_progress_detail();
                let (ratio, unit_key, left_days) = match id {
                    "weekprogress" => (
                        detail.week_ratio,
                        "WeekProgressUnit",
                        detail.week_remaining_days(),
                    ),
                    "monthprogress" => (
                        detail.month_ratio,
                        "MonthProgressUnit",
                        detail.month_remaining_days(),
                    ),
                    _ => (
                        detail.year_ratio,
                        "YearProgressUnit",
                        detail.year_remaining_days(),
                    ),
                };
                format!(
                    "{} · {}",
                    loc::t(unit_key),
                    loc::t(
                        loc::Key::WidgetPeriodProgressTooltip
                            .args(&[&format!("{:.0}", ratio * 100.0), &left_days.to_string()])
                    )
                )
            }
            "stopwatch" | "countdown" | "focus" => {
                let (label, seconds) = match id {
                    "stopwatch" => ("WidgetStopwatch", self.stopwatch_secs),
                    "countdown" => ("WidgetCountdown", self.countdown_remaining_secs),
                    _ => ("WidgetFocus", self.focus_remaining_secs),
                };
                format!("{} · {}", loc::t(label), format_mm_secs(seconds))
            }
            "awake" => {
                let snapshot = self.awake.snapshot(settings, self.now_instant());
                format!(
                    "{} · {}",
                    loc::t(loc::Key::WidgetAwake),
                    awake::status_badge(&snapshot)
                )
            }
            "screentime" => {
                let today = self.preview_clock.map_or_else(
                    || opentaskbar_widgets::screen_time::local_now().0,
                    crate::PreviewClock::civil_date,
                );
                let total_secs = self
                    .screen_time
                    .lock()
                    .ok()
                    .and_then(|guard| guard.as_ref().map(|t| t.store().day_total_secs(today)))
                    .unwrap_or(0);
                if !settings.screen_time_tracking_enabled() {
                    format!(
                        "{} · {}",
                        loc::t(loc::Key::WidgetScreenTime),
                        loc::t(loc::Key::WidgetDetailPaused)
                    )
                } else {
                    format!(
                        "{} · {}",
                        loc::t(loc::Key::WidgetScreenTime),
                        flyout::format_screen_time_duration_with(
                            total_secs,
                            settings.screen_time_duration_format(),
                        )
                    )
                }
            }
            "powermode" => self
                .power_mode
                .lock()
                .map(|mut ctrl| ctrl.tooltip().to_owned())
                .unwrap_or_else(|_| loc::t("PowerModeUnavailable").to_owned()),
            "keyboard" => {
                let code = self.current_keyboard_code();
                let lookup_code = telemetry::keyboard_layout_lookup_code(&code);
                loc::t(loc::Key::KeyboardLayoutTooltip.arg(lookup_code))
            }
            "storage" => self
                .poll_snapshot()
                .fixed_drives()
                .iter()
                .take(3)
                .map(|d| format!("{}: {}", d.letter, d.format_capacity_pair()))
                .collect::<Vec<_>>()
                .join("  |  "),
            "netspeed" => format!(
                "↓ {} · ↑ {}",
                network_speed_text_with(
                    self.net.rx_bps,
                    settings.net_speed_unit,
                    settings.net_speed_show_decimals
                ),
                network_speed_text_with(
                    self.net.tx_bps,
                    settings.net_speed_unit,
                    settings.net_speed_show_decimals
                )
            ),
            "battery" => {
                let b = self.battery_info();
                if !b.has_battery {
                    loc::t(loc::Key::BatteryUnavailable).to_owned()
                } else if b.charging {
                    loc::t(loc::Key::BatteryChargingPercent.arg(&b.percent.to_string()))
                } else if b.on_ac {
                    loc::t(loc::Key::BatteryPluggedIn.arg(&b.percent.to_string()))
                } else if let Some(secs) = b.life_secs.filter(|&s| s >= 60) {
                    let h = secs / 3600;
                    let m = (secs % 3600) / 60;
                    if h > 0 {
                        loc::t(loc::Key::BatteryRemainingHours.args(&[
                            &b.percent.to_string(),
                            &h.to_string(),
                            &m.to_string(),
                        ]))
                    } else {
                        loc::t(
                            loc::Key::BatteryRemainingMinutes
                                .args(&[&b.percent.to_string(), &m.to_string()]),
                        )
                    }
                } else {
                    loc::t(loc::Key::BatteryPercent.arg(&b.percent.to_string()))
                }
            }
            // Each tile names its own device + live percent; the chip edge falls back to the widget name.
            "bluetoothbattery" => {
                let devices = self.bluetooth_chip_devices(settings);
                // An arranged chip has no tiles to point at, so it names every device.
                let shown = match sub {
                    Some(tile) => devices.get(usize::from(tile)).map(std::slice::from_ref),
                    None => personalize::has_layout(settings, id).then_some(devices.as_slice()),
                };
                match shown {
                    Some(shown) if !shown.is_empty() => shown
                        .iter()
                        .map(bluetooth_device_line)
                        .collect::<Vec<_>>()
                        .join("\n"),
                    _ => loc::t("BluetoothBattery").to_owned(),
                }
            }
            "prayer" => {
                if let Some(moment) = self.prayer_moment(settings)
                    && let Some(cache) = self.prayer_cache(settings)
                {
                    let offset = cache.days[moment.next_day_index].event(moment.next).1;
                    let time = telemetry::format_prayer_time(
                        moment.next_utc_min,
                        offset,
                        settings.clock_24_hour,
                    );
                    let remaining =
                        telemetry::prayer_remaining_text(settings, moment.remaining_min);
                    let city = if cache.city.is_empty() {
                        settings.prayer_city.as_str()
                    } else {
                        cache.city.as_str()
                    };
                    format!(
                        "{} · {} · {remaining} · {city}",
                        moment.next.localized(),
                        time
                    )
                } else if settings.prayer_location().is_some() {
                    if self.prayer_fetching() {
                        loc::t(loc::Key::PrayerStatusFetching).to_owned()
                    } else {
                        loc::t(loc::Key::PrayerUnavailable).to_owned()
                    }
                } else {
                    loc::t(loc::Key::PrayerChooseCity).to_owned()
                }
            }
            "social_youtube" => {
                let snap = self
                    .social
                    .lock()
                    .ok()
                    .map(|g| g.youtube.clone())
                    .unwrap_or_default();
                if let Some(stats) = snap.data {
                    let count = if stats.hidden_subscriber_count {
                        "–".to_owned()
                    } else {
                        telemetry::format_social_compact_count(stats.subscriber_count)
                    };
                    format!(
                        "{} · {} {}",
                        stats.title,
                        count,
                        loc::t(loc::Key::SocialSubscribers)
                    )
                } else if let Some(err) = snap.error {
                    format!(
                        "{} · {}",
                        loc::t(loc::Key::WidgetSocialYouTube),
                        loc::t(err.status_key())
                    )
                } else if !telemetry::social_is_configured(
                    telemetry::SOCIAL_YOUTUBE_ID,
                    &settings.youtube_channel_id,
                ) {
                    let status_key =
                        if telemetry::normalize_social_handle(&settings.youtube_channel_id)
                            .is_some()
                        {
                            "SocialStatusApiKeyRequired"
                        } else {
                            "SocialStatusConfigure"
                        };
                    format!(
                        "{} · {}",
                        loc::t(loc::Key::WidgetSocialYouTube),
                        loc::t(status_key)
                    )
                } else {
                    loc::t(loc::Key::WidgetSocialYouTube).to_owned()
                }
            }
            "social_twitch" | "social_kick" | "social_instagram" | "social_x" => {
                let platform = telemetry::SocialFollowerPlatform::from_widget_id(id)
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
                    let count =
                        telemetry::format_social_compact_count_for_locale(stats.followers, lang);
                    if platform.has_following()
                        && let Some(following) = stats.following
                    {
                        let fol =
                            telemetry::format_social_compact_count_for_locale(following, lang);
                        format!(
                            "{} · {} {} · {} {}",
                            stats.handle,
                            fol,
                            loc::t(loc::Key::SocialFollowingShort),
                            count,
                            loc::t(platform.primary_label_key())
                        )
                    } else {
                        format!(
                            "{} · {} {}",
                            stats.handle,
                            count,
                            loc::t(platform.primary_label_key())
                        )
                    }
                } else if let Some(err) = snap.error {
                    format!(
                        "{} · {}",
                        loc::t(platform.title_key()),
                        loc::t(err.status_key())
                    )
                } else if handle.is_empty() {
                    format!(
                        "{} · {}",
                        loc::t(platform.title_key()),
                        loc::t(loc::Key::SocialStatusConfigure)
                    )
                } else if !telemetry::social_is_configured(platform.widget_id(), raw_handle) {
                    format!(
                        "{} · {}",
                        loc::t(platform.title_key()),
                        loc::t(loc::Key::SocialStatusApiKeyRequired)
                    )
                } else {
                    format!("{} · {handle}", loc::t(platform.title_key()))
                }
            }
            "twitch" => {
                let configured_channels = twitch_channels(settings);
                if configured_channels.is_empty() {
                    return format!(
                        "{} · {}",
                        loc::t(loc::Key::WidgetTwitch),
                        loc::t(loc::Key::TwitchUnconfigured)
                    );
                }
                let cache = self
                    .twitch
                    .lock()
                    .map(|guard| guard.clone())
                    .unwrap_or_default();
                if cache.channels.is_empty() {
                    return format!(
                        "{} · {}",
                        loc::t(loc::Key::WidgetTwitch),
                        loc::t(if cache.error {
                            "SystemDataUnavailable"
                        } else {
                            "AiUsageStatusLoading"
                        })
                    );
                }
                if let Some(channel) = twitch_single_channel(&configured_channels, &cache) {
                    let mut parts = vec![channel.display_name.clone()];
                    if channel.is_live {
                        if !channel.game_name.is_empty() {
                            parts.push(channel.game_name.clone());
                        }
                        parts.push(format!(
                            "● {}",
                            stream_viewers(channel.viewers, channel.viewers_unknown)
                        ));
                    } else {
                        parts.push(loc::t(loc::Key::TwitchOfflineSection).to_owned());
                    }
                    if let Some(followers) = channel.followers {
                        parts.push(format_twitch_followers(followers));
                    }
                    return parts.join(" · ");
                }
                let live_count = cache.live_count();
                if live_count > 0 {
                    let live_summary: Vec<String> = cache
                        .live_channels()
                        .take(3)
                        .map(|channel| {
                            let viewers = stream_viewers(channel.viewers, channel.viewers_unknown);
                            if let Some(followers) = channel.followers {
                                format!(
                                    "{} (● {viewers} · {})",
                                    channel.display_name,
                                    format_twitch_followers(followers)
                                )
                            } else {
                                format!("{} (● {viewers})", channel.display_name)
                            }
                        })
                        .collect();
                    format!(
                        "{} · {}",
                        loc::t(loc::Key::TwitchLiveNow.arg(&live_count.to_string())),
                        live_summary.join(", ")
                    )
                } else {
                    let offline_summary: Vec<String> = cache
                        .offline_channels()
                        .take(3)
                        .filter_map(|channel| {
                            channel.followers.map(|followers| {
                                format!(
                                    "{} ({})",
                                    channel.display_name,
                                    format_twitch_followers(followers)
                                )
                            })
                        })
                        .collect();
                    if offline_summary.is_empty() {
                        format!(
                            "{} · {}",
                            loc::t(loc::Key::WidgetTwitch),
                            loc::t(loc::Key::TwitchAllOffline)
                        )
                    } else {
                        format!(
                            "{} · {}",
                            loc::t(loc::Key::TwitchAllOffline),
                            offline_summary.join(", ")
                        )
                    }
                }
            }
            "kick" => {
                let configured_channels = kick_channels(settings);
                if configured_channels.is_empty() {
                    return format!(
                        "{} · {}",
                        loc::t(loc::Key::WidgetKick),
                        loc::t(loc::Key::KickUnconfigured)
                    );
                }
                let cache = self
                    .kick
                    .lock()
                    .map(|guard| guard.clone())
                    .unwrap_or_default();
                if cache.channels.is_empty() {
                    return format!(
                        "{} · {}",
                        loc::t(loc::Key::WidgetKick),
                        loc::t(if cache.error {
                            "SystemDataUnavailable"
                        } else {
                            "AiUsageStatusLoading"
                        })
                    );
                }
                if configured_channels.len() == 1
                    && let Some(channel) = cache.primary_channel()
                {
                    let mut parts = vec![channel.display_name.clone()];
                    if channel.is_live {
                        if !channel.category_name.is_empty() {
                            parts.push(channel.category_name.clone());
                        }
                        parts.push(format!(
                            "● {}",
                            stream_viewers(channel.viewers, channel.viewers_unknown)
                        ));
                    } else {
                        parts.push(loc::t(loc::Key::KickOfflineSection).to_owned());
                    }
                    if let Some(followers) = channel.followers {
                        parts.push(loc::t(
                            loc::Key::KickFollowers.arg(&telemetry::format_kick_count(followers)),
                        ));
                    }
                    return parts.join(" · ");
                }
                let live_count = cache.live_count();
                if live_count > 0 {
                    let live_summary: Vec<String> = cache
                        .live_channels()
                        .take(3)
                        .map(|channel| {
                            let viewers = stream_viewers(channel.viewers, channel.viewers_unknown);
                            if let Some(followers) = channel.followers {
                                format!(
                                    "{} (● {viewers} · {})",
                                    channel.display_name,
                                    loc::t(
                                        loc::Key::KickFollowers
                                            .arg(&telemetry::format_kick_count(followers))
                                    )
                                )
                            } else {
                                format!("{} (● {viewers})", channel.display_name)
                            }
                        })
                        .collect();
                    format!(
                        "{} · {}",
                        loc::t(loc::Key::KickLiveNow.arg(&live_count.to_string())),
                        live_summary.join(", ")
                    )
                } else {
                    let offline_summary: Vec<String> = cache
                        .offline_channels()
                        .take(3)
                        .filter_map(|channel| {
                            channel.followers.map(|followers| {
                                format!(
                                    "{} ({})",
                                    channel.display_name,
                                    loc::t(
                                        loc::Key::KickFollowers
                                            .arg(&telemetry::format_kick_count(followers))
                                    )
                                )
                            })
                        })
                        .collect();
                    if offline_summary.is_empty() {
                        format!(
                            "{} · {}",
                            loc::t(loc::Key::WidgetKick),
                            loc::t(loc::Key::KickAllOffline)
                        )
                    } else {
                        format!(
                            "{} · {}",
                            loc::t(loc::Key::KickAllOffline),
                            offline_summary.join(", ")
                        )
                    }
                }
            }
            _ => widget_name(id),
        }
    }

    pub fn handle_awake_click(
        &mut self,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        settings: &DockSettings,
    ) -> DirectClickOutcome {
        // The inline toggle switch is only rendered in the OFF state; while ON
        // the compact chip shows only the coffee icon and remaining time, so
        // clicking anywhere on it opens the Keep Awake menu.
        if !self.awake.is_active()
            && awake::chip_switch_bounds(width, height)
                .is_some_and(|(l, t, r, b)| (l..r).contains(&x) && (t..b).contains(&y))
        {
            self.awake.toggle(settings, Instant::now());
            DirectClickOutcome::Handled
        } else {
            DirectClickOutcome::OpenFlyout
        }
    }

    /// Inline controls execute directly. A flyout-enabled chip body opens its card.
    pub fn handle_direct_click(
        &mut self,
        id: &str,
        rel_x_dips: f32,
        width_dips: f32,
        settings: &mut DockSettings,
    ) -> DirectClickOutcome {
        self.handle_direct_click_with_launcher(id, rel_x_dips, width_dips, settings, |target| {
            pins::launch(target.to_owned());
        })
    }

    /// Handles a direct horizontal click on the Media chip using its actual rendered
    /// `(width_dips, height_dips)` so button hit-testing matches painting and hover exactly.
    pub fn handle_media_click(
        &mut self,
        rel_x_dips: f32,
        width_dips: f32,
        height_dips: f32,
        settings: &DockSettings,
    ) -> DirectClickOutcome {
        let has_media = self.has_media_title();
        if let Some((_, action)) =
            media_button_at(settings, width_dips, height_dips, has_media, rel_x_dips)
        {
            self.dispatch_media_command(media_key(action));
        }
        DirectClickOutcome::Handled
    }

    /// Handles a click on the Media cell of a vertical dock.
    pub fn handle_vertical_media_click(
        &mut self,
        rel_x_dips: f32,
        width_dips: f32,
    ) -> DirectClickOutcome {
        let has_media = self.has_media_title();
        if let Some(vk) = vertical_media_command(width_dips, has_media, rel_x_dips) {
            self.dispatch_media_command(vk);
        }
        DirectClickOutcome::Handled
    }

    pub fn handle_direct_click_with_launcher(
        &mut self,
        id: &str,
        rel_x_dips: f32,
        width_dips: f32,
        settings: &mut DockSettings,
        launch: impl Fn(&str),
    ) -> DirectClickOutcome {
        if custom_widgets::is_custom(id) {
            return DirectClickOutcome::OpenFlyout;
        }
        if telemetry::chip_click_opens_claude(id, settings) {
            launch(&telemetry::claude_app_target());
            return DirectClickOutcome::Handled;
        }
        if telemetry::ai_provider_meta(id).is_some()
            || telemetry::analytics_provider_meta(id).is_some()
            || telemetry::DeveloperWidget::from_id(id).is_some()
        {
            return DirectClickOutcome::OpenFlyout;
        }
        match canonical_widget_id(id) {
            "media" => self.handle_media_click(rel_x_dips, width_dips, 40.0, settings),
            "quicksettings" => {
                // Six independent zones: Wi-Fi toggle/picker, Bluetooth toggle/picker,
                // Night light, and the full-flyout chevron. A dock whose buttons the user
                // reordered passes the place of the pressed button on the original chip.
                match opentaskbar_ui::chip_spec::quick_settings_zone(
                    rel_x_dips,
                    width_dips,
                    &QuickSettingsGroup::ALL,
                ) {
                    0 => {
                        self.toggle_radio("wifi");
                        DirectClickOutcome::Handled
                    }
                    1 => DirectClickOutcome::OpenNetworkFlyout(NetworkPickerFocus::Wifi),
                    2 => {
                        self.toggle_radio("bluetooth");
                        DirectClickOutcome::Handled
                    }
                    3 => DirectClickOutcome::OpenNetworkFlyout(NetworkPickerFocus::Bluetooth),
                    4 => {
                        if telemetry::toggle_night_light() {
                            self.night_light_on =
                                telemetry::read_night_light().unwrap_or(!self.night_light_on);
                            self.last_night_light_check = Some(Instant::now());
                        } else {
                            launch("ms-settings:nightlight");
                        }
                        DirectClickOutcome::Handled
                    }
                    _ => DirectClickOutcome::OpenFlyout,
                }
            }
            "screenshot" => {
                if widget_screenshot::capture_chip_zone(
                    rel_x_dips,
                    width_dips,
                    widget_screenshot::handle_screenshot_flyout_action,
                ) {
                    DirectClickOutcome::Handled
                } else {
                    DirectClickOutcome::Failed
                }
            }
            // The compact Island dispatch supplies only an x coordinate. Dock clicks use the full rectangle.
            "awake" => self.handle_awake_click(rel_x_dips, 20.0, width_dips, 40.0, settings),
            "bluetoothbattery"
            | "stopwatch"
            | "countdown"
            | "focus"
            | "clock"
            | "worldclock"
            | "audio"
            | "brightness"
            | "powermode"
            | "weather"
            // Finance chips answer `OpenFlyout`; the dock routes them through
            // `keeps_dock_flyout` to their dedicated single-instrument flyouts.
            | "currency"
            | "crypto"
            | "stockmarket"
            | "dayprogress"
            | "weekprogress"
            | "monthprogress"
            | "yearprogress"
            | "stats"
            | "netspeed"
            | "storage"
            | "keyboard"
            | "clipboardhistory"
            | "todo"
            | "quicknotes"
            | "filedrop"
            | "prayer"
            | "gitstatus"
            | "githubactivity"
            | "email"
            | "social_youtube"
            | "social_twitch"
            | "social_kick"
            | "social_instagram"
            | "social_x"
            | "kick"
            | "twitch"
            | "screentime"
            | sticky_notes::WIDGET_ID => DirectClickOutcome::OpenFlyout,
            _ => DirectClickOutcome::Handled,
        }
    }

    /// Middle-click quick actions on dock widget chips (mute, play/pause, lap/reset, force refresh,
    /// or jump directly to the system tool). Returns `true` when the widget handled the click.
    pub fn handle_middle_click(&mut self, widget_id: &str, settings: &DockSettings) -> bool {
        let id = canonical_widget_id(widget_id);
        if self.is_preview() {
            // Fail-closed allowlist for preview middle-click: pure in-memory edits only.
            return match id {
                "audio" => {
                    self.audio_muted = !self.audio_muted;
                    self.tooltip_text = None;
                    true
                }
                "stopwatch" => {
                    if self.stopwatch_running {
                        crate::model::push_stopwatch_lap(
                            &mut self.stopwatch_laps,
                            self.stopwatch_secs,
                            self.stopwatch_cs,
                        );
                    } else {
                        self.stopwatch_secs = 0;
                        self.stopwatch_cs = 0;
                        self.stopwatch_laps.clear();
                    }
                    true
                }
                _ => false,
            };
        }
        if let Some(ai) = telemetry::ai_provider_meta(id) {
            telemetry::refresh_ai_provider(&self.ai_usage, ai.id, true);
            self.refresh_ai_full(ai.id);
            return true;
        }
        if let Some(analytics) = telemetry::analytics_provider_meta(id) {
            return self.refresh_analytics_provider(analytics.id, settings, true);
        }
        if let Some(widget) = telemetry::DeveloperWidget::from_id(id) {
            super::developer::request_refresh(widget);
            return true;
        }
        match canonical_widget_id(id) {
            "powermode" => {
                let changed = self
                    .power_mode
                    .lock()
                    .is_ok_and(|mut ctrl| ctrl.cycle().is_ok());
                if changed {
                    self.tooltip_text = None;
                }
                changed
            }
            "audio" => {
                toggle_audio_mute();
                if !self.is_preview() {
                    (self.audio_vol, self.audio_muted) = telemetry::audio_snapshot_peek().audio;
                }
                self.tooltip_text = None;
                true
            }
            "brightness" => {
                self.refresh_brightness_forced();
                true
            }
            "media" => {
                self.dispatch_media_command(VK_MEDIA_PLAY_PAUSE);
                true
            }
            "stopwatch" => {
                if self.stopwatch_running {
                    crate::model::push_stopwatch_lap(
                        &mut self.stopwatch_laps,
                        self.stopwatch_secs,
                        self.stopwatch_cs,
                    );
                } else {
                    self.stopwatch_secs = 0;
                    self.stopwatch_cs = 0;
                    self.stopwatch_debt_secs = 0.0;
                    self.stopwatch_laps.clear();
                }
                true
            }
            "countdown" => {
                self.countdown_running = false;
                self.countdown_remaining_secs = self.countdown_total_secs;
                true
            }
            "focus" => {
                self.focus.with_mut(|s| s.reset());
                self.sync_focus_mirrors();
                true
            }
            "screenshot" => {
                widget_screenshot::spawn_instant_screenshot_capture();
                true
            }
            "stats" => {
                pins::launch("taskmgr.exe".to_owned());
                true
            }
            "netspeed" => {
                pins::launch("ms-settings:network".to_owned());
                true
            }
            "bluetoothbattery" => {
                pins::launch("ms-settings:bluetooth".to_owned());
                true
            }
            "storage" => {
                pins::launch("explorer.exe".to_owned());
                true
            }
            "weather" => {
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
                let retry_at = Instant::now() + std::time::Duration::from_secs(30 * 60);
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
            "currency" => {
                self.refresh_currency_pairs(settings, true);
                true
            }
            "crypto" => {
                telemetry::refresh_crypto(
                    &self.crypto,
                    &settings.crypto_watchlist(),
                    &settings.crypto_quote(),
                    settings.crypto_refresh_minutes(),
                    settings.crypto_period_hours(),
                    true,
                    crate::island_quotes::island_quote_enabled(settings, "crypto"),
                );
                true
            }
            "stockmarket" => {
                self.refresh_stock_market_symbols(settings, true);
                true
            }
            // Middle-click refreshes only the clicked instance; other
            // instances keep their own schedules (see poll_* methods).
            "gitstatus" => {
                self.refresh_git_status_instance(widget_id, settings, true);
                true
            }
            "githubactivity" => {
                self.refresh_github_activity_instance(widget_id, settings, true);
                true
            }
            "email" => {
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
            "prayer" => self.request_prayer_manual_refresh_for(widget_id, settings),
            "worldclock" => {
                // With a picked watchlist every city has its own chip, so there
                // is nothing to cycle; cycling only drives the single chip used
                // when no watchlist is configured.
                if settings.worldclock_cities.is_empty() {
                    let _ = self.cycle_worldclock_city(settings);
                    true
                } else {
                    false
                }
            }
            "social_youtube" => {
                telemetry::refresh_youtube(&self.social, &settings.youtube_channel_id, true);
                true
            }
            "social_twitch" | "social_kick" | "social_instagram" | "social_x" => {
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
            "awake" => {
                self.awake.toggle(settings, Instant::now());
                self.tooltip_text = None;
                true
            }
            "twitch" => {
                let channels = twitch_channels(settings);
                if channels.is_empty() {
                    return false;
                }
                telemetry::refresh_twitch(&self.twitch, &channels, true);
                true
            }
            "kick" => {
                let channels = kick_channels(settings);
                if channels.is_empty() {
                    return false;
                }
                telemetry::refresh_kick(&self.kick, &channels, true);
                true
            }
            _ => false,
        }
    }

    /// Quick secondary (right-click) shortcuts matching reference widget context menus.
    pub fn handle_secondary_click(
        &mut self,
        id: &str,
        settings: &mut DockSettings,
    ) -> Option<DirectClickOutcome> {
        match id {
            "stopwatch" => {
                self.stopwatch_running = false;
                self.stopwatch_secs = 0;
                self.stopwatch_cs = 0;
                self.stopwatch_debt_secs = 0.0;
                self.stopwatch_laps.clear();
                Some(DirectClickOutcome::Handled)
            }
            "countdown" => {
                self.countdown_running = false;
                self.countdown_remaining_secs = self.countdown_total_secs;
                Some(DirectClickOutcome::Handled)
            }
            "focus" => {
                // Reset the shared session, then mirror its values back. Resetting only the
                // legacy mirror let the next tick restore the still-running shared session.
                self.focus.with_mut(|s| s.reset());
                self.sync_focus_mirrors();
                Some(DirectClickOutcome::Handled)
            }
            "audio" => {
                pins::launch("ms-settings:sound".to_owned());
                Some(DirectClickOutcome::Handled)
            }
            "brightness" => {
                pins::launch("ms-settings:display".to_owned());
                Some(DirectClickOutcome::Handled)
            }
            "powermode" => {
                pins::launch("ms-settings:powersleep".to_owned());
                Some(DirectClickOutcome::Handled)
            }
            "quicksettings" => {
                settings.focus_mode = !settings.focus_mode;
                Some(DirectClickOutcome::SettingsChanged)
            }
            _ => None,
        }
    }
}

/// Pure day-of-week index (`0 = Sunday ..= 6 = Saturday`) from Gregorian `(year, month, day)`.
fn gregorian_weekday(year: i32, month: u32, day: u32) -> u32 {
    const OFFSETS: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let m = month.clamp(1, 12) as usize;
    let y = if m < 3 { year - 1 } else { year };
    ((y + y / 4 - y / 100 + y / 400 + OFFSETS[m - 1] + day as i32).rem_euclid(7)) as u32
}

/// The Clock chip, which needs nothing but the settings and the local time, so
/// the dock can repaint it while a widget flyout holds the widget runtime.
pub fn clock_chip_spec(settings: &DockSettings) -> WidgetChipSpec {
    clock_chip_spec_at(settings, telemetry::local_clock_info())
}

/// Deterministic Clock chip builder using an injected [`telemetry::LocalClockInfo`].
pub fn clock_chip_spec_at(
    settings: &DockSettings,
    info: telemetry::LocalClockInfo,
) -> WidgetChipSpec {
    let (time, date) = telemetry::format_clock(&info, settings);
    let weekday = if matches!(
        settings.date_style,
        opentaskbar_core::settings::ClockDateStyle::DayAndShortDate
            | opentaskbar_core::settings::ClockDateStyle::MonthDayWeekday
    ) {
        String::new()
    } else {
        info.weekday_short
    };
    let month_short: String = telemetry::month_name(info.month).chars().take(3).collect();
    let weekday_full = telemetry::weekday_name(gregorian_weekday(info.year, info.month, info.day));
    let appearance = settings.clock_appearance.resolved();
    let second = (settings
        .insight_enabled(opentaskbar_core::settings::WidgetInsight::ClockSecondHand)
        && appearance == opentaskbar_core::settings::ClockAppearance::AnalogDial)
        .then_some(info.second.min(59) as u8);
    let font = settings.clock_font_family();
    WidgetChipSpec::Clock {
        layout: settings.clock_date_layout,
        appearance,
        sky_time: SkyTime::from_minutes(info.hour * 60 + info.minute),
        time,
        date,
        weekday,
        hour: info.hour.min(23) as u8,
        minute: info.minute.min(59) as u8,
        second,
        day: info.day.clamp(1, 31) as u8,
        month_short,
        weekday_full,
        year: info.year,
        tz_label: info.tz_label,
        numeric_date: settings.date_style
            == opentaskbar_core::settings::ClockDateStyle::NumericDate,
        font,
    }
}

fn media_key(action: MediaButtonAction) -> u16 {
    match action {
        MediaButtonAction::Prev => VK_MEDIA_PREV_TRACK,
        MediaButtonAction::PlayPause => VK_MEDIA_PLAY_PAUSE,
        MediaButtonAction::Next => VK_MEDIA_NEXT_TRACK,
    }
}

/// Media key of the transport button under `rel_x`.
fn media_click_command(
    style: opentaskbar_core::settings::MediaChipStyle,
    width_dips: f32,
    height_dips: f32,
    has_media: bool,
    rel_x: f32,
) -> Option<u16> {
    opentaskbar_ui::media_style::media_hit_button(style, width_dips, height_dips, has_media, rel_x)
        .map(|(_, action)| media_key(action))
}

/// Transport button of the horizontal Media chip under `rel_x`: hover index and action.
#[must_use]
pub fn media_button_at(
    settings: &DockSettings,
    width_dips: f32,
    height_dips: f32,
    has_media: bool,
    rel_x: f32,
) -> Option<(u8, MediaButtonAction)> {
    if personalize::has_layout(settings, "media") {
        let index = opentaskbar_ui::chip_look::composed_transport_at(width_dips, has_media, rel_x)?;
        let action = match index {
            0 => MediaButtonAction::Prev,
            1 => MediaButtonAction::PlayPause,
            _ => MediaButtonAction::Next,
        };
        return Some((index, action));
    }
    opentaskbar_ui::media_style::media_hit_button(
        settings.media_chip_style(),
        width_dips,
        height_dips,
        has_media,
        rel_x,
    )
}

/// Cover and timeline of the arranged Media chip `snap` is painted on; `None` while the user
/// has not arranged it.
fn arranged_media_zones(
    settings: &DockSettings,
    snap: &telemetry::MediaSessionSnapshot,
    width_dips: f32,
    height_dips: f32,
) -> Option<opentaskbar_ui::chip_look::ComposedMediaZones> {
    let parts: Vec<_> = settings
        .widget_personal("media")?
        .layout
        .as_ref()?
        .visible()
        .collect();
    let has_media = !snap.title.is_empty();
    let has_timeline = media_timeline_ready(snap);
    // The time stands in for a missing artist.
    let has_artist = !snap.artist.trim().is_empty()
        || has_timeline
        || (has_media && snap.timeline_status.is_live());
    Some(opentaskbar_ui::chip_look::composed_media_zones(
        &parts,
        opentaskbar_ui::chip_look::MediaContent {
            has_media,
            has_artist,
            has_timeline,
        },
        width_dips,
        height_dips,
    ))
}

/// Whether the item has a length its progress can be drawn in.
fn media_timeline_ready(snap: &telemetry::MediaSessionSnapshot) -> bool {
    snap.timeline_status.is_ready() && snap.effective_duration_secs_f64() > 0.0
}

/// Whether `rel_x` is on the album cover of the horizontal Media chip, which switches the
/// media session.
#[must_use]
pub fn media_art_at(
    settings: &DockSettings,
    snap: &telemetry::MediaSessionSnapshot,
    width_dips: f32,
    height_dips: f32,
    rel_x: f32,
) -> bool {
    match arranged_media_zones(settings, snap, width_dips, height_dips) {
        Some(zones) => zones.on_cover(rel_x),
        None => opentaskbar_ui::media_style::media_art_hit(
            settings.media_chip_style(),
            width_dips,
            height_dips,
            !snap.title.is_empty(),
            rel_x,
        ),
    }
}

/// Timeline of the horizontal Media chip under a pointer at (`rel_x`, `rel_y`), or `None`
/// beside it and while the current item cannot seek.
#[must_use]
pub fn media_seek_bar_at(
    settings: &DockSettings,
    snap: &telemetry::MediaSessionSnapshot,
    (width_dips, height_dips): (f32, f32),
    (rel_x, rel_y): (f32, f32),
) -> Option<MediaSeekBar> {
    if !snap.can_seek || !media_timeline_ready(snap) {
        return None;
    }
    if let Some(zones) = arranged_media_zones(settings, snap, width_dips, height_dips) {
        let (left, right) = zones.timeline_at(rel_x, rel_y, height_dips)?;
        return Some(MediaSeekBar {
            left,
            width: right - left,
        });
    }
    if !opentaskbar_ui::media_style::media_supports_timeline_scrub(settings.media_chip_style()) {
        return None;
    }
    let duration = snap.effective_duration_secs_f64().round().max(0.0) as u64;
    media_chip_seek_bar(
        width_dips,
        height_dips,
        &media_ext::format_clock(snap.position_secs.min(duration)),
        &media_ext::format_clock(duration),
        rel_x,
        rel_y,
    )
}

/// Look whose capture zones the Screenshot chip paints. An arranged chip has the thirds of
/// the original one.
#[must_use]
pub fn capture_look(settings: &DockSettings) -> opentaskbar_core::settings::ChipLook {
    if personalize::has_layout(settings, "screenshot") {
        opentaskbar_core::settings::ChipLook::Original
    } else {
        settings.chip_look("screenshot")
    }
}

/// Most detail lines a tooltip lists under its own text.
const TOOLTIP_DETAIL_LINES: usize = 4;

/// Name, charge and state of one wireless device for a tooltip.
fn bluetooth_device_line(dev: &opentaskbar_ui::chip_spec::BluetoothChipDevice) -> String {
    use opentaskbar_ui::chip_spec::WirelessChipState;

    match dev.state {
        WirelessChipState::Disconnected => {
            format!("{} · {}", dev.name, loc::t("StockMarketDisconnected"))
        }
        WirelessChipState::Sleeping => {
            format!(
                "{} · {}",
                dev.name,
                loc::t_fmt("WirelessBatteryStale", &[&format_percent(dev.percent)])
            )
        }
        WirelessChipState::Charging => {
            format!(
                "{} · {} · {}",
                dev.name,
                format_percent(dev.percent),
                loc::t("Charging")
            )
        }
        WirelessChipState::Low => format!(
            "{} · {} · {}",
            dev.name,
            format_percent(dev.percent),
            loc::t("WirelessBatteryStateLow")
        ),
        WirelessChipState::Critical => format!(
            "{} · {} · {}",
            dev.name,
            format_percent(dev.percent),
            loc::t("WirelessBatteryStateCritical")
        ),
        WirelessChipState::Normal => {
            format!("{} · {}", dev.name, format_percent(dev.percent))
        }
    }
}

/// Adds one line per detail the text does not mention yet.
fn append_detail_lines(text: &mut String, lines: Vec<(String, String)>) {
    let mut added = 0;
    for (label, value) in lines {
        if added == TOOLTIP_DETAIL_LINES {
            break;
        }
        // Short values such as "On" may be part of another word.
        if value.chars().count() > 3 && text.contains(&value) {
            continue;
        }
        // One line of the text may already pair the two, such as a device and its charge.
        if text.lines().any(|known| {
            if label.is_empty() {
                known == value
            } else {
                known.contains(&label) && known.contains(&value)
            }
        }) {
            continue;
        }
        let line = if label.is_empty() {
            value
        } else {
            format!("{label}: {value}")
        };
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&line);
        added += 1;
    }
}

/// A vertical cell never paints the selected media style, so its click zones stay the
/// original ones and do not move with buttons that are not on screen.
fn vertical_media_command(width_dips: f32, has_media: bool, rel_x: f32) -> Option<u16> {
    media_click_command(
        opentaskbar_core::settings::MediaChipStyle::Original,
        width_dips,
        40.0,
        has_media,
        rel_x,
    )
}

#[cfg(test)]
mod chip_behavior_tests {
    use super::*;

    fn sample_drives() -> Vec<telemetry::DriveSpace> {
        vec![
            telemetry::DriveSpace {
                letter: 'C',
                free_gb: 240.0,
                total_gb: 465.0,
            },
            telemetry::DriveSpace {
                letter: 'D',
                free_gb: 470.0,
                total_gb: 1000.0,
            },
        ]
    }

    #[test]
    fn storage_compact_density_keeps_all_drives_compact_while_primary_only_drops_d() {
        let drives = sample_drives();

        // Compact density (`WidgetDensity::Compact`): keeps C: and D:, drops verbose capacity pair.
        let (compact_rows, compact_ratios) = build_storage_chip_drives(&drives, false, true);
        assert_eq!(compact_rows.len(), 2);
        assert_eq!(compact_rows[0], ("C:".to_owned(), String::new()));
        assert_eq!(compact_rows[1], ("D:".to_owned(), String::new()));
        assert!(compact_ratios.contains_key("C:") && compact_ratios.contains_key("D:"));
        assert!(storage_width_dips_for(2, false, true) < storage_width_dips_for(2, false, false));

        // Primary-drive-only (`StorageCompactMode`): shows only C:.
        let (primary_rows, _) = build_storage_chip_drives(&drives, true, false);
        assert_eq!(primary_rows.len(), 1);
        assert_eq!(primary_rows[0].0, "C:");
        assert_ne!(primary_rows[0].1, "");

        // Normal density: shows both C: and D: with full `free / total` capacity pair.
        let (full_rows, _) = build_storage_chip_drives(&drives, false, false);
        assert_eq!(full_rows.len(), 2);
        assert!(full_rows[0].1.contains(" / "));
        assert!(full_rows[1].1.contains(" / "));
    }

    #[test]
    fn media_zones_follow_the_chip_that_is_painted() {
        use opentaskbar_core::settings::{ChipPartLayout, MediaChipStyle};
        use opentaskbar_ui::chip_look::composed_transport_at;
        use opentaskbar_ui::media_style::{media_art_hit, media_hit_button};

        let mut settings = DockSettings::default();
        let sweep = || (0_u16..=61).map(|step| f32::from(step) * 4.0);
        for style in MediaChipStyle::ALL {
            settings.set_media_chip_style(style);
            for (has_media, x) in sweep().flat_map(|x| [(true, x), (false, x)]) {
                assert_eq!(
                    media_button_at(&settings, 244.0, 40.0, has_media, x),
                    media_hit_button(style, 244.0, 40.0, has_media, x)
                );
                assert_eq!(
                    media_art_at(&settings, &media_item(has_media), 244.0, 40.0, x),
                    media_art_hit(style, 244.0, 40.0, has_media, x)
                );
            }
        }

        settings.set_chip_part_layout("media", Some(ChipPartLayout::default()));
        for (has_media, x) in sweep().flat_map(|x| [(true, x), (false, x)]) {
            let button = media_button_at(&settings, 244.0, 40.0, has_media, x);
            assert_eq!(
                button.map(|(index, _)| index),
                composed_transport_at(244.0, has_media, x)
            );
            let on_cover = media_art_at(&settings, &media_item(has_media), 244.0, 40.0, x);
            assert!(!(on_cover && button.is_some()));
        }
        // The cover comes first in the default order, with or without an item.
        assert!(media_art_at(
            &settings,
            &media_item(true),
            244.0,
            40.0,
            16.0
        ));
        assert!(media_art_at(
            &settings,
            &media_item(false),
            244.0,
            40.0,
            16.0
        ));
        // The single button of a chip without a session is play/pause.
        assert_eq!(
            media_button_at(&settings, 244.0, 40.0, false, 230.0),
            Some((1, MediaButtonAction::PlayPause))
        );
    }

    fn media_item(present: bool) -> telemetry::MediaSessionSnapshot {
        let mut snap = telemetry::MediaSessionSnapshot::default();
        if present {
            snap.title = "Midnight City".into();
            snap.artist = "M83".into();
            snap.duration_secs = 240;
            snap.duration_secs_f64 = 240.0;
            snap.position_secs = 60;
            snap.position_secs_f64 = 60.0;
            snap.timeline_status = telemetry::TimelineStatus::Ready;
            snap.can_seek = true;
        }
        snap
    }

    #[test]
    fn the_seek_bar_is_on_the_timeline_each_chip_paints() {
        use opentaskbar_core::settings::{ChipPart, ChipPartLayout, MediaChipStyle};

        let snap = media_item(true);
        let size = (244.0, 40.0);
        let hits = |settings: &DockSettings, snap: &telemetry::MediaSessionSnapshot| {
            let mut hits = Vec::new();
            for (x, y) in (0_u16..244).flat_map(|x| (0_u16..40).map(move |y| (x, y))) {
                let point = (f32::from(x), f32::from(y));
                if let Some(bar) = media_seek_bar_at(settings, snap, size, point) {
                    hits.push((point, bar));
                }
            }
            hits
        };
        let mut settings = DockSettings::default();
        for style in MediaChipStyle::ALL {
            settings.set_media_chip_style(style);
            let row = hits(&settings, &snap);
            assert_eq!(!row.is_empty(), style == MediaChipStyle::Original);
            assert!(row.iter().all(|((_, y), _)| *y > 20.0));
        }

        // Every order keeps the timeline where it is drawn, for every style.
        for order in [
            [
                ChipPart::Icon,
                ChipPart::Text,
                ChipPart::Value,
                ChipPart::Graph,
            ],
            [
                ChipPart::Graph,
                ChipPart::Value,
                ChipPart::Text,
                ChipPart::Icon,
            ],
        ] {
            settings.set_chip_part_layout("media", ChipPartLayout::from_parts(&order, &[]));
            let band = hits(&settings, &snap);
            let (_, bar) = *band.first().expect("a timeline");
            for ((x, y), hit) in band {
                assert_eq!(hit, bar);
                assert!((bar.left - 3.0..=bar.left + bar.width + 3.0).contains(&x));
                assert!((y - 20.0).abs() <= 9.0);
                assert!(media_button_at(&settings, size.0, size.1, true, x).is_none());
                assert!(!media_art_at(&settings, &snap, size.0, size.1, x));
            }
            assert_eq!(bar.ratio_at(bar.left), 0.0);
            assert_eq!(bar.ratio_at(bar.left + bar.width * 0.5), 0.5);
            assert_eq!(bar.ratio_at(bar.left + bar.width + 40.0), 1.0);
        }

        // Items that cannot seek leave the press to the chip.
        let mut fixed = media_item(true);
        fixed.can_seek = false;
        let mut endless = media_item(true);
        endless.timeline_status = telemetry::TimelineStatus::LiveStream;
        for snap in [fixed, endless, media_item(false)] {
            assert_eq!(
                hits(&settings, &snap),
                Vec::<((f32, f32), MediaSeekBar)>::new()
            );
        }
        settings.set_chip_part_layout(
            "media",
            ChipPartLayout::from_parts(&[ChipPart::Icon, ChipPart::Value], &[]),
        );
        assert_eq!(
            hits(&settings, &snap),
            Vec::<((f32, f32), MediaSeekBar)>::new()
        );
    }

    /// The zones come from the media item, the paint from the chip built out of it.
    #[test]
    fn arranged_media_zones_match_the_chip_that_is_built() {
        use opentaskbar_core::settings::ChipPartLayout;
        use opentaskbar_ui::chip_look::{ChipLookData, ComposedChip, ComposedControls, layout};
        use opentaskbar_ui::chip_marks::ChipMark;

        let mut settings = DockSettings::default();
        settings.set_chip_part_layout("media", Some(ChipPartLayout::default()));
        let mut nameless = media_item(true);
        nameless.artist.clear();
        let mut live = nameless.clone();
        live.timeline_status = telemetry::TimelineStatus::LiveStream;
        for snap in [media_item(true), nameless, live, media_item(false)] {
            let runtime = WidgetRuntime::default();
            *runtime.media_session.lock().expect("media session") = snap.clone();
            let spec = runtime.chip_spec("media", &settings, true);
            let WidgetChipSpec::Styled {
                data: ChipLookData::Composed(chip),
                ..
            } = personalize::personalize("media", spec, &settings, false)
            else {
                panic!("an arranged chip");
            };
            // Other tests share the global hint the controls come from.
            let chip = ChipLookData::Composed(ComposedChip {
                controls: ComposedControls::Transport {
                    has_media: !snap.title.is_empty(),
                    playing: false,
                },
                ..chip
            });
            for width in [60.0, 120.0, 180.0, 244.0, 320.0] {
                let painted = layout(
                    &chip,
                    opentaskbar_core::settings::ChipLook::Original,
                    Some((width, 40.0)),
                    &|text, size, _| text.chars().count() as f32 * size * 0.55,
                );
                let zones = arranged_media_zones(&settings, &snap, width, 40.0).expect("arranged");
                let span = |wanted: fn(&ChipMark) -> bool| {
                    painted
                        .marks
                        .iter()
                        .find(|mark| wanted(mark))
                        .map(ChipMark::span)
                };
                assert_eq!(
                    span(|mark| matches!(mark, ChipMark::Cover { .. })),
                    zones.cover
                );
                assert_eq!(
                    span(|mark| matches!(mark, ChipMark::Bar { .. })),
                    zones.timeline
                );
            }
        }
    }

    #[test]
    fn an_arranged_screenshot_chip_captures_by_thirds() {
        use opentaskbar_core::settings::{ChipLook, ChipPartLayout};

        let mut settings = DockSettings::default();
        settings.set_chip_look("screenshot", ChipLook::Split);
        assert_eq!(capture_look(&settings), ChipLook::Original);
        settings.set_chip_part_layout("screenshot", Some(ChipPartLayout::default()));
        assert_eq!(capture_look(&settings), ChipLook::Original);
    }

    #[test]
    fn detail_lines_extend_a_tooltip_without_repeating_it() {
        let line = |label: &str, value: &str| (label.to_owned(), value.to_owned());
        let mut text = "Song · Artist".to_owned();
        append_detail_lines(
            &mut text,
            vec![
                line("Artist", "Artist"),
                line("Elapsed", "0:10 / 3:00"),
                line("", "Laps: 3"),
                line("", "Laps: 3"),
                line("Wi-Fi", "On"),
                line("Bluetooth", "On"),
                line("Night light", "Off"),
            ],
        );
        assert_eq!(
            text,
            "Song · Artist\nElapsed: 0:10 / 3:00\nLaps: 3\nWi-Fi: On\nBluetooth: On"
        );
    }

    #[test]
    fn detail_tooltips_do_not_replace_the_cached_short_one() {
        let settings = DockSettings::default();
        let mut runtime = WidgetRuntime::with_settings(&settings);
        let short = runtime
            .hover_tooltip("stopwatch", None, &settings)
            .to_owned();
        let details = runtime
            .detail_tooltip("stopwatch", &settings, true)
            .to_owned();
        assert!(details.starts_with(&short) && details.len() > short.len());
        assert_eq!(runtime.hover_tooltip("stopwatch", None, &settings), short);
        // Screenshot has nothing to add before the first capture.
        let short = runtime
            .hover_tooltip("screenshot", None, &settings)
            .to_owned();
        assert_eq!(
            runtime.detail_tooltip("screenshot", &settings, true),
            short.as_str()
        );
    }

    #[test]
    fn vertical_media_clicks_keep_their_zones_for_every_style() {
        let width = 56.0;
        assert_eq!(
            vertical_media_command(width, true, 10.0),
            Some(VK_MEDIA_PREV_TRACK)
        );
        assert_eq!(
            vertical_media_command(width, true, 40.0),
            Some(VK_MEDIA_PLAY_PAUSE)
        );
        assert_eq!(vertical_media_command(width, false, 10.0), None);
        assert_eq!(
            vertical_media_command(width, false, 30.0),
            Some(VK_MEDIA_PLAY_PAUSE)
        );
        // The horizontal styles hit other buttons at the same spot.
        assert!(
            opentaskbar_core::settings::MediaChipStyle::ALL
                .into_iter()
                .any(|style| media_click_command(style, width, 40.0, true, 10.0)
                    != vertical_media_command(width, true, 10.0))
        );
    }

    #[test]
    fn media_is_flyout_free_while_wireless_and_dayprogress_open_flyout() {
        let mut runtime = WidgetRuntime::default();
        let mut settings = DockSettings::default();
        assert!(!widget_has_flyout("media"));
        assert!(widget_has_flyout("bluetoothbattery"));
        assert!(widget_has_flyout("dayprogress"));
        assert!(widget_has_flyout("weekprogress"));
        assert!(widget_has_flyout("monthprogress"));
        assert!(widget_has_flyout("yearprogress"));

        // Media body clicks are handled in place (no flyout); transport controls execute directly.
        assert_eq!(
            runtime.handle_direct_click("media", 20.0, 244.0, &mut settings),
            DirectClickOutcome::Handled
        );
        // Wireless Battery now opens the Layout B flyout (Bluetooth settings moved to middle-click & flyout header).
        let launched = std::cell::RefCell::new(Vec::new());
        assert_eq!(
            runtime.handle_direct_click_with_launcher(
                "bluetoothbattery",
                20.0,
                140.0,
                &mut settings,
                |uri| launched.borrow_mut().push(uri.to_owned()),
            ),
            DirectClickOutcome::OpenFlyout
        );
        assert!(launched.borrow().is_empty());
        // The Claude chip opens its usage flyout unless "open Claude" is on.
        launched.borrow_mut().clear();
        let mut click_claude = |settings: &mut DockSettings| {
            runtime.handle_direct_click_with_launcher(
                "aiusage_claude",
                20.0,
                120.0,
                settings,
                |target| launched.borrow_mut().push(target.to_owned()),
            )
        };
        assert_eq!(click_claude(&mut settings), DirectClickOutcome::OpenFlyout);
        set_setting(
            &mut settings,
            telemetry::AI_CLAUDE_OPEN_APP_SETTING,
            true.into(),
        );
        assert!(telemetry::chip_click_opens_claude(
            "aiusage_claude",
            &settings
        ));
        // Other AI providers keep their flyout.
        assert!(!telemetry::chip_click_opens_claude(
            "aiusage_codex",
            &settings
        ));
        assert_eq!(click_claude(&mut settings), DirectClickOutcome::Handled);
        set_setting(
            &mut settings,
            telemetry::AI_CLAUDE_OPEN_APP_SETTING,
            false.into(),
        );
        assert_eq!(*launched.borrow(), vec![telemetry::claude_app_target()]);
        assert_eq!(
            runtime.handle_direct_click("dayprogress", 20.0, 102.0, &mut settings),
            DirectClickOutcome::OpenFlyout
        );
    }

    #[test]
    fn an_extra_city_click_keeps_the_primary_retry_window() {
        // Regression: clicking an extra city's chip used to reserve the single
        // global retry window, pushing the primary city's background retry out
        // by 30 minutes. Each city now keeps its own retry slot.
        let mut runtime = WidgetRuntime::default();
        let mut settings = DockSettings {
            weather_city: "Ankara".to_owned(),
            ..Default::default()
        };
        settings.extra.insert(
            "WeatherExtraCities".to_owned(),
            serde_json::json!(["Istanbul"]),
        );
        let extra_id = format!(
            "weather@{}",
            opentaskbar_core::settings::location_slug("Istanbul")
        );
        assert_eq!(
            settings.weather_city_for_widget(&extra_id).as_deref(),
            Some("Istanbul")
        );

        // A primary click reserves the global window.
        assert!(runtime.handle_middle_click("weather", &settings));
        assert!(runtime.weather_retry_at.is_some());

        // An extra click must leave the primary window untouched and record
        // the extra city's own retry slot instead.
        runtime.weather_retry_at = None;
        runtime.weather_extra_retry.clear();
        assert!(runtime.handle_middle_click(&extra_id, &settings));
        assert!(
            runtime.weather_retry_at.is_none(),
            "an extra-city click must not reserve the primary retry window"
        );
        assert!(runtime.weather_extra_retry.contains_key("istanbul"));
    }

    #[test]
    fn bluetooth_chip_applies_kind_overrides_immediately() {
        let runtime = WidgetRuntime::default();
        {
            let mut cache = runtime.bt_battery.lock().unwrap();
            cache.devices.push(BluetoothBatteryDevice::new(
                "hid:046D:C547:1".to_owned(),
                "Custom Wireless".to_owned(),
                82,
                BluetoothDeviceKind::Generic,
            ));
        }
        let mut settings = DockSettings::default();
        settings.extra.insert(
            "WirelessBatteryKindOverrides".to_owned(),
            serde_json::json!({ "hid:046d:c547:1": "mouse" }),
        );
        let WidgetChipSpec::Bluetooth { devices, .. } =
            runtime.chip_spec("bluetoothbattery", &settings, true)
        else {
            panic!("expected Bluetooth chip");
        };
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].kind, BluetoothDeviceKind::Mouse);
        assert_eq!(devices[0].percent, 82);
    }

    #[test]
    fn an_arranged_bluetooth_chip_names_every_device_once_in_its_tooltip() {
        use opentaskbar_core::settings::{ChipPart, ChipPartLayout};

        let mut runtime = WidgetRuntime::default();
        {
            let mut cache = runtime.bt_battery.lock().unwrap();
            for (id, name, percent) in [
                ("hid:046D:C547:1", "Desk Mouse", 82),
                ("hid:046D:C548:1", "Desk Keyboard", 9),
            ] {
                cache.devices.push(BluetoothBatteryDevice::new(
                    id.to_owned(),
                    name.to_owned(),
                    percent,
                    BluetoothDeviceKind::Mouse,
                ));
            }
        }
        let mut settings = DockSettings::default();
        let plain = runtime.build_hover_tooltip("bluetoothbattery", None, &settings);
        assert!(!plain.contains("Desk Mouse"), "{plain}");

        settings.set_chip_part_layout(
            "bluetoothbattery",
            ChipPartLayout::from_parts(&[ChipPart::Value, ChipPart::Icon], &[]),
        );
        let tooltip = runtime.build_hover_tooltip("bluetoothbattery", None, &settings);
        let details = runtime
            .detail_tooltip("bluetoothbattery", &settings, true)
            .to_owned();
        for name in ["Desk Mouse", "Desk Keyboard"] {
            assert_eq!(tooltip.matches(name).count(), 1, "{tooltip}");
            assert_eq!(details.matches(name).count(), 1, "{details}");
        }
    }

    #[test]
    fn bluetooth_chip_marks_retained_failed_scan_values_as_stale() {
        let runtime = WidgetRuntime::default();
        {
            let mut cache = runtime.bt_battery.lock().unwrap();
            let mut device = BluetoothBatteryDevice::new(
                "bt:AABBCCDDEEFF".to_owned(),
                "Headphones".to_owned(),
                42,
                BluetoothDeviceKind::Headphones,
            );
            device.connected = false;
            device.stale = true;
            cache.devices.push(device);
        }

        let WidgetChipSpec::Bluetooth { devices, .. } =
            runtime.chip_spec("bluetoothbattery", &DockSettings::default(), true)
        else {
            panic!("expected Bluetooth chip");
        };
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].kind, BluetoothDeviceKind::Headphones);
        assert_eq!(devices[0].percent, 42);
        assert_eq!(
            devices[0].state,
            opentaskbar_ui::chip_spec::WirelessChipState::Sleeping
        );
        assert!(!devices[0].classic_low);
    }

    #[test]
    fn media_seek_bar_hit_covers_only_the_timeline_row() {
        let (w, h) = (244.0, 46.0);
        let row = media_timeline_row_layout(w, h, 20.0, 20.0);
        let y = (row.text_top + row.text_bottom) * 0.5;
        let bar = media_chip_seek_bar(w, h, "0:17", "3:33", w * 0.5, y).expect("row hit");
        // Ratio grows left to right and snaps to the ends over the time labels.
        assert!(
            bar.ratio_at(bar.left + bar.width * 0.25) < bar.ratio_at(bar.left + bar.width * 0.75)
        );
        assert_eq!(bar.ratio_at(row.elapsed_left), 0.0);
        assert_eq!(bar.ratio_at(row.duration_right), 1.0);
        // The title/transport band above the row and points past the edges do not seek.
        assert!(media_chip_seek_bar(w, h, "0:17", "3:33", w * 0.5, 4.0).is_none());
        assert!(media_chip_seek_bar(w, h, "0:17", "3:33", 2.0, y).is_none());
    }

    #[test]
    fn clock_chip_spec_second_hand_is_opt_in_and_analog_only() {
        use opentaskbar_core::settings::{ClockAppearance, WidgetInsight};

        // Default: setting is off, so `second` is None even on AnalogDial.
        let mut settings = DockSettings {
            clock_appearance: ClockAppearance::AnalogDial,
            ..DockSettings::default()
        };
        let WidgetChipSpec::Clock { second, font, .. } = clock_chip_spec(&settings) else {
            panic!("expected Clock chip");
        };
        assert_eq!(second, None);
        assert_eq!(font, None);

        // Enabled on non-analog appearance: still None.
        settings.set_insight_enabled(WidgetInsight::ClockSecondHand, true);
        settings.clock_appearance = ClockAppearance::Original;
        let WidgetChipSpec::Clock { second, .. } = clock_chip_spec(&settings) else {
            panic!("expected Clock chip");
        };
        assert_eq!(second, None);

        // Enabled on AnalogDial: Some(0..=59), and clock_font_family propagates.
        settings.clock_appearance = ClockAppearance::AnalogDial;
        settings.set_clock_font_family(Some("Consolas".to_owned()));
        let WidgetChipSpec::Clock { second, font, .. } = clock_chip_spec(&settings) else {
            panic!("expected Clock chip");
        };
        assert!(second.is_some_and(|s| s < 60));
        assert_eq!(font.as_deref(), Some("Consolas"));
    }
}
