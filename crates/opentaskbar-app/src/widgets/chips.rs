// Legacy paths assume invariants established by the caller; migration tracked separately.
#![allow(clippy::unwrap_used)]
// Legacy lint debt in this module; new code must satisfy the workspace lints.
#![allow(
    clippy::duration_suboptimal_units,
    clippy::implicit_clone,
    clippy::redundant_closure_for_method_calls,
    clippy::single_match_else
)]
use crate::dock::dynamic_island::SkyTime;
use crate::widgets::*;

pub(crate) const STOPWATCH_MIN_WIDTH_DIPS: f32 = 110.0;
pub(crate) const STOPWATCH_TEXT_LEFT_DIPS: f32 = 28.0;
pub(crate) const STOPWATCH_TEXT_GAP_DIPS: f32 = 2.0;
pub(crate) const TIMED_CHIP_BUTTON_MAX_DIPS: f32 = 25.0;
pub(crate) const TIMED_CHIP_BUTTON_INSET_DIPS: f32 = 7.0;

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
pub fn media_chip_seek_bar(
    width_dips: f32,
    height_dips: f32,
    elapsed_text: &str,
    duration_text: &str,
    rel_x: f32,
    rel_y: f32,
) -> Option<MediaSeekBar> {
    let font = design::fonts::scaled_size(9.0);
    let row = media_timeline_row_layout(
        width_dips,
        height_dips,
        crate::ui::menu::estimate_text_width_dips(elapsed_text, font),
        crate::ui::menu::estimate_text_width_dips(duration_text, font),
    );
    // The row starts at the text band; the transport buttons sit above it, so
    // no upward slop may intercept their lower edge as a seek.
    let in_row = rel_y >= row.text_top && (row.elapsed_left..=row.duration_right).contains(&rel_x);
    (in_row && row.bar_width > 4.0).then_some(MediaSeekBar {
        left: row.bar_left,
        width: row.bar_width,
    })
}

/// Visual rendering hints shared between `WidgetRuntime::chip_spec` and `dock/dcomp.rs`
/// so enhanced chip visuals (Media art/progress/playing, Focus ring/phase, Countdown bar,
/// Storage drive bars, Clock Below layout, OpenRouter credit bar) stay in sync with cache keys
/// without breaking the public `WidgetChipSpec` enum layout consumed by `ui/settings.rs`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MediaChipHint {
    pub playing: bool,
    pub progress: f32,
    pub cover_path: Option<String>,
    pub cover_pixels: Option<Arc<(u32, u32, Vec<u8>)>>,
    pub artwork_revision: u64,
    pub timeline_status: telemetry::TimelineStatus,
    pub has_media: bool,
    /// True when the adaptive ambient gradient backdrop is actively composited behind the chip.
    pub adaptive_backdrop_active: bool,
    /// Accent RGB derived from album artwork when adaptive background is enabled.
    pub ambient_accent: Option<Rgb>,
}

pub static CHIP_FOCUS_IS_BREAK: AtomicBool = AtomicBool::new(false);
pub static CHIP_FOCUS_RATIO_BITS: AtomicU32 = AtomicU32::new(0);
pub static CHIP_COUNTDOWN_RATIO_BITS: AtomicU32 = AtomicU32::new(0);
pub static CHIP_MEDIA_HINT: LazyLock<Mutex<MediaChipHint>> =
    LazyLock::new(|| Mutex::new(MediaChipHint::default()));
pub static CHIP_STORAGE_RATIOS: LazyLock<Mutex<HashMap<String, f32>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn set_chip_focus_hint(is_break: bool, ratio: f32) {
    CHIP_FOCUS_IS_BREAK.store(is_break, Ordering::Relaxed);
    CHIP_FOCUS_RATIO_BITS.store(ratio.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
}

pub fn chip_focus_hint() -> (bool, f32) {
    let is_break = CHIP_FOCUS_IS_BREAK.load(Ordering::Relaxed);
    let ratio = f32::from_bits(CHIP_FOCUS_RATIO_BITS.load(Ordering::Relaxed)).clamp(0.0, 1.0);
    (is_break, ratio)
}

pub fn set_chip_countdown_ratio(ratio: f32) {
    CHIP_COUNTDOWN_RATIO_BITS.store(ratio.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
}

pub fn chip_countdown_ratio() -> f32 {
    f32::from_bits(CHIP_COUNTDOWN_RATIO_BITS.load(Ordering::Relaxed)).clamp(0.0, 1.0)
}

pub fn set_chip_media_hint(hint: MediaChipHint) {
    if let Ok(mut guard) = CHIP_MEDIA_HINT.lock() {
        *guard = hint;
    }
}

pub fn chip_media_hint() -> MediaChipHint {
    CHIP_MEDIA_HINT
        .lock()
        .ok()
        .map(|g| g.clone())
        .unwrap_or_default()
}

pub fn set_chip_storage_ratios(ratios: HashMap<String, f32>) {
    if let Ok(mut guard) = CHIP_STORAGE_RATIOS.lock() {
        *guard = ratios;
    }
}

pub fn chip_storage_ratio(letter: &str) -> Option<f32> {
    CHIP_STORAGE_RATIOS
        .lock()
        .ok()
        .and_then(|g| g.get(letter).copied())
}

/// Formats fixed drives for `WidgetChipSpec::Storage`, separating `StorageCompactMode`
/// (`primary_only`: show only primary drive `C:`) from `WidgetDensityMode::Compact`
/// (`density_compact`: keep all drives up to 3 in a compact `C: 48%  D: 53%` layout without
/// verbose `240 / 465 GB` subtitles).
pub(crate) fn build_storage_chip_drives(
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
    loc::t_fmt(
        "TwitchFollowers",
        &[&telemetry::format_twitch_count(followers)],
    )
}

/// Primary compact label shown on the Twitch dock chip and Dynamic Island headline:
/// - Unconfigured or before the first poll completes: `—`
/// - 1 channel configured: `● <viewers>` when live, `<followers>` when offline & known, else `—`
/// - Multiple channels: `● <live_count>` when any live, else `0`
pub fn twitch_primary_label(
    configured_channels: &[String],
    cache: &telemetry::TwitchCache,
) -> String {
    if configured_channels.is_empty() || cache.channels.is_empty() {
        return "—".to_owned();
    }
    if configured_channels.len() == 1 {
        return match twitch_single_channel(configured_channels, cache) {
            Some(channel) if channel.is_live => {
                format!("● {}", telemetry::format_twitch_count(channel.viewers))
            }
            Some(channel) => channel
                .followers
                .map_or_else(|| "—".to_owned(), telemetry::format_twitch_count),
            None => "—".to_owned(),
        };
    }
    let live_count = cache.live_count();
    if live_count > 0 {
        format!("● {live_count}")
    } else {
        "0".to_owned()
    }
}

impl WidgetRuntime {
    fn crypto_chip(&self, settings: &DockSettings, daily: bool) -> WidgetChipSpec {
        let mut display = crypto_display_from_shared(&self.crypto, settings);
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
        let icon = crate::design::brand_paths::crypto_brand_path(&display.symbol)
            .or_else(|| crate::design::icons::lucide("IconZap"))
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
            status: loc::t(display.status_key),
        }
    }

    /// Builds the exact reference 1-to-1 `WidgetChipSpec` rendered onto the dock pill.
    /// Dynamic Island compact (minimized) pill spec: uses clean monochrome vector
    /// marks and pure tabular data for Developer & Analytics widgets, and delegates
    /// all other widgets to [`Self::chip_spec`].
    pub fn island_chip_spec(
        &self,
        id: &str,
        settings: &DockSettings,
        is_dark: bool,
    ) -> WidgetChipSpec {
        if let Some(widget) = telemetry::DeveloperWidget::from_id(id) {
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
                Some(count) => telemetry::format_compact_count(count),
                None if snap.loading => "…".to_owned(),
                None => "—".to_owned(),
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
                secondary_positive: false,
                primary_mono: false,
                progress: None,
                heatmap_strip: None,
            };
        }
        match canonical {
            "gitstatus" => {
                let display = git_status_display_from_shared(&self.git_status);
                let primary = display
                    .branch
                    .clone()
                    .or_else(|| display.repository_name.clone())
                    .unwrap_or_else(|| loc::t("WidgetGitStatus"));
                let secondary = display.changed_files.map(|changed| {
                    if changed == 0 {
                        loc::t("GitStatusClean")
                    } else {
                        loc::t_fmt("GitStatusChangedFiles", &[&changed.to_string()])
                    }
                });
                WidgetChipSpec::IslandDevPill {
                    icon: IslandDevIcon::GitBranch,
                    primary,
                    secondary,
                    secondary_positive: false,
                    primary_mono: true,
                    progress: None,
                    heatmap_strip: None,
                }
            }
            "githubactivity" => {
                let display = github_activity_display_from_shared(&self.github_activity);
                let primary = display
                    .open_pull_requests
                    .map(|count| format::compact_count(u64::from(count)))
                    .or_else(|| {
                        display
                            .repository
                            .as_deref()
                            .and_then(|repo| repo.rsplit('/').next())
                            .map(str::to_owned)
                    })
                    .unwrap_or_else(|| "—".to_owned());
                WidgetChipSpec::IslandDevPill {
                    icon: IslandDevIcon::PullRequest,
                    primary,
                    secondary: None,
                    secondary_positive: false,
                    primary_mono: false,
                    progress: None,
                    heatmap_strip: None,
                }
            }
            "crypto" => self.crypto_chip(settings, true),
            "markets" => self.chip_spec("stockmarket", settings, is_dark),
            _ => self.chip_spec(id, settings, is_dark),
        }
    }

    pub fn chip_spec(&self, id: &str, settings: &DockSettings, is_dark: bool) -> WidgetChipSpec {
        let pal = design::active_palette(is_dark);
        if id.eq_ignore_ascii_case("calendar") {
            return super::calendar::chip(settings);
        }
        if let Some(widget) = telemetry::DeveloperWidget::from_id(id) {
            return super::developer::chip(widget, settings, is_dark);
        }
        if let Some(widget) = telemetry::FinanceWidget::from_id(id) {
            return super::finance::chip(widget, settings, is_dark);
        }
        if custom_widgets::is_custom(id) {
            let pal = design::active_palette(is_dark);
            let details = custom_widgets::details(id);
            let fallback_icon =
                custom_widgets::icon_for(&custom_widgets::CustomChip::default(), id, settings);
            if !custom_widgets::is_approved(id, settings) {
                return WidgetChipSpec::Custom {
                    label: loc::t("WidgetApprovalRequired"),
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
                            .unwrap_or_else(|| loc::t("AiUsageStatusLoading")),
                        value: if error.is_some() { "—" } else { "…" }.to_owned(),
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
                Some(count) => telemetry::format_compact_count(count),
                None if snap.loading => "…".to_owned(),
                None => "—".to_owned(),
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
            let pal = design::active_palette(is_dark);
            let snap = self
                .ai_usage
                .lock()
                .ok()
                .and_then(|g| g.providers.get(ai.id).cloned())
                .unwrap_or_default();
            let ring = resolved_ai_usage_ring(settings, ai.id);
            let ordered = order_ai_windows(&snap.windows, ring);
            let bar_accent = |used: f32| -> Rgb {
                design::level_color(&pal, design::remaining_quota_ratio(used))
            };
            return match ai.id {
                "aiusage_claude" | "aiusage_codex" | "aiusage_ollama"
                    if ai.id != "aiusage_ollama" || !snap.windows.is_empty() =>
                {
                    let s_win = snap.windows.iter().find(|w| w.label == "5h");
                    let w_win = snap.windows.iter().find(|w| w.label == "7d");
                    let s_used = s_win.map(|w| w.used);
                    let w_used = w_win.map(|w| w.used);
                    let now_secs = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |since| since.as_secs());
                    let reset = |win: Option<&telemetry::AiWindowData>| {
                        win.map_or_else(|| "—".to_owned(), |w| w.live_reset_text(now_secs))
                    };
                    let s_row = (
                        loc::t("AiUsageSessionShort"),
                        s_used,
                        s_used.map_or(pal.text_secondary, bar_accent),
                        reset(s_win),
                    );
                    let w_row = (
                        loc::t("AiUsageWeeklyShort"),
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
                            win.map_or_else(|| default_lbl.to_owned(), |w| w.label.clone()),
                            used,
                            used.map_or(pal.text_secondary, bar_accent),
                            win.map_or_else(|| "—".to_owned(), |w| w.reset_text.clone()),
                        )],
                        session_row: 0,
                        percent: telemetry::AiPercentMode::Off,
                    }
                }
                "aiusage_opencode" => {
                    let order_labels = match ring {
                        AiUsageRing::Weekly => ["7d", "30d", "1h"],
                        AiUsageRing::Session | AiUsageRing::Highest | AiUsageRing::Unknown => {
                            ["1h", "7d", "30d"]
                        }
                    };
                    let mut cols: Vec<(String, String, Option<f32>, Rgb, String)> = order_labels
                        .into_iter()
                        .map(|lbl| {
                            if let Some(w) = snap.windows.iter().find(|w| w.label == lbl) {
                                let col = bar_accent(w.used);
                                (
                                    lbl.to_owned(),
                                    format_percent(
                                        (design::remaining_quota_ratio(w.used) * 100.0).round()
                                            as u32,
                                    ),
                                    Some(w.used),
                                    col,
                                    w.reset_text.clone(),
                                )
                            } else {
                                (
                                    lbl.to_owned(),
                                    "—".to_owned(),
                                    None,
                                    pal.text_secondary,
                                    "—".to_owned(),
                                )
                            }
                        })
                        .collect();
                    if ring == AiUsageRing::Highest {
                        cols.sort_by(|a, b| match (a.2, b.2) {
                            (Some(a), Some(b)) => b.total_cmp(&a),
                            (Some(_), None) => std::cmp::Ordering::Less,
                            (None, Some(_)) => std::cmp::Ordering::Greater,
                            (None, None) => std::cmp::Ordering::Equal,
                        });
                    }
                    WidgetChipSpec::AiOpenCode { columns: cols }
                }
                "aiusage_copilot" => {
                    let brand = ai_provider_color_for_theme("aiusage_copilot", is_dark);
                    if let Some(w) = ordered.first() {
                        let col = bar_accent(w.used);
                        WidgetChipSpec::AiCopilot {
                            value_text: format_percent(
                                (design::remaining_quota_ratio(w.used) * 100.0).round() as u32,
                            ),
                            meta_text: w.reset_text.clone(),
                            used: Some(w.used),
                            bar_color: col,
                        }
                    } else {
                        WidgetChipSpec::AiCopilot {
                            value_text: "—".to_owned(),
                            meta_text: if snap.has_cred {
                                loc::t("SystemDataUnavailable")
                            } else {
                                loc::t("AiUsageStatusSignIn")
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
                        value_text: snap.balance_text.unwrap_or_else(|| "—".to_owned()),
                    }
                }
                _ => WidgetChipSpec::AiDual {
                    provider_id: ai.id,
                    brand_color: Some(ai_provider_color_for_theme(ai.id, is_dark)),
                    rows: vec![("5h".to_owned(), None, pal.text_secondary, "—".to_owned())],
                    session_row: 0,
                    percent: telemetry::AiPercentMode::Off,
                },
            };
        }

        match id {
            "worldclock" => {
                let city = self.worldclock_active_city(settings);
                let now = telemetry::live_city_time(city);
                WidgetChipSpec::WorldClock {
                    code: now.city.code.to_owned(),
                    city: now.city.name.to_owned(),
                    time: now.formatted_time(settings.clock_24_hour),
                    utc_offset: now.utc_offset_label(),
                    is_night: now.is_night,
                    hour_bucket: now.hour,
                }
            }
            "clock" => clock_chip_spec(settings),
            "weather" => {
                let snap = self
                    .weather
                    .lock()
                    .ok()
                    .map(|g| g.clone())
                    .unwrap_or_default();
                let available = !snap.temp_c.is_empty();
                let (formatted_temp, _, formatted_range) = weather_display(&snap, settings);
                let place = if snap.city.is_empty() {
                    settings.weather_city.clone()
                } else {
                    snap.city
                };
                let condition = if available {
                    snap.condition
                } else if snap.loading {
                    loc::t("WeatherLoading").to_owned()
                } else {
                    loc::t("WeatherUnavailable").to_owned()
                };
                let icon_color = weather_icon_color(snap.kind, is_dark);
                WidgetChipSpec::Weather {
                    sky_time: if available {
                        SkyTime::from_minutes(telemetry::local_minutes_of_day())
                    } else {
                        SkyTime::default()
                    },
                    available,
                    icon_only: weather_icon_only(settings),
                    icon_color,
                    kind: snap.kind,
                    temp: formatted_temp,
                    place,
                    condition,
                    today_range: (!formatted_range.is_empty()).then_some(formatted_range),
                }
            }
            "currency" => {
                let display = currency_display_from_shared(&self.currency, settings);
                WidgetChipSpec::Currency {
                    pair: display.pair,
                    rate: display.rate,
                    change: display.change,
                    change_positive: display.change_positive,
                    stale: display.stale,
                    status: loc::t(display.status_key),
                }
            }
            "crypto" => self.crypto_chip(settings, false),
            "stockmarket" => {
                let display = stock_market_display_from_shared(&self.stock_market, settings);
                let icon = crate::design::brand_paths::stock_brand_path(&display.symbol)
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
                    status: loc::t(display.status_key),
                }
            }
            "gitstatus" => {
                let display = git_status_display_from_shared(&self.git_status);
                let (top, bottom) = git_status_chip_text(&display, settings);
                WidgetChipSpec::Simple {
                    icon: crate::design::icons::lucide("IconTerminal")
                        .map_or(WidgetIcon::Glyph(0xE756), |path| {
                            WidgetIcon::PathData(path.to_owned())
                        }),
                    icon_color: pal.widget_accent,
                    top,
                    bottom,
                }
            }
            "githubactivity" => {
                let display = github_activity_display_from_shared(&self.github_activity);
                let (top, bottom) = github_activity_chip_text(&display);
                WidgetChipSpec::Simple {
                    icon: crate::design::icons::lucide("IconGitHub")
                        .map_or(WidgetIcon::Glyph(0xE77B), |path| {
                            WidgetIcon::PathData(path.to_owned())
                        }),
                    icon_color: pal.widget_accent,
                    top,
                    bottom,
                }
            }
            "email" => {
                let display = email_activity_display_from_shared(&self.email_activity);
                let account = email::email_account_for_page(&display, raw_id);
                let signed_out = email::email_page_needs_auth(&display, account);
                let provider = account.map_or(
                    telemetry::EmailProvider::Generic,
                    telemetry::EmailAccountSnapshot::provider,
                );
                let address = account.map(|acct| acct.address.clone()).unwrap_or_default();
                let unread_count =
                    account.and_then(|acct| acct.unread_count.filter(|_| !acct.stale));
                WidgetChipSpec::Email {
                    provider,
                    address,
                    unread_count,
                    signed_out,
                    sign_in_label: loc::t("EmailSignInRequired"),
                    settings_label: loc::t("EmailGoToSettingsShort"),
                }
            }
            "dayprogress" => {
                let (day, _, _, left) = day_progress_metrics();
                let left_suffix = loc::t_fmt("WidgetDurationHour", &[&left.to_string()]);
                WidgetChipSpec::DayProgress {
                    ratio: day,
                    percent: day_progress_percent_text(day),
                    unit: format!("{} · {left_suffix}", loc::t("DayProgressUnit")),
                }
            }
            "prayer" => {
                let configured = settings.prayer_location().is_some();
                let moment = self.prayer_moment(settings);
                let cache = self.prayer_cache(settings);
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
                                settings.prayer_city.clone()
                            } else {
                                c.city.clone()
                            },
                        )
                    }
                    _ => (
                        String::new(),
                        String::new(),
                        None,
                        settings.prayer_city.clone(),
                    ),
                };
                let available = moment.is_some();
                let status = if !configured {
                    Some(loc::t("PrayerChooseCity").to_owned())
                } else if !available && self.prayer_fetching() {
                    Some(loc::t("PrayerStatusFetching").to_owned())
                } else if !available {
                    let key = self
                        .prayer_error_status_key()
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
            "markets" => {
                let symbol = self.active_market_symbol(settings);
                let snap = self.markets_snapshot();
                if let Some(quote) = snap.quote(symbol) {
                    WidgetChipSpec::Markets {
                        available: true,
                        trend: quote.trend(),
                        symbol: symbol.display_ticker().to_owned(),
                        price: quote.compact_price(),
                        delta: quote.signed_delta(),
                        status: None,
                    }
                } else {
                    let status = match snap.status {
                        telemetry::MarketsStatus::RateLimited => loc::t("MarketsRateLimited"),
                        telemetry::MarketsStatus::Error => loc::t("MarketsUnavailable"),
                        _ => loc::t("MarketsLoading"),
                    };
                    WidgetChipSpec::Markets {
                        available: false,
                        trend: telemetry::MarketTrend::Flat,
                        symbol: symbol.display_ticker().to_owned(),
                        price: String::new(),
                        delta: String::new(),
                        status: Some(status),
                    }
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
                let pal = design::active_palette(is_dark);
                let show_cpu = settings.stats_meters & 1 != 0;
                let show_ram = settings.stats_meters & 2 != 0;
                let show_gpu = settings.stats_meters & 16 != 0;
                let show_gpu_temp = settings.stats_meters & 32 != 0;
                let gpu_ready = gpu_metrics_visible(self.gpu_samples, self.gpu_misses);
                let mut columns = Vec::with_capacity(4);
                if show_cpu {
                    columns.push(SystemStatColumn {
                        label: loc::t("StatsCpuShort"),
                        value_text: format_percent(self.cpu_pct),
                        ratio: (self.cpu_pct as f32 / 100.0).clamp(0.0, 1.0),
                        bar_color: threshold_color(&pal, self.cpu_pct, pal.widget_blue),
                        warm_text: self.cpu_pct >= 85,
                    });
                }
                if show_ram {
                    columns.push(SystemStatColumn {
                        label: loc::t("StatsRamShort"),
                        value_text: format_percent(self.ram_pct),
                        ratio: (self.ram_pct as f32 / 100.0).clamp(0.0, 1.0),
                        bar_color: threshold_color(&pal, self.ram_pct, pal.widget_accent),
                        warm_text: self.ram_pct >= 85,
                    });
                }
                if show_gpu && gpu_ready {
                    columns.push(SystemStatColumn {
                        label: loc::t("StatsGpuShort"),
                        value_text: format_percent(self.gpu_pct),
                        ratio: (self.gpu_pct as f32 / 100.0).clamp(0.0, 1.0),
                        bar_color: threshold_color(&pal, self.gpu_pct, pal.success),
                        warm_text: self.gpu_pct >= 85,
                    });
                }
                if show_gpu_temp && let Some(c) = self.gpu_temp_c {
                    let unit = weather_unit(settings);
                    let unit_lbl = match unit {
                        opentaskbar_core::settings::TemperatureUnit::Celsius
                        | opentaskbar_core::settings::TemperatureUnit::Unknown => {
                            loc::t("GpuCelsius")
                        }
                        opentaskbar_core::settings::TemperatureUnit::Fahrenheit => {
                            loc::t("GpuFahrenheit")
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
                WidgetChipSpec::SystemStats { columns }
            }
            "netspeed" => {
                let down = if self.speedtest.state() == SpeedTestState::Downloading {
                    self.net.rx_bps.map_or_else(
                        || loc::t("SystemDataUnavailable"),
                        speedtest::format_throughput,
                    )
                } else {
                    network_speed_text(self.net.rx_bps)
                };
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
                WidgetChipSpec::NetSpeed {
                    down,
                    up: network_speed_text(self.net.tx_bps),
                    down_history,
                    up_history,
                    compact: netspeed_compact(settings),
                }
            }
            "battery" => {
                let b = sample_battery();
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
                let ignored = setting_string_list(settings, "IgnoredWirelessDevices");
                let kind_overrides = telemetry::parse_bluetooth_kind_overrides(
                    setting_value(settings, "WirelessBatteryKindOverrides").as_ref(),
                );
                let low_threshold = setting_i64(
                    settings,
                    "WirelessBatteryLowThreshold",
                    i64::from(settings.wireless_battery_low_threshold.max(0)),
                )
                .max(0) as u32;
                let devices: Vec<(telemetry::BluetoothDeviceKind, u32, bool, bool)> = self
                    .bt_battery
                    .lock()
                    .ok()
                    .map(|g| {
                        g.devices
                            .iter()
                            .filter(|d| !bt_is_ignored(&ignored, d))
                            .take(BLUETOOTH_MAX_TILES)
                            .map(|d| {
                                // A retained last-known level never shows the live low-battery
                                // or charging accent.
                                let live = d.is_live();
                                let kind =
                                    telemetry::resolve_bluetooth_device_kind(d, &kind_overrides);
                                (
                                    kind,
                                    d.percent,
                                    live && low_threshold > 0 && d.percent <= low_threshold,
                                    live && d.charging,
                                )
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                WidgetChipSpec::Bluetooth { devices }
            }
            "storage" => {
                let primary_only = setting_bool(settings, "StorageCompactMode", false);
                let density_compact =
                    opentaskbar_core::settings::resolve_widget_density(settings, "storage")
                        == WidgetDensityMode::Compact;
                let (drives, ratios) = build_storage_chip_drives(
                    self.poll_snapshot.fixed_drives(),
                    primary_only,
                    density_compact,
                );
                set_chip_storage_ratios(ratios);
                WidgetChipSpec::Storage { drives }
            }
            "media" => {
                let snap = self.media_snapshot();
                let has_media = !snap.title.is_empty();
                let dur_f64 = snap.effective_duration_secs_f64();
                let pos_f64 = snap.effective_position_secs_f64();
                let timeline_ready = snap.timeline_status.is_ready() && dur_f64 > 0.0;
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
                });
                let title = if has_media {
                    snap.title
                } else {
                    loc::t("MediaNothingPlaying")
                };
                let (position_text, duration_text) = if timeline_ready {
                    let dur_u64 = dur_f64.round().max(0.0) as u64;
                    let pos_u64 = (pos_f64.floor().max(0.0) as u64).min(dur_u64);
                    (
                        media_ext::format_clock(pos_u64),
                        media_ext::format_clock(dur_u64),
                    )
                } else if has_media && snap.timeline_status.is_live() {
                    (loc::t("MediaLive"), String::new())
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
            "privacy" => {
                let snap = &self.privacy;
                let (primary_label, secondary_label) = match snap.mood {
                    telemetry::PrivacyMood::Muted => (
                        loc::t("PrivacyGuardStatusMuted"),
                        loc::t("PrivacyGuardChipSafe"),
                    ),
                    telemetry::PrivacyMood::LiveActive => {
                        let count = snap.active_count().max(1);
                        let primary = if snap.cam_active_count > 0 && snap.mic_active_count == 0 {
                            loc::t("PrivacyGuardChipCamLive")
                        } else {
                            loc::t("PrivacyGuardChipOnAir")
                        };
                        let secondary = if count == 1 {
                            snap.active_apps.first().map_or_else(
                                || loc::t_fmt("PrivacyGuardAppsCount", &[&count.to_string()]),
                                |app| app.name.clone(),
                            )
                        } else {
                            loc::t_fmt("PrivacyGuardAppsCount", &[&count.to_string()])
                        };
                        (primary, secondary)
                    }
                    telemetry::PrivacyMood::ReadyStandby => {
                        if !snap.mic_present {
                            (
                                loc::t("PrivacyGuardNoMic"),
                                loc::t("PrivacyGuardChipCamOff"),
                            )
                        } else {
                            (
                                loc::t("PrivacyGuardChipReady"),
                                loc::t("PrivacyGuardStatusIdle"),
                            )
                        }
                    }
                };
                WidgetChipSpec::Privacy {
                    mood: snap.mood,
                    mic_present: snap.mic_present,
                    mic_muted: snap.mic_muted,
                    mic_volume: snap.mic_volume,
                    mic_active_count: snap.mic_active_count,
                    cam_active_count: snap.cam_active_count,
                    primary_label,
                    secondary_label,
                }
            }
            "quicksettings" => {
                // reference QuickSettingsWidget.xaml: Wi-Fi, Bluetooth, Night Light — real radio states.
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
                }
            }
            "quicknotes" => {
                let summary = self.local_widget_store.lock().map_or_else(
                    |_| ("!".to_owned(), loc::t("LocalWidgetDataError"), true),
                    |store| {
                        local_widgets::local_widget_chip_text(
                            &store,
                            id,
                            setting_bool(settings, "QuickNotesShowTitle", true),
                        )
                    },
                );
                WidgetChipSpec::Simple {
                    icon: WidgetIcon::Glyph(0xE70B),
                    icon_color: if summary.2 {
                        pal.danger
                    } else {
                        pal.widget_accent
                    },
                    top: summary.0,
                    bottom: summary.1,
                }
            }
            "todo" => {
                let (active_task, remaining_count) = self.local_widget_store.lock().map_or_else(
                    |_| (loc::t("LocalWidgetDataError"), 0usize),
                    |store| {
                        let tasks = store
                            .data()
                            .map(local_widgets::ordered_tasks)
                            .unwrap_or_default();
                        let remaining: Vec<_> =
                            tasks.iter().filter(|task| !task.completed).collect();
                        let title = remaining
                            .first()
                            .map(|task| task.title.clone())
                            .or_else(|| tasks.first().map(|task| task.title.clone()))
                            .unwrap_or_else(|| loc::t("TodoAllClear"));
                        (title, remaining.len())
                    },
                );
                let remaining_label = if remaining_count == 0 {
                    loc::t("TodoAllClear")
                } else {
                    loc::t_fmt("TodoRemainingCount", &[&remaining_count.to_string()])
                };
                WidgetChipSpec::Todo {
                    active_task,
                    remaining_label,
                    has_remaining: remaining_count > 0,
                }
            }
            "filedrop" => {
                let (count_label, types_summary) = self.local_widget_store.lock().map_or_else(
                    |_| (loc::t("LocalWidgetDataError"), String::new()),
                    |store| {
                        let entries = store
                            .data()
                            .map(local_widgets::ordered_file_drop_entries)
                            .unwrap_or_default();
                        let count = entries.len();
                        let count_label = if count == 0 {
                            loc::t("FileDropEmpty")
                        } else if count == 1 {
                            loc::t_fmt("FileDropCountOne", &[&count.to_string()])
                        } else {
                            loc::t_fmt("FileDropCountMany", &[&count.to_string()])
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
                let summary = self.local_widget_store.lock().map_or_else(
                    |_| ("!".to_owned(), loc::t("LocalWidgetDataError"), true),
                    |store| {
                        local_widgets::clipboard_history_chip_text(
                            &store,
                            settings.clipboard_history_enabled(),
                        )
                    },
                );
                WidgetChipSpec::Simple {
                    icon: WidgetIcon::Glyph(0xE8C8),
                    icon_color: if summary.2 {
                        pal.danger
                    } else {
                        pal.widget_accent
                    },
                    top: summary.0,
                    bottom: summary.1,
                }
            }
            "keyboard" => {
                let code = self.current_keyboard_code();
                let display_name = self
                    .keyboard_layouts_cache
                    .as_ref()
                    .and_then(|cache| {
                        cache
                            .layouts
                            .iter()
                            .find(|(_, c, _)| c == &code)
                            .map(|(_, _, d)| d.clone())
                    })
                    .unwrap_or_else(|| {
                        telemetry::installed_keyboard_layouts()
                            .into_iter()
                            .find(|(_, c, _)| c == &code)
                            .map_or_else(|| code.clone(), |(_, _, d)| d)
                    });
                WidgetChipSpec::Keyboard { code, display_name }
            }
            "awake" => {
                let snapshot = self.awake.snapshot(settings, Instant::now());
                WidgetChipSpec::Awake {
                    mood: snapshot.mood,
                    label: loc::t("AwakeChipLabel"),
                    remaining: awake::remaining_label(&snapshot),
                    keep_display: snapshot.keep_display,
                }
            }
            "twitch" => {
                let configured_channels = twitch_channels(settings);
                let configured = !configured_channels.is_empty();
                let (live_count, label, live) = if !configured {
                    (0, "—".to_owned(), None)
                } else {
                    let cache = self
                        .twitch
                        .lock()
                        .map(|guard| guard.clone())
                        .unwrap_or_default();
                    let live_count = cache.live_count();
                    let label = twitch_primary_label(&configured_channels, &cache);
                    let detail = twitch_live_detail(&configured_channels, &cache, unix_now());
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
                    self.kick.lock().map_or((0, 0, None, None), |cache| {
                        let primary = cache.primary_channel();
                        let detail = kick_live_detail(&channels, &cache, unix_now());
                        (
                            cache.live_count(),
                            primary.map_or(0, |ch| ch.viewers),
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
            "screenshot" => WidgetChipSpec::Screenshot {
                region_label: loc::t("ScreenshotModeRegion"),
                window_label: loc::t("ScreenshotModeWindow"),
                fullscreen_label: loc::t("ScreenshotModeFullscreen"),
            },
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
                let playback = if configured && snap.data.is_some() {
                    let detail = youtube_live_detail(
                        configured,
                        &settings.youtube_channel_id,
                        &snap,
                        &self.media_snapshot(),
                    );
                    video_playback_pill(&detail)
                } else {
                    None
                };
                let (label, value_text) = if let Some(stats) = snap.data {
                    let count = if stats.hidden_subscriber_count {
                        "—".to_owned()
                    } else {
                        telemetry::format_social_compact_count(stats.subscriber_count)
                    };
                    (stats.title, count)
                } else {
                    (loc::t("WidgetSocialYouTube"), "—".to_owned())
                };
                WidgetChipSpec::Social {
                    widget_id: telemetry::SOCIAL_YOUTUBE_ID,
                    brand_color: ai_provider_color_for_theme(telemetry::SOCIAL_YOUTUBE_ID, is_dark),
                    label,
                    value_text,
                    configured,
                    playback,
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
                let configured = !handle.is_empty();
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
                            || "—".to_owned(),
                            |c| telemetry::format_social_compact_count_for_locale(c, lang),
                        )
                    });
                    (primary, secondary)
                } else {
                    (
                        "—".to_owned(),
                        platform.has_following().then(|| "—".to_owned()),
                    )
                };
                WidgetChipSpec::SocialFollowers {
                    widget_id: platform.widget_id(),
                    platform,
                    brand_color: ai_provider_color_for_theme(platform.widget_id(), is_dark),
                    handle,
                    primary_count,
                    primary_label: loc::t(platform.primary_label_key()),
                    secondary_count,
                    secondary_label: platform
                        .has_following()
                        .then(|| loc::t("SocialFollowingShort")),
                    configured,
                }
            }
            "uptime" => {
                // Status icon + healthy ratio + average latency (`3/3 · 42 ms`).
                let snapshot = self
                    .uptime
                    .lock()
                    .map(|g| g.snapshot.clone())
                    .unwrap_or_default();
                let mood = snapshot.mood();
                let glyph = match mood {
                    telemetry::UptimeMood::AllUp => uptime::UPTIME_GLYPH_ALL_UP,
                    telemetry::UptimeMood::Degraded => uptime::UPTIME_GLYPH_DEGRADED,
                    telemetry::UptimeMood::Down => uptime::UPTIME_GLYPH_DOWN,
                    telemetry::UptimeMood::Idle => uptime::UPTIME_GLYPH_IDLE,
                };
                WidgetChipSpec::Simple {
                    icon: widget_icons::resolve_widget_icon(id, settings, WidgetIcon::Glyph(glyph)),
                    icon_color: mood.status_color(is_dark),
                    top: uptime::uptime_chip_ratio(&snapshot),
                    bottom: uptime::uptime_chip_latency(&snapshot),
                }
            }
            "colorpicker" => {
                // Eyedropper glyph tinted to the last picked color + `#HEX` value.
                let colors = self
                    .colorpicker
                    .lock()
                    .map(|g| g.clone())
                    .unwrap_or_default();
                let (top, bottom) = colorpicker::colorpicker_chip_lines(&colors);
                let icon_color = colorpicker::active_color(&colors).map_or(pal.accent, |rgb| {
                    colorpicker::swatch_chip_color(rgb, is_dark)
                });
                WidgetChipSpec::Simple {
                    icon: widget_icons::resolve_widget_icon(
                        id,
                        settings,
                        WidgetIcon::Glyph(colorpicker::EYEDROPPER_GLYPH),
                    ),
                    icon_color,
                    top,
                    bottom,
                }
            }
            "stacks" => WidgetChipSpec::Simple {
                // AppIcon::Folder
                icon: widget_icons::resolve_widget_icon(id, settings, WidgetIcon::Glyph(0xE8B7)),
                icon_color: pal.accent,
                top: loc::t("StacksShort"),
                bottom: loc::t_fmt("FolderCount", &[&settings.stack_folders.len().to_string()]),
            },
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
            "groups" => WidgetChipSpec::Simple {
                // AppIcon::LayoutGrid
                icon: widget_icons::resolve_widget_icon(id, settings, WidgetIcon::Glyph(0xF0E2)),
                icon_color: pal.accent,
                top: loc::t("GroupsShort"),
                bottom: loc::t_fmt("GroupCount", &[&settings.app_groups.len().to_string()]),
            },
            _ => WidgetChipSpec::Keyboard {
                code: id.chars().take(3).collect::<String>().to_uppercase(),
                display_name: String::new(),
            },
        }
    }
    /// Concise reference-style tooltip above each hovered widget.
    /// Per-frame accessor. The expensive path (COM device name, disk queries, file checks)
    /// runs at most twice per second for the same sub-button instead of on every VSync.
    pub fn hover_tooltip(
        &mut self,
        id: &'static str,
        sub: Option<u8>,
        settings: &DockSettings,
    ) -> &str {
        let now = Instant::now();
        let settings_key = tooltip_settings_key(settings);
        let cached = self.tooltip_text.as_ref().is_some_and(|c| {
            c.id == id
                && c.sub == sub
                && c.settings_key == settings_key
                && now.duration_since(c.checked) < Duration::from_millis(500)
        });
        if !cached {
            let text = self.build_hover_tooltip(id, sub, settings);
            self.tooltip_text = Some(TooltipTextCache {
                id,
                sub,
                settings_key,
                text,
                checked: now,
            });
        }
        &self.tooltip_text.as_ref().unwrap().text
    }

    /// Names of the devices the BluetoothBattery chip shows, in tile order.
    pub(crate) fn shown_bluetooth_device_names(&self, settings: &DockSettings) -> Vec<String> {
        let ignored = setting_string_list(settings, "IgnoredWirelessDevices");
        self.bt_battery
            .lock()
            .map(|g| {
                g.devices
                    .iter()
                    .filter(|d| !bt_is_ignored(&ignored, d))
                    .take(BLUETOOTH_MAX_TILES)
                    .map(|d| d.name.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(crate) fn build_hover_tooltip(
        &self,
        id: &str,
        sub: Option<u8>,
        settings: &DockSettings,
    ) -> String {
        if id.eq_ignore_ascii_case("calendar") {
            return super::calendar::tooltip(settings);
        }
        if let Some(widget) = telemetry::DeveloperWidget::from_id(id) {
            return super::developer::tooltip(widget, settings);
        }
        if let Some(analytics) = telemetry::analytics_provider_meta(id) {
            let snap = self
                .analytics
                .lock()
                .ok()
                .map(|cache| cache.snapshot(analytics.id))
                .unwrap_or_default();
            if let Some(count) = snap.primary_count {
                let count_text = telemetry::format_compact_count(count);
                let metric = loc::t(analytics.primary_metric_key);
                if let Some(trend) = snap.trend_pct.and_then(telemetry::format_trend_pct) {
                    return format!("{} · {count_text} {metric} ({trend})", analytics.name);
                }
                return format!("{} · {count_text} {metric}", analytics.name);
            }
            let status = if !telemetry::analytics_has_api_key(analytics.id) {
                loc::t("AnalyticsApiKeyMissing")
            } else if analytics.requires_site_id
                && telemetry::plausible_site_id(settings).is_empty()
            {
                loc::t("AnalyticsSiteMissing")
            } else if snap.loading {
                loc::t("AiUsageStatusLoading")
            } else if let Some(err) = snap.error {
                loc::t(err.status_key())
            } else {
                loc::t("AnalyticsStatusUnavailable")
            };
            return format!("{} · {status}", analytics.name);
        }
        if let Some(widget) = telemetry::FinanceWidget::from_id(id) {
            return super::finance::tooltip(widget, settings);
        }
        if let Some(ai) = telemetry::ai_provider_meta(id) {
            let status = if telemetry::ai_provider_detected(ai.id) {
                loc::t("AiUsageAccountConnected")
            } else {
                loc::t("AiUsageStatusSignIn")
            };
            return format!("{} · {status}", ai.name);
        }
        match id {
            "clock" => telemetry::local_clock_info().full_date,
            "worldclock" => {
                let city = self.worldclock_active_city(settings);
                let now = telemetry::live_city_time(city);
                format!(
                    "{} · {} ({}) · {}",
                    now.city.name,
                    now.formatted_time(settings.clock_24_hour),
                    now.utc_offset_label(),
                    now.relative_day.localized()
                )
            }
            "media" => {
                let has_media = !self.media_snapshot().title.is_empty();
                if !has_media {
                    match sub {
                        Some(2 | 3) => loc::t("MediaPlay").to_owned(),
                        _ => loc::t("DynamicIslandShortMedia").to_owned(),
                    }
                } else {
                    match sub {
                        Some(0) => loc::t("MediaPrevious").to_owned(),
                        Some(1) => loc::t("MediaPlayPause").to_owned(),
                        Some(2) => loc::t("MediaNext").to_owned(),
                        _ => loc::t("DynamicIslandShortMedia").to_owned(),
                    }
                }
            }
            // Zones follow `quick_settings_zone`: each radio toggle is followed by its
            // picker chevron, then Night light and the full-flyout chevron.
            "quicksettings" => match sub {
                Some(0) => loc::t_fmt(
                    "RadioWifiStatus",
                    &[&radio_label(self.wifi_on, self.radio_loading)],
                ),
                Some(1) => loc::t("QuickAvailableNetworks"),
                Some(2) => loc::t_fmt(
                    "RadioBluetoothStatus",
                    &[&radio_label(self.bluetooth_on, self.radio_loading)],
                ),
                Some(3) => loc::t("BluetoothDevices"),
                Some(4) => loc::t_fmt(
                    "NightLightStatus",
                    &[&if self.night_light_on {
                        loc::t("QuickOn")
                    } else {
                        loc::t("QuickOff")
                    }],
                ),
                Some(5) => loc::t("QuickSettingsPanel"),
                _ => loc::t("WidgetQuickSettings").to_owned(),
            },
            "screenshot" => match sub {
                Some(0) => loc::t("ScreenshotInstantTitle"),
                Some(1) => loc::t("ScreenshotRecordTitle"),
                Some(2) => loc::t("ScreenshotSnipTitle"),
                _ => loc::t("WidgetScreenshot"),
            },
            "quicknotes" | "todo" | "filedrop" => self.local_widget_store.lock().map_or_else(
                |_| loc::t("LocalWidgetDataError"),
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
                |_| loc::t("LocalWidgetDataError"),
                |store| {
                    let (count, summary, _) = local_widgets::clipboard_history_chip_text(
                        &store,
                        settings.clipboard_history_enabled(),
                    );
                    format!("{summary} · {count}")
                },
            ),
            "audio" => {
                let dev = telemetry::default_audio_device_name(false)
                    .unwrap_or_else(|| loc::t("AudioOutput").to_owned());
                if self.audio_muted {
                    loc::t_fmt("AudioDeviceMuted", &[&dev])
                } else {
                    loc::t_fmt("AudioDeviceVolume", &[&dev, &self.audio_vol.to_string()])
                }
            }
            "brightness" => {
                let snap = self.brightness.snapshot();
                let supported: Vec<&brightness::MonitorBrightness> =
                    snap.monitors.iter().filter(|m| m.is_supported()).collect();
                match supported.as_slice() {
                    [] => loc::t("BrightnessDdcUnavailable"),
                    [only] => format!("{} · {}", only.name, format_percent(u32::from(only.level))),
                    _ => {
                        let primary_pct = Self::brightness_primary_percent(&snap).unwrap_or(0);
                        let base = format!(
                            "{} · {}",
                            loc::t_fmt(
                                "BrightnessDisplayCount",
                                &[&snap.monitors.len().to_string()]
                            ),
                            format_percent(u32::from(primary_pct))
                        );
                        if settings.brightness_unison() {
                            format!("{base} · {}", loc::t("BrightnessLinked"))
                        } else {
                            base
                        }
                    }
                }
            }
            "privacy" => {
                let snap = &self.privacy;
                let state = match snap.mood {
                    telemetry::PrivacyMood::Muted => loc::t("PrivacyGuardHeroMuted"),
                    telemetry::PrivacyMood::LiveActive => loc::t("PrivacyGuardHeroOnAir"),
                    telemetry::PrivacyMood::ReadyStandby if !snap.mic_present => {
                        loc::t("PrivacyGuardNoMic")
                    }
                    telemetry::PrivacyMood::ReadyStandby => loc::t("PrivacyGuardHeroStandby"),
                };
                if snap.active_apps.is_empty() {
                    format!("{} · {state}", loc::t("WidgetPrivacy"))
                } else {
                    let names = snap
                        .active_apps
                        .iter()
                        .take(3)
                        .map(|app| app.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ");
                    format!("{} · {state} · {names}", loc::t("WidgetPrivacy"))
                }
            }
            "weather" => {
                let snap = self
                    .weather
                    .lock()
                    .ok()
                    .map(|g| g.clone())
                    .unwrap_or_default();
                if !snap.temp_c.is_empty() {
                    let (temp, _, _) = weather_display(&snap, settings);
                    format!("{} · {} · {}", snap.city, temp, snap.condition)
                } else {
                    loc::t_fmt("WeatherTooltip", &[&settings.weather_city])
                }
            }
            "currency" => {
                let display = currency_display_from_shared(&self.currency, settings);
                let freshness = if display.stale {
                    format!(" · {}", loc::t(display.status_key))
                } else {
                    String::new()
                };
                match (display.rate, display.change) {
                    (Some(rate), Some(change)) => {
                        format!("{} · {rate} · {change}{freshness}", display.pair)
                    }
                    (Some(rate), None) => format!("{} · {rate}{freshness}", display.pair),
                    (None, _) => format!("{} · {}", display.pair, loc::t(display.status_key)),
                }
            }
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
                let (top, bottom) = github_activity_chip_text(&display);
                format!("{top} · {bottom}")
            }
            "email" => {
                let display = email_activity_display_from_shared(&self.email_activity);
                let (top, bottom) = email_chip_text(&display);
                format!("{top} · {bottom}")
            }
            "stats" => {
                let history = self.stats.cpu_history.as_vec();
                let avg = if history.is_empty() {
                    0.0
                } else {
                    history.iter().sum::<f32>() / history.len() as f32
                };
                let gpu = if gpu_metrics_visible(self.gpu_samples, self.gpu_misses) {
                    match self.gpu_temp_c {
                        Some(t) => loc::t_fmt(
                            "StatsGpuTooltipWithTemp",
                            &[&self.gpu_pct.to_string(), &t.to_string()],
                        ),
                        None => loc::t_fmt("StatsGpuTooltip", &[&self.gpu_pct.to_string()]),
                    }
                } else {
                    String::new()
                };
                loc::t_fmt(
                    "StatsTooltip",
                    &[
                        &self.cpu_pct.to_string(),
                        &format!("{avg:.0}"),
                        &self.ram_pct.to_string(),
                        &gpu,
                        &loc::t("StatsUptime"),
                        &self.stats_uptime,
                    ],
                )
            }
            "dayprogress" => {
                let (day, _, _, left) = day_progress_metrics();
                loc::t_fmt(
                    "WidgetDayProgressTooltip",
                    &[&format!("{:.0}", day * 100.0), &left.to_string()],
                )
            }
            "stopwatch" => {
                if sub == Some(1) {
                    if self.stopwatch_running {
                        loc::t("TimedWidgetPause")
                    } else {
                        loc::t("TimedWidgetStart")
                    }
                    .to_owned()
                } else {
                    format!(
                        "{} · {}",
                        loc::t("WidgetStopwatch"),
                        format_mm_secs(self.stopwatch_secs)
                    )
                }
            }
            "countdown" => {
                if sub == Some(1) {
                    if self.countdown_running {
                        loc::t("TimedWidgetPause")
                    } else {
                        loc::t("TimedWidgetStart")
                    }
                    .to_owned()
                } else {
                    format!(
                        "{} · {}",
                        loc::t("WidgetCountdown"),
                        format_mm_secs(self.countdown_remaining_secs)
                    )
                }
            }
            "focus" => {
                if sub == Some(1) {
                    if self.focus_running {
                        loc::t("TimedWidgetPause")
                    } else {
                        loc::t("TimedWidgetStart")
                    }
                    .to_owned()
                } else {
                    format!(
                        "{} · {}",
                        loc::t("WidgetFocus"),
                        format_mm_secs(self.focus_remaining_secs)
                    )
                }
            }
            "awake" => {
                let snapshot = self.awake.snapshot(settings, Instant::now());
                format!(
                    "{} · {}",
                    loc::t("WidgetAwake"),
                    awake::status_badge(&snapshot)
                )
            }
            "keyboard" => loc::t_fmt("KeyboardLayoutTooltip", &[&self.current_keyboard_code()]),
            "storage" => self
                .poll_snapshot
                .fixed_drives()
                .iter()
                .take(3)
                .map(|d| format!("{}: {}", d.letter, d.format_capacity_pair()))
                .collect::<Vec<_>>()
                .join("  |  "),
            "netspeed" => format!(
                "↓ {} · ↑ {}",
                network_speed_text(self.net.rx_bps),
                network_speed_text(self.net.tx_bps)
            ),
            "uptime" => {
                let snapshot = self
                    .uptime
                    .lock()
                    .map(|g| g.snapshot.clone())
                    .unwrap_or_default();
                format!(
                    "{} · {}",
                    uptime::uptime_chip_ratio(&snapshot),
                    uptime::uptime_chip_latency(&snapshot)
                )
            }
            "colorpicker" => {
                let colors = self
                    .colorpicker
                    .lock()
                    .map(|g| g.clone())
                    .unwrap_or_default();
                colorpicker::active_color(&colors).map_or_else(
                    || loc::t("WidgetColorPicker").to_owned(),
                    |rgb| {
                        format!(
                            "{} · {}",
                            color_math::format_color_hex(rgb),
                            color_math::format_color_rgb(rgb)
                        )
                    },
                )
            }
            "battery" => {
                let b = sample_battery();
                if !b.has_battery {
                    loc::t("BatteryUnavailable").to_owned()
                } else if b.charging {
                    loc::t_fmt("BatteryChargingPercent", &[&b.percent.to_string()])
                } else if b.on_ac {
                    loc::t_fmt("BatteryPluggedIn", &[&b.percent.to_string()])
                } else if let Some(secs) = b.life_secs.filter(|&s| s >= 60) {
                    let h = secs / 3600;
                    let m = (secs % 3600) / 60;
                    if h > 0 {
                        loc::t_fmt(
                            "BatteryRemainingHours",
                            &[&b.percent.to_string(), &h.to_string(), &m.to_string()],
                        )
                    } else {
                        loc::t_fmt(
                            "BatteryRemainingMinutes",
                            &[&b.percent.to_string(), &m.to_string()],
                        )
                    }
                } else {
                    loc::t_fmt("BatteryPercent", &[&b.percent.to_string()])
                }
            }
            // Each tile names its own device; the chip edge falls back to the widget name.
            "bluetoothbattery" => sub
                .and_then(|tile| {
                    self.shown_bluetooth_device_names(settings)
                        .get(usize::from(tile))
                        .cloned()
                })
                .unwrap_or_else(|| loc::t("BluetoothBattery").to_owned()),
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
                        loc::t("PrayerStatusFetching").to_owned()
                    } else {
                        loc::t("PrayerUnavailable").to_owned()
                    }
                } else {
                    loc::t("PrayerChooseCity").to_owned()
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
                        "—".to_owned()
                    } else {
                        telemetry::format_social_compact_count(stats.subscriber_count)
                    };
                    format!(
                        "{} · {} {}",
                        stats.title,
                        count,
                        loc::t("SocialSubscribers")
                    )
                } else if let Some(err) = snap.error {
                    format!(
                        "{} · {}",
                        loc::t("WidgetSocialYouTube"),
                        loc::t(err.status_key())
                    )
                } else if !telemetry::social_is_configured(
                    telemetry::SOCIAL_YOUTUBE_ID,
                    &settings.youtube_channel_id,
                ) {
                    format!(
                        "{} · {}",
                        loc::t("WidgetSocialYouTube"),
                        loc::t("SocialStatusConfigure")
                    )
                } else {
                    loc::t("WidgetSocialYouTube")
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
                            loc::t("SocialFollowingShort"),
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
                } else if handle.is_empty() {
                    format!(
                        "{} · {}",
                        loc::t(platform.title_key()),
                        loc::t("SocialStatusConfigure")
                    )
                } else {
                    format!("{} · {handle}", loc::t(platform.title_key()))
                }
            }
            "markets" => {
                let symbol = self.active_market_symbol(settings);
                let snap = self.markets_snapshot();
                if let Some(quote) = snap.quote(symbol) {
                    format!(
                        "{} · {} ({})",
                        symbol.display_ticker(),
                        quote.full_price(),
                        quote.signed_delta()
                    )
                } else {
                    format!("{} · {}", widget_name("markets"), loc::t("MarketsLoading"))
                }
            }
            "twitch" => {
                let configured_channels = twitch_channels(settings);
                if configured_channels.is_empty() {
                    return format!(
                        "{} · {}",
                        loc::t("WidgetTwitch"),
                        loc::t("TwitchUnconfigured")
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
                        loc::t("WidgetTwitch"),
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
                            telemetry::format_twitch_count(channel.viewers)
                        ));
                    } else {
                        parts.push(loc::t("TwitchOfflineSection"));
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
                            let viewers = telemetry::format_twitch_count(channel.viewers);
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
                        loc::t_fmt("TwitchLiveNow", &[&live_count.to_string()]),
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
                            loc::t("WidgetTwitch"),
                            loc::t("TwitchAllOffline")
                        )
                    } else {
                        format!(
                            "{} · {}",
                            loc::t("TwitchAllOffline"),
                            offline_summary.join(", ")
                        )
                    }
                }
            }
            "kick" => {
                let configured_channels = kick_channels(settings);
                if configured_channels.is_empty() {
                    return format!("{} · {}", loc::t("WidgetKick"), loc::t("KickUnconfigured"));
                }
                let cache = self
                    .kick
                    .lock()
                    .map(|guard| guard.clone())
                    .unwrap_or_default();
                if cache.channels.is_empty() {
                    return format!(
                        "{} · {}",
                        loc::t("WidgetKick"),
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
                            telemetry::format_kick_count(channel.viewers)
                        ));
                    } else {
                        parts.push(loc::t("KickOfflineSection"));
                    }
                    if let Some(followers) = channel.followers {
                        parts.push(loc::t_fmt(
                            "KickFollowers",
                            &[&telemetry::format_kick_count(followers)],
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
                            let viewers = telemetry::format_kick_count(channel.viewers);
                            if let Some(followers) = channel.followers {
                                format!(
                                    "{} (● {viewers} · {})",
                                    channel.display_name,
                                    loc::t_fmt(
                                        "KickFollowers",
                                        &[&telemetry::format_kick_count(followers)],
                                    )
                                )
                            } else {
                                format!("{} (● {viewers})", channel.display_name)
                            }
                        })
                        .collect();
                    format!(
                        "{} · {}",
                        loc::t_fmt("KickLiveNow", &[&live_count.to_string()]),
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
                                    loc::t_fmt(
                                        "KickFollowers",
                                        &[&telemetry::format_kick_count(followers)],
                                    )
                                )
                            })
                        })
                        .collect();
                    if offline_summary.is_empty() {
                        format!("{} · {}", loc::t("WidgetKick"), loc::t("KickAllOffline"))
                    } else {
                        format!(
                            "{} · {}",
                            loc::t("KickAllOffline"),
                            offline_summary.join(", ")
                        )
                    }
                }
            }
            _ => widget_name(id),
        }
    }

    /// Left-click dispatch: inline transport/toggle sub-buttons execute directly; clicking
    /// any flyout-enabled widget body opens its flyout so every flyout is reachable in Click mode.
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

    pub(crate) fn handle_direct_click_with_launcher(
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
            || telemetry::FinanceWidget::from_id(id).is_some()
        {
            return DirectClickOutcome::OpenFlyout;
        }
        match id {
            "media" => {
                let has_media = !self.media_snapshot().title.is_empty();
                let command = if !has_media {
                    (rel_x_dips >= (width_dips - 38.0).max(0.0)).then_some(VK_MEDIA_PLAY_PAUSE)
                } else {
                    let controls_l = (width_dips - 88.0).max(0.0);
                    if rel_x_dips >= controls_l && rel_x_dips < controls_l + 26.0 {
                        Some(VK_MEDIA_PREV_TRACK)
                    } else if rel_x_dips >= controls_l + 27.0 && rel_x_dips < controls_l + 55.0 {
                        Some(VK_MEDIA_PLAY_PAUSE)
                    } else if rel_x_dips >= controls_l + 56.0 && rel_x_dips < controls_l + 82.0 {
                        Some(VK_MEDIA_NEXT_TRACK)
                    } else {
                        None
                    }
                };
                match command {
                    Some(vk) => {
                        self.dispatch_media_command(vk);
                        DirectClickOutcome::Handled
                    }
                    // The player flyout is opt-in; otherwise the body is handled in place.
                    None if media_player_flyout_enabled(settings) => DirectClickOutcome::OpenFlyout,
                    None => DirectClickOutcome::Handled,
                }
            }
            "quicksettings" => {
                // Six independent zones: Wi-Fi toggle/picker, Bluetooth toggle/picker,
                // Night light, and the full-flyout chevron.
                match crate::dock::layout::quick_settings_zone(rel_x_dips, width_dips) {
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
            "stopwatch" => {
                if rel_x_dips >= width_dips - 36.0 {
                    self.tick_timers(settings);
                    self.stopwatch_running = !self.stopwatch_running;
                    DirectClickOutcome::Handled
                } else {
                    DirectClickOutcome::OpenFlyout
                }
            }
            "countdown" => {
                if rel_x_dips >= width_dips - 36.0 {
                    self.tick_timers(settings);
                    if self.countdown_remaining_secs == 0 {
                        self.countdown_remaining_secs = self.countdown_total_secs;
                    }
                    self.countdown_running = !self.countdown_running;
                    DirectClickOutcome::Handled
                } else {
                    DirectClickOutcome::OpenFlyout
                }
            }
            "focus" => {
                if rel_x_dips >= width_dips - 36.0 {
                    self.tick_timers(settings);
                    self.focus.with_mut(|s| s.toggle());
                    self.sync_focus_mirrors();
                    DirectClickOutcome::Handled
                } else {
                    DirectClickOutcome::OpenFlyout
                }
            }
            "battery" => {
                // Exact reference BatteryWidget.OpenPowerSettingsAction (no flyout).
                launch("ms-settings:batterysaver");
                DirectClickOutcome::Handled
            }
            "bluetoothbattery" => {
                launch("ms-settings:bluetooth");
                DirectClickOutcome::Handled
            }
            "screenshot" => {
                let action_id =
                    match widget_screenshot::screenshot_chip_zone(rel_x_dips, width_dips) {
                        0 => widget_screenshot::SCREENSHOT_ACTION_SNIP,
                        1 => widget_screenshot::SCREENSHOT_ACTION_WINDOW,
                        _ => widget_screenshot::SCREENSHOT_ACTION_INSTANT,
                    };
                if widget_screenshot::handle_screenshot_flyout_action(action_id) {
                    DirectClickOutcome::Handled
                } else {
                    DirectClickOutcome::Failed
                }
            }
            "clock"
            | "worldclock"
            | "audio"
            | "brightness"
            | "privacy"
            | "weather"
            | "currency"
            | "crypto"
            | "stockmarket"
            | "markets"
            | "dayprogress"
            | "stats"
            | "netspeed"
            | "storage"
            | "keyboard"
            | "stacks"
            | "groups"
            | "clipboard"
            | "clipboardhistory"
            | "shelf"
            | "todo"
            | "quicknotes"
            | "filedrop"
            | "prayer"
            | "awake"
            | "gitstatus"
            | "githubactivity"
            | "email"
            | "social_youtube"
            | "social_twitch"
            | "social_kick"
            | "social_instagram"
            | "social_x"
            | "uptime"
            | "colorpicker"
            | "calendar"
            | "kick"
            | "twitch"
            | sticky_notes::WIDGET_ID => DirectClickOutcome::OpenFlyout,
            _ => DirectClickOutcome::Handled,
        }
    }

    /// Middle-click quick actions on dock widget chips (mute, play/pause, lap/reset, force refresh,
    /// or jump directly to the system tool). Returns `true` when the widget handled the click.
    pub fn handle_middle_click(&mut self, widget_id: &str, settings: &DockSettings) -> bool {
        let id = canonical_widget_id(widget_id);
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
        if telemetry::FinanceWidget::from_id(id).is_some() {
            super::finance::poll(settings, true);
            return true;
        }
        match id {
            "audio" => {
                toggle_audio_mute();
                (self.audio_vol, self.audio_muted) = get_audio_state();
                self.tooltip_text = None;
                true
            }
            "brightness" => {
                self.refresh_brightness_forced();
                true
            }
            "privacy" => {
                self.toggle_privacy_mic_mute();
                true
            }
            "media" => {
                self.dispatch_media_command(VK_MEDIA_PLAY_PAUSE);
                true
            }
            "stopwatch" => {
                if self.stopwatch_running {
                    self.stopwatch_laps
                        .push((self.stopwatch_secs, self.stopwatch_cs));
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
            "storage" => {
                pins::launch("explorer.exe".to_owned());
                true
            }
            "weather" => {
                telemetry::refresh_weather(
                    &self.weather,
                    &settings.weather_city,
                    settings.weather_place.as_ref(),
                    true,
                );
                self.weather_retry_at =
                    Some(Instant::now() + std::time::Duration::from_secs(30 * 60));
                true
            }
            "currency" => {
                telemetry::refresh_currency(
                    &self.currency,
                    &settings.currency_base(),
                    &settings.currency_quote(),
                    settings.currency_refresh_minutes(),
                    true,
                );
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
                    crate::widgets::island_quotes::island_quote_enabled(settings, "crypto"),
                );
                true
            }
            "stockmarket" => {
                let symbol = settings.stock_market_symbol();
                let default_period = settings.stock_market_period();
                let period = self.stock_market.lock().map_or(default_period, |cache| {
                    if cache.symbol == symbol {
                        cache.period
                    } else {
                        default_period
                    }
                });
                telemetry::refresh_stock_market(
                    &self.stock_market,
                    &symbol,
                    settings.stock_market_credential_revision(),
                    settings.stock_market_refresh_minutes(),
                    period,
                    true,
                    crate::widgets::stock_market::island_stock_list_enabled(settings),
                );
                true
            }
            "gitstatus" => {
                telemetry::refresh_git_status(
                    &self.git_status,
                    &settings.git_status_repo_path(),
                    settings.git_status_refresh_seconds(),
                    true,
                );
                true
            }
            "githubactivity" => {
                telemetry::refresh_github_activity(
                    &self.github_activity,
                    &settings.github_activity_repositories(),
                    settings.github_activity_credential_revision(),
                    settings.github_activity_refresh_minutes(),
                    true,
                );
                true
            }
            "email" => {
                telemetry::refresh_email_activity(
                    &self.email_activity,
                    &settings.email_client_id(),
                    settings.email_credential_revision(),
                    settings.email_refresh_minutes(),
                    true,
                );
                true
            }
            "prayer" => self.request_prayer_manual_refresh(settings),
            "worldclock" => {
                let _ = self.cycle_worldclock_city(settings);
                true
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
            "markets" => {
                let next = self.active_market_symbol(settings).next();
                self.markets_selected_symbol = Some(next);
                self.tooltip_text = None;
                true
            }
            "uptime" => {
                // Forced sweep: bypasses the one-minute cadence gate.
                let urls = telemetry::sanitize_uptime_urls(&settings.uptime_urls);
                telemetry::poll_uptime(&self.uptime, &urls, true);
                true
            }
            "colorpicker" => {
                // Launch the interactive crosshair + magnifying loupe picker.
                let shared = std::sync::Arc::clone(&*self.colorpicker);
                let _: bool = colorpicker::start_interactive_pick(shared);
                self.tooltip_text = None;
                true
            }
            "calendar" => {
                super::calendar::force_refresh(settings);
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
            "quicksettings" => {
                settings.focus_mode = !settings.focus_mode;
                Some(DirectClickOutcome::SettingsChanged)
            }
            _ => None,
        }
    }
}

/// The Clock chip, which needs nothing but the settings and the local time, so
/// the dock can repaint it while a widget flyout holds the widget runtime.
pub fn clock_chip_spec(settings: &DockSettings) -> WidgetChipSpec {
    let info = telemetry::local_clock_info();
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
    WidgetChipSpec::Clock {
        layout: settings.clock_date_layout,
        sky_time: SkyTime::from_minutes(info.hour * 60 + info.minute),
        time,
        date,
        weekday,
    }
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
    fn media_and_bluetooth_are_flyout_free_while_dayprogress_opens_flyout() {
        let mut runtime = WidgetRuntime::default();
        let mut settings = DockSettings::default();
        // Media and Bluetooth are deliberately flyout-free.
        assert!(!widget_has_flyout("media"));
        assert!(!widget_has_flyout("bluetoothbattery"));
        assert!(widget_has_flyout("dayprogress"));

        // Media body clicks are handled in place (no flyout); transport controls execute directly.
        assert_eq!(
            runtime.handle_direct_click("media", 20.0, 244.0, &mut settings),
            DirectClickOutcome::Handled
        );
        // Opt-in: the body opens the player flyout instead.
        set_setting(&mut settings, MEDIA_PLAYER_FLYOUT_SETTING, true.into());
        assert_eq!(
            runtime.handle_direct_click("media", 20.0, 244.0, &mut settings),
            DirectClickOutcome::OpenFlyout
        );
        set_setting(&mut settings, MEDIA_PLAYER_FLYOUT_SETTING, false.into());
        // Capture the URI without opening Windows Settings during tests.
        let launched = std::cell::RefCell::new(Vec::new());
        assert_eq!(
            runtime.handle_direct_click_with_launcher(
                "bluetoothbattery",
                20.0,
                140.0,
                &mut settings,
                |uri| launched.borrow_mut().push(uri.to_owned()),
            ),
            DirectClickOutcome::Handled
        );
        assert_eq!(*launched.borrow(), vec!["ms-settings:bluetooth".to_owned()]);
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
        let WidgetChipSpec::Bluetooth { devices } =
            runtime.chip_spec("bluetoothbattery", &settings, true)
        else {
            panic!("expected Bluetooth chip");
        };
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].0, BluetoothDeviceKind::Mouse);
        assert_eq!(devices[0].1, 82);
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
}
