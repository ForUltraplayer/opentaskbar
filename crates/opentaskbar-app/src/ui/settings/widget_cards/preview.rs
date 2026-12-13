// Legacy lint debt in this module; new code must satisfy the workspace lints.
#![allow(clippy::unreadable_literal)]
use crate::ui::settings::*;

fn stats_preview_needs_fixture(columns: &[crate::dock::dcomp::SystemStatColumn]) -> bool {
    columns.is_empty()
}

fn net_preview_needs_fixture(down: &str, up: &str, history_missing: bool) -> bool {
    history_missing
        && down == loc::t("SystemDataUnavailable")
        && up == loc::t("SystemDataUnavailable")
}

/// Preview chips use the same width helpers as the dock, evaluated against the
/// *rendered* spec (after sample fixtures add rows or columns).
fn preview_width_for_spec(
    spec: &WidgetChipSpec,
    default_width: f32,
    settings: &opentaskbar_core::settings::DockSettings,
    density: f32,
) -> f32 {
    use opentaskbar_core::settings::{WidgetDensityMode, resolve_widget_density};

    if let Some(width) = spec.live_pill_width_with(|text, size, max| {
        Some(
            crate::ui::menu::estimate_text_width_dips(
                text,
                crate::design::fonts::scaled_size(size),
            )
            .min(max),
        )
    }) {
        return (width * density).max(160.0);
    }
    let base = match spec {
        WidgetChipSpec::Clock {
            layout,
            time,
            date,
            weekday,
            ..
        } => {
            let measure = |text: &str, size| {
                crate::ui::menu::estimate_text_width_dips(
                    text,
                    crate::design::fonts::scaled_size(size),
                )
            };
            let time_width = measure(time, 14.0);
            let min_width = if date.is_empty() {
                40.0 + time_width
            } else if *layout == opentaskbar_core::settings::ClockDateLayout::Below {
                40.0 + time_width.max(measure(date, 9.5))
            } else {
                52.0 + time_width + measure(date, 12.0).max(measure(weekday, 10.0))
            };
            return (widgets::clock_width_dips(settings) * density).max(min_width);
        }
        WidgetChipSpec::Weather { .. } => widgets::weather_width_dips_for(settings),
        WidgetChipSpec::Prayer { .. } => {
            let compact = widgets::setting_bool(settings, "PrayerCompactMode", false)
                || resolve_widget_density(settings, "prayer") == WidgetDensityMode::Compact;
            let hours = widgets::setting_bool(
                settings,
                widgets::telemetry::PRAYER_COUNTDOWN_HOURS_SETTING,
                false,
            );
            widgets::prayer_width_dips_for(compact, hours)
        }
        WidgetChipSpec::Calendar { .. } => {
            let compact =
                resolve_widget_density(settings, "calendar") == WidgetDensityMode::Compact;
            widgets::calendar_width_dips(compact)
        }
        WidgetChipSpec::SystemStats { columns } => {
            widgets::stats_width_dips(columns.len().clamp(1, 4) as u8)
        }
        WidgetChipSpec::NetSpeed { compact, .. } => widgets::netspeed_width_dips(*compact),
        WidgetChipSpec::Storage { drives } => widgets::storage_width_dips_for(
            drives.len(),
            widgets::setting_bool(settings, "StorageCompactMode", false),
            resolve_widget_density(settings, "storage") == WidgetDensityMode::Compact,
        ),
        WidgetChipSpec::Bluetooth { devices } => widgets::bluetooth_width_dips(devices.len()),
        WidgetChipSpec::Brightness { show_percent, .. } => {
            let w = widgets::brightness_width_dips(*show_percent) * density;
            return if *show_percent { w } else { w.max(48.0) };
        }
        WidgetChipSpec::Media { .. } => return default_width,
        WidgetChipSpec::WorldClock { .. }
        | WidgetChipSpec::Analytics { .. }
        | WidgetChipSpec::Social { .. }
        | WidgetChipSpec::SocialFollowers { .. } => default_width,
        _ => return default_width,
    };
    let semantic_compact = match spec {
        WidgetChipSpec::Weather { .. } => {
            resolve_widget_density(settings, "weather") == WidgetDensityMode::Compact
        }
        WidgetChipSpec::Prayer { .. } => {
            resolve_widget_density(settings, "prayer") == WidgetDensityMode::Compact
        }
        WidgetChipSpec::NetSpeed { .. } => {
            resolve_widget_density(settings, "netspeed") == WidgetDensityMode::Compact
        }
        WidgetChipSpec::Storage { .. } => {
            resolve_widget_density(settings, "storage") == WidgetDensityMode::Compact
        }
        _ => false,
    };
    let effective_density = if semantic_compact && density < 1.0 {
        1.0
    } else {
        density
    };
    let width = base * effective_density;
    widgets::registry::weather_width_for_content(spec, width, |text, size, _| {
        crate::ui::menu::estimate_text_width_dips(text, size).ceil()
    })
}

fn git_status_preview_needs_fixture(display: &crate::widgets::GitStatusDisplay) -> bool {
    display.changed_files.is_none()
}

fn github_activity_preview_needs_fixture(display: &crate::widgets::GitHubActivityDisplay) -> bool {
    display.open_pull_requests.is_none()
        && display.open_issues.is_none()
        && display.reviews_requested.is_none()
        && display.latest_workflow.is_none()
}

// Without optimization, Rust reserves stack space for GPUI builders from every
// match arm at once. Keep each nontrivial chip in its own frame so the gallery
// and the editor can both render on the Windows UI thread's 1 MiB stack.
#[inline(never)]
fn render_preview_variant(draw: impl FnOnce() -> AnyElement) -> AnyElement {
    draw()
}

impl SettingsView {
    pub(crate) fn render_widget_preview(&self, id: &str, t: &UiTheme, is_dark: bool) -> AnyElement {
        let pal = crate::design::active_palette(is_dark);
        let c_rgba = |c: (u8, u8, u8), a: u8| rgba(crate::design::gpui_rgba(c, a));
        let widget_surface = ThemeManager::get_surface(SurfaceKind::Widget);
        let dock_profile = crate::dock::layout::size_profile(&self.settings);
        let chip_height = dock_profile.cell;
        let fit_scale = crate::design::widget_fit_scale(dock_profile.shelf);
        let chip_radius = crate::dock::dcomp::preview_chip_radius(chip_height);
        let density = settings::widget_density_for(&self.settings, id).clamp(0.45, 1.35);
        let default_width =
            self.widget_runtime
                .widget_width_dips_for_density(id, &self.settings, density);
        let opacity = (widget_surface.opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
        let glass_alpha = ((0x10u16 * u16::from(opacity)) / 255) as u8;
        let chip_bg = match widget_surface.background {
            SurfaceBackground::None => 0x00000000,
            SurfaceBackground::TrueBlack => 0x000000ff,
            SurfaceBackground::Solid if is_dark => crate::design::gpui_rgba((24, 24, 27), opacity),
            SurfaceBackground::Solid => crate::design::gpui_rgba((255, 255, 255), opacity),
            SurfaceBackground::Glass | SurfaceBackground::Unknown if is_dark => {
                crate::design::gpui_rgba((255, 255, 255), glass_alpha)
            }
            SurfaceBackground::Glass | SurfaceBackground::Unknown => {
                crate::design::gpui_rgba((0, 0, 0), glass_alpha / 2)
            }
        };
        let chip_bd = if is_dark { 0xffffff1c } else { 0x00000016 };
        let track_bg = if is_dark { 0xffffff1f } else { 0x00000018 };
        let mut spec = self.widget_runtime.chip_spec(id, &self.settings, is_dark);
        // Sample values are local to Settings. Never write them to telemetry or
        // provider authentication state, and preserve real values when available.
        let mut sample = false;
        match &mut spec {
            WidgetChipSpec::IslandDevPill {
                icon,
                primary,
                secondary,
                secondary_positive,
                progress,
                heatmap_strip,
                ..
            } => {
                let needs_sample = matches!(primary.as_str(), "—" | "…")
                    || secondary.as_deref().is_some_and(|s| matches!(s, "—" | "…"));
                if needs_sample {
                    sample = true;
                    match id {
                        "dev_github_notifications" | "githubactivity" => {
                            "7".clone_into(primary);
                        }
                        "dev_github_activity" => {
                            "14d".clone_into(primary);
                            *heatmap_strip = Some([1, 2, 1, 3, 2, 4, 3, 2, 1, 3, 4, 2, 3, 4]);
                        }
                        "dev_github_overview" => {
                            *primary = crate::widgets::developer::sample_stars_value();
                            *secondary = Some("+34".to_owned());
                            *secondary_positive = true;
                        }
                        "dev_linear" => {
                            *progress = Some(0.72);
                            *secondary = Some(widgets::format_percent(72));
                        }
                        "dev_supabase" => {
                            *secondary = Some("99.9%".to_owned());
                            *secondary_positive = true;
                        }
                        "dev_resend" => {
                            *secondary = Some("99.3%".to_owned());
                        }
                        "dev_leetcode" => {
                            *secondary = Some("126".to_owned());
                        }
                        "gitstatus" => {
                            "main".clone_into(primary);
                            *secondary = Some(loc::t_fmt("GitStatusChangedFiles", &["3"]));
                        }
                        _ => {
                            let _ = icon;
                        }
                    }
                }
            }
            WidgetChipSpec::Custom { value, .. }
                if crate::widgets::telemetry::DeveloperWidget::from_id(id).is_some()
                    && matches!(value.as_str(), "—" | "…") =>
            {
                sample = true;
                *value = crate::widgets::developer::sample_value(id);
            }
            WidgetChipSpec::GitHubPrIssues {
                prs,
                issues,
                available,
            } if !*available => {
                sample = true;
                *available = true;
                "4".clone_into(prs);
                "7".clone_into(issues);
            }
            WidgetChipSpec::GitHubStars {
                stars,
                delta,
                sparkline,
                available,
            } if !*available => {
                sample = true;
                *available = true;
                *stars = crate::widgets::developer::sample_stars_value();
                *delta = Some("+14".to_owned());
                *sparkline = vec![0.12, 0.18, 0.24, 0.36, 0.42, 0.58, 0.72, 0.85, 1.0];
            }
            WidgetChipSpec::Heatmap { cells, .. } if cells.iter().all(|&c| c == 0) => {
                sample = true;
                *cells = crate::widgets::developer::sample_heatmap_cells(id);
            }
            WidgetChipSpec::Weather {
                available,
                icon_color,
                kind,
                temp,
                place,
                condition,
                today_range,
                ..
            } if !*available => {
                sample = true;
                *available = true;
                *icon_color = pal.warning;
                *kind = crate::widgets::WeatherKind::Clear;
                "22°".clone_into(temp);
                if place.is_empty() {
                    *place = loc::t("WidgetWeather");
                }
                *condition = loc::t("WeatherClear");
                *today_range = Some("18° / 24°".to_owned());
            }
            WidgetChipSpec::Currency {
                rate,
                change,
                change_positive,
                status,
                ..
            } if rate.is_none() => {
                sample = true;
                *rate = Some("42.50".to_owned());
                if self.settings.currency_show_change() {
                    *change = Some("+0.32%".to_owned());
                    *change_positive = true;
                }
                *status = loc::t("CurrencyAvailable");
            }
            WidgetChipSpec::Crypto {
                price,
                change,
                change_positive,
                status,
                ..
            } if price.is_none() => {
                sample = true;
                *price = Some("$92,480".to_owned());
                *change = Some("−1.24%".to_owned());
                *change_positive = false;
                *status = loc::t("CryptoAvailable");
            }
            WidgetChipSpec::StockMarket {
                price,
                change,
                change_positive,
                status,
                ..
            } if price.is_none() => {
                sample = true;
                *price = Some("$425.18".to_owned());
                *change = Some("+0.84%".to_owned());
                *change_positive = true;
                *status = loc::t("CryptoAvailable");
            }
            WidgetChipSpec::BatteryLiquid {
                present,
                percent,
                charging,
                ..
            } if !*present => {
                sample = true;
                *present = true;
                *percent = 78;
                *charging = true;
            }
            WidgetChipSpec::Bluetooth { devices } if devices.is_empty() => {
                sample = true;
                devices.push((
                    widgets::telemetry::BluetoothDeviceKind::Mouse,
                    84,
                    false,
                    false,
                ));
                devices.push((
                    widgets::telemetry::BluetoothDeviceKind::Generic,
                    62,
                    false,
                    false,
                ));
            }
            WidgetChipSpec::Storage { drives } if drives.is_empty() => {
                sample = true;
                drives.push(("C:".to_owned(), "156 / 256 GB".to_owned()));
                drives.push(("D:".to_owned(), "210 / 512 GB".to_owned()));
            }
            WidgetChipSpec::SystemStats { columns } => {
                use crate::dock::dcomp::SystemStatColumn;
                if stats_preview_needs_fixture(columns) {
                    let show_cpu = self.settings.stats_meters & 1 != 0;
                    let show_ram = self.settings.stats_meters & 2 != 0;
                    let show_gpu = self.settings.stats_meters & 16 != 0;
                    let show_gpu_temp = self.settings.stats_meters & 32 != 0;
                    if show_cpu || show_ram || show_gpu || show_gpu_temp {
                        sample = true;
                        columns.clear();
                        for (show, key, pct, color) in [
                            (show_cpu, "StatsCpuShort", 24, pal.widget_blue),
                            (show_ram, "StatsRamShort", 50, pal.widget_accent),
                            (show_gpu, "StatsGpuShort", 37, pal.success),
                        ] {
                            if show {
                                columns.push(SystemStatColumn {
                                    label: loc::t(key),
                                    value_text: widgets::format_percent(pct),
                                    ratio: pct as f32 / 100.0,
                                    bar_color: color,
                                    warm_text: false,
                                });
                            }
                        }
                        if show_gpu_temp {
                            let unit = widgets::weather_unit(&self.settings);
                            columns.push(SystemStatColumn {
                                label: loc::t(match unit {
                                    opentaskbar_core::settings::TemperatureUnit::Celsius
                                    | opentaskbar_core::settings::TemperatureUnit::Unknown => {
                                        "GpuCelsius"
                                    }
                                    opentaskbar_core::settings::TemperatureUnit::Fahrenheit => {
                                        "GpuFahrenheit"
                                    }
                                }),
                                value_text: widgets::telemetry::format_temperature(68.0, unit),
                                ratio: 0.68,
                                bar_color: pal.success,
                                warm_text: false,
                            });
                        }
                    }
                }
            }
            WidgetChipSpec::NetSpeed {
                down,
                up,
                down_history,
                up_history,
                ..
            } if net_preview_needs_fixture(
                down,
                up,
                down_history.is_empty() || up_history.is_empty(),
            ) =>
            {
                sample = true;
                "12.4 MB/s".clone_into(down);
                "2.1 MB/s".clone_into(up);
                *down_history = vec![0.25, 0.6, 0.45, 0.8, 0.5, 0.9, 0.7, 0.55];
                *up_history = vec![0.2, 0.3, 0.5, 0.25, 0.4, 0.6, 0.3, 0.45];
            }
            WidgetChipSpec::Media {
                title,
                artist,
                position_text,
                duration_text,
                progress,
                ..
            } if title.is_empty() || *title == loc::t("MediaNothingPlaying") => {
                sample = true;
                "Midnight Drive".clone_into(title);
                *artist = loc::t("WidgetPreviewSampleData");
                "1:24".clone_into(position_text);
                "3:42".clone_into(duration_text);
                *progress = 0.38;
            }
            WidgetChipSpec::AiDual { rows, .. } => {
                for (index, (_, used, color, reset)) in rows.iter_mut().enumerate() {
                    if used.is_none() {
                        sample = true;
                        *used = Some(if index == 0 { 0.36 } else { 0.62 });
                        *color = pal.accent;
                        "2h".clone_into(reset);
                    }
                }
            }
            WidgetChipSpec::AiOpenCode { columns } => {
                for (_, value, used, color, reset) in columns {
                    if used.is_none() {
                        sample = true;
                        *value = widgets::format_percent(58);
                        *used = Some(0.42);
                        *color = pal.accent;
                        "2h".clone_into(reset);
                    }
                }
            }
            WidgetChipSpec::AiCopilot {
                value_text,
                meta_text,
                used,
                ..
            } if used.is_none() => {
                sample = true;
                *value_text = widgets::format_percent(58);
                "2h".clone_into(meta_text);
                *used = Some(0.42);
            }
            WidgetChipSpec::AiBalance { value_text, .. }
                if value_text == "-" || value_text == "—" =>
            {
                sample = true;
                "$12.50".clone_into(value_text);
            }
            WidgetChipSpec::Analytics {
                provider_id,
                value_text,
                trend_text,
                trend_positive,
                ..
            } if value_text == "-" || value_text == "—" || value_text == "…" => {
                sample = true;
                let (val, trend) = match *provider_id {
                    "dev_plausible" => ("8.2K", "+16%"),
                    "dev_datafast" => ("4.0K", "+32%"),
                    "dev_dub" => ("3.9K", "+9%"),
                    _ => ("1.2K", "+12%"),
                };
                val.clone_into(value_text);
                *trend_text = Some(trend.to_owned());
                *trend_positive = Some(true);
            }
            WidgetChipSpec::Twitch {
                configured: false,
                live,
                ..
            }
            | WidgetChipSpec::Kick {
                configured: false,
                live,
                ..
            } => {
                let (platform, channel, viewers) = if id == "kick" {
                    (widgets::LivePlatform::Kick, "eceatolye", 384)
                } else {
                    (widgets::LivePlatform::Twitch, "denizplays", 2418)
                };
                *live = Some(widgets::LiveChannelPill {
                    channel: channel.to_owned(),
                    monogram: widgets::channel_monogram(channel),
                    viewers: widgets::live_viewer_text(viewers),
                    ambient: widgets::live_brand_palette(platform),
                });
            }
            WidgetChipSpec::Social {
                configured: false,
                playback,
                ambient,
                label,
                ..
            } => {
                "Kent Arşivi".clone_into(label);
                *playback = Some(widgets::VideoPlaybackPill {
                    elapsed: "04:18".to_owned(),
                    ratio_permille: 380,
                });
                *ambient = Some(widgets::LiveAmbient {
                    palette: widgets::live_brand_palette(widgets::LivePlatform::YouTube),
                    playing: true,
                });
            }
            WidgetChipSpec::SocialFollowers {
                platform,
                handle,
                primary_count,
                secondary_count,
                configured,
                ..
            } if !*configured || primary_count == "—" => {
                sample = true;
                let lang = loc::language();
                match platform {
                    crate::widgets::telemetry::SocialFollowerPlatform::Twitch => {
                        if handle.is_empty() {
                            "@denizplays".clone_into(handle);
                        }
                        *primary_count =
                            crate::widgets::telemetry::format_social_compact_count_for_locale(
                                48_240, lang,
                            );
                    }
                    crate::widgets::telemetry::SocialFollowerPlatform::Kick => {
                        if handle.is_empty() {
                            "@eceatolye".clone_into(handle);
                        }
                        *primary_count =
                            crate::widgets::telemetry::format_social_compact_count_for_locale(
                                12_680, lang,
                            );
                    }
                    crate::widgets::telemetry::SocialFollowerPlatform::YouTube => {
                        if handle.is_empty() {
                            "@kentarsivi".clone_into(handle);
                        }
                        *primary_count =
                            crate::widgets::telemetry::format_social_compact_count_for_locale(
                                134_500, lang,
                            );
                    }
                    crate::widgets::telemetry::SocialFollowerPlatform::Instagram => {
                        if handle.is_empty() {
                            "@arda.dev".clone_into(handle);
                        }
                        *secondary_count = Some("312".to_owned());
                        *primary_count =
                            crate::widgets::telemetry::format_social_compact_count_for_locale(
                                18_940, lang,
                            );
                    }
                    crate::widgets::telemetry::SocialFollowerPlatform::X => {
                        if handle.is_empty() {
                            "@kspinf".clone_into(handle);
                        }
                        *secondary_count = Some("248".to_owned());
                        *primary_count =
                            crate::widgets::telemetry::format_social_compact_count_for_locale(
                                6_890, lang,
                            );
                    }
                }
            }
            WidgetChipSpec::Custom { value, .. }
                if value.is_empty() || value == "-" || value == "—" =>
            {
                sample = true;
                "42".clone_into(value);
            }
            WidgetChipSpec::StockMarket {
                price,
                change,
                change_positive,
                status,
                ..
            } if price.is_none() => {
                sample = true;
                *price = Some("$425.18".to_owned());
                *change = Some("+0.84%".to_owned());
                *change_positive = true;
                *status = loc::t("CryptoAvailable");
            }
            WidgetChipSpec::Prayer {
                available,
                period,
                next_name,
                next_time,
                countdown,
                city,
                status,
            } if !*available => {
                sample = true;
                *available = true;
                *period = Some(crate::widgets::telemetry::PrayerPeriod::Asr);
                *next_name = loc::t("PrayerMaghrib");
                "17:41".clone_into(next_time);
                *countdown = Some(loc::t_fmt("PrayerRemaining", &["42"]));
                "Ankara".clone_into(city);
                *status = None;
            }
            WidgetChipSpec::Brightness {
                percent,
                monitor_count,
                ..
            } if percent.is_none() => {
                sample = true;
                *percent = Some(75);
                *monitor_count = 2;
            }
            WidgetChipSpec::Markets {
                available,
                trend,
                symbol,
                price,
                delta,
                status,
            } if !*available => {
                sample = true;
                *available = true;
                let sym =
                    widgets::telemetry::MarketSymbol::parse(&self.settings.markets_primary_symbol);
                *trend = widgets::telemetry::MarketTrend::Bullish;
                sym.display_ticker().clone_into(symbol);
                let sample_price = match sym {
                    widgets::telemetry::MarketSymbol::Btc => "$96.4k",
                    widgets::telemetry::MarketSymbol::Eth => "$2.68k",
                    widgets::telemetry::MarketSymbol::UsdTry => "₺34.85",
                    widgets::telemetry::MarketSymbol::EurTry => "₺36.92",
                    widgets::telemetry::MarketSymbol::Gold => "$2.65k",
                };
                sample_price.clone_into(price);
                "+2.4%".clone_into(delta);
                *status = None;
            }
            WidgetChipSpec::Calendar {
                available,
                mood,
                primary,
                secondary,
                has_meeting_link,
            } if !*available => {
                sample = true;
                *available = true;
                *mood = crate::widgets::telemetry::CalendarMood::UpcomingSoon;
                *primary = format!(
                    "{} · {}",
                    loc::t("CalendarSampleMeeting"),
                    loc::t_fmt("CalendarMinutesShort", &["8"])
                );
                "14:30 · Google Meet".clone_into(secondary);
                *has_meeting_link = true;
            }
            _ => {}
        }
        if id == "gitstatus"
            && git_status_preview_needs_fixture(&crate::widgets::git_status_display_from_shared(
                &self.widget_runtime.git_status,
            ))
            && let WidgetChipSpec::IslandDevPill {
                primary, secondary, ..
            } = &mut spec
        {
            sample = true;
            "main".clone_into(primary);
            *secondary = Some(loc::t_fmt("GitStatusChangedFiles", &["3"]));
        }
        if id == "githubactivity"
            && github_activity_preview_needs_fixture(
                &crate::widgets::github_activity_display_from_shared(
                    &self.widget_runtime.github_activity,
                ),
            )
            && let WidgetChipSpec::IslandDevPill { primary, .. } = &mut spec
        {
            sample = true;
            "7".clone_into(primary);
        }
        // Keep real compact/full widths and dock height fit scaling even for sample
        // previews so Settings matches the actual dock chip geometry.
        let chip_width = (preview_width_for_spec(&spec, default_width, &self.settings, density)
            * fit_scale)
            .round();
        let dark_sky = is_dark || widget_surface.background == SurfaceBackground::TrueBlack;
        let system_colors = matches!(
            spec,
            WidgetChipSpec::Clock { .. }
                | WidgetChipSpec::WorldClock { .. }
                | WidgetChipSpec::Awake { .. }
                | WidgetChipSpec::Weather { .. }
                | WidgetChipSpec::Prayer { .. }
                | WidgetChipSpec::Markets { .. }
                | WidgetChipSpec::Calendar { .. }
                | WidgetChipSpec::Twitch { .. }
                | WidgetChipSpec::Kick { .. }
                | WidgetChipSpec::Social { .. }
        )
        .then(crate::platform::win32::forced_window_colors)
        .flatten();
        let scene = spec.atmosphere();
        let sky = scene
            .filter(|_| {
                let eligible = matches!(
                    spec,
                    WidgetChipSpec::Clock { .. }
                        | WidgetChipSpec::Weather { .. }
                        | WidgetChipSpec::Prayer { .. }
                        | WidgetChipSpec::Calendar { .. }
                ) && (!sample || matches!(spec, WidgetChipSpec::Calendar { .. }));
                eligible
                    && widget_surface.background != SurfaceBackground::None
                    && system_colors.is_none()
            })
            .map(|scene| scene.palette(dark_sky));
        let live_source = spec.live_ambient();
        let ambient_layers = |mut card: gpui::Div,
                              palette: widgets::media_ambient::AmbientPalette,
                              ambient_mode: widgets::media_ambient::AmbientRenderMode,
                              scrim_bg: u32| {
            let opacity = ambient_mode.opacity();
            let positions = match ambient_mode {
                widgets::media_ambient::AmbientRenderMode::Animated { cycle_secs, .. } => {
                    widgets::media_ambient::ambient_blob_positions(
                        self.widget_runtime.now_secs() as f32,
                        cycle_secs,
                    )
                }
                _ => widgets::media_ambient::ambient_blob_positions(0.0, 0.0),
            };
            let blob_w = (chip_width * 0.68).max(chip_height * 1.4);
            let blob_h = (chip_height * 1.85).max(blob_w * 0.55);
            let blob_alpha = ((opacity * 0.78) * 255.0).round().clamp(0.0, 255.0) as u8;
            for (i, &(nx, ny)) in positions.iter().enumerate() {
                let bx = chip_width * nx - blob_w * 0.5;
                let by = chip_height * ny - blob_h * 0.5;
                card = card.child(
                    div()
                        .absolute()
                        .left(px(bx))
                        .top(px(by))
                        .w(px(blob_w))
                        .h(px(blob_h))
                        .rounded(px(blob_h * 0.5))
                        .bg(c_rgba(palette.colors[i], blob_alpha)),
                );
            }
            card = card.child(div().absolute().inset_0().bg(rgba(scrim_bg)));
            card
        };
        let chip_with_pad = |inner: gpui::Div, pad_x: f32| -> AnyElement {
            let content = div()
                .w(px(chip_width))
                .h(px(chip_height))
                .flex_shrink_0()
                .px(px(pad_x))
                .rounded(px(chip_radius))
                .bg(rgba(chip_bg))
                .when(
                    widget_surface.background != SurfaceBackground::None,
                    |card| card.border_1().border_color(rgba(chip_bd)),
                )
                .when_some(system_colors, |card, (ink, base)| {
                    card.bg(c_rgba(base, 255)).border_color(c_rgba(ink, 255))
                })
                .when_some(
                    live_source.filter(|_| system_colors.is_none()),
                    |card, source| {
                        let mode = crate::dock::dynamic_island::live_ambient_mode(
                            Some(source),
                            &self.settings,
                            true,
                            crate::platform::win32::client_area_animations_enabled(),
                        );
                        let (veil, alpha) = widgets::live_scrim(dark_sky);
                        ambient_layers(
                            card.relative(),
                            source.palette,
                            mode,
                            crate::design::gpui_rgba(veil, (alpha * 255.0).round() as u8),
                        )
                    },
                )
                .when_some(sky, |card, sky| {
                    let border = self
                        .settings
                        .widget_border_color
                        .as_deref()
                        .and_then(crate::design::parse_hex_rgb)
                        .unwrap_or(sky.accent);
                    let base = if widget_surface.background == SurfaceBackground::TrueBlack {
                        (0, 0, 0)
                    } else {
                        crate::dock::dynamic_island::SurfaceAtmosphere::glass_base(dark_sky)
                    };
                    let stop = |rgb| {
                        c_rgba(
                            crate::widgets::media_ambient::composite_over(
                                rgb,
                                if dark_sky { 0.38 } else { 0.24 },
                                base,
                            ),
                            255,
                        )
                    };
                    card.border_color(c_rgba(border, 0x70))
                        .bg(gpui::linear_gradient(
                            120.0,
                            gpui::linear_color_stop(stop(sky.colors[0]), 0.0),
                            gpui::linear_color_stop(stop(sky.colors[2]), 1.0),
                        ))
                })
                .flex()
                .items_center()
                .gap(px(8.0))
                .overflow_hidden()
                .child(inner);
            content.into_any_element()
        };
        let chip = |inner: gpui::Div| chip_with_pad(inner, 8.0);
        let meter = |ratio: f32, col: (u8, u8, u8), bar_w: f32, height: f32| {
            let Some(fill_w) = preview_meter_fill_width(ratio, bar_w) else {
                return div()
                    .w(px(bar_w))
                    .text_size(px(fonts::scaled_size(9.0)))
                    .text_color(rgba(t.dock_preview_sub))
                    .overflow_hidden()
                    .child(loc::t("SystemDataUnavailable"))
                    .into_any_element();
            };
            div()
                .w(px(bar_w))
                .h(px(height))
                .rounded(px(height / 2.0))
                .bg(rgba(track_bg))
                .overflow_hidden()
                .child(
                    div()
                        .w(px(fill_w))
                        .h_full()
                        .rounded(px(height / 2.0))
                        .bg(c_rgba(col, 0xff)),
                )
                .into_any_element()
        };
        let mini_bar = |ratio, col, width| meter(ratio, col, width, 4.0);
        let storage_bar = |ratio, col, width| meter(ratio, col, width, 2.0);
        let quota_bar = |ratio: Option<f32>, col, width| match ratio {
            Some(value) => mini_bar(crate::design::remaining_quota_ratio(value), col, width),
            None => div()
                .w(px(width))
                .text_size(px(fonts::scaled_size(9.0)))
                .text_color(rgba(t.dock_preview_sub))
                .child("—")
                .into_any_element(),
        };

        let vdiv = || {
            div()
                .w(px(1.0))
                .h(px(18.0))
                .bg(rgba(t.separator))
                .flex_shrink_0()
        };
        let txt = |sz: f32, col: u32, text: String| {
            div()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(fonts::scaled_size(sz)))
                .text_color(rgba(col))
                .child(text)
        };
        let txt_w = |sz: f32, weight: gpui::FontWeight, col: u32, text: String| {
            txt(sz, col, text).font_weight(weight)
        };
        let hrow = |gap: f32| div().flex().items_center().gap(px(gap));
        let vcol = |gap: f32| div().flex().flex_col().gap(px(gap));
        let ink = system_colors
            .map(|(ink, _)| ink)
            .or_else(|| {
                sky.or(live_source.map(|s| s.palette))
                    .map(|_| crate::dock::dynamic_island::SurfaceAtmosphere::ink(dark_sky))
            })
            .map(|rgb| crate::design::gpui_rgba(rgb, 255));
        let fg = ink.unwrap_or(t.dock_preview_fg);
        let sub = ink.unwrap_or(t.dock_preview_sub);
        let live_logo = |platform: widgets::LivePlatform, color| {
            let brand = system_colors.map_or(color, |(ink, _)| ink);
            div().size(px(16.0)).flex_shrink_0().when_some(
                crate::design::brand_paths::brand_path_data(platform.brand_id())
                    .and_then(|path| path_data_canvas(path, brand, 16.0)),
                gpui::ParentElement::child,
            )
        };
        let icon_well = |icon_node: AnyElement, accent_rgb: (u8, u8, u8)| -> gpui::Div {
            let fill = crate::design::gpui_rgba(accent_rgb, if is_dark { 0x29 } else { 0x20 });
            let stroke = crate::design::gpui_rgba(accent_rgb, if is_dark { 0x52 } else { 0x40 });
            div()
                .size(px(22.0))
                .flex_shrink_0()
                .rounded(px(6.0))
                .bg(rgba(fill))
                .border_1()
                .border_color(rgba(stroke))
                .flex()
                .items_center()
                .justify_center()
                .child(icon_node)
        };
        match spec {
            WidgetChipSpec::WorldClock { time, .. } => render_preview_variant(|| {
                let core = time.split_whitespace().next().unwrap_or(&time).trim();
                let (h, m) = core.split_once(':').unwrap_or(("14", "12"));
                let hh: String = format!(
                    "{:0>2}",
                    h.chars().filter(char::is_ascii_digit).collect::<String>()
                );
                let mm: String = format!(
                    "{:0>2}",
                    m.chars().filter(char::is_ascii_digit).collect::<String>()
                );
                let tile_bg = if is_dark { 0xffffff1c } else { 0x0f141e18 };
                let hinge_bg = if is_dark { 0x0f1013e0 } else { 0xeceef1e0 };
                let flip_digit = |d: char| {
                    div()
                        .relative()
                        .w(px(14.0))
                        .h(px(22.0))
                        .rounded(px(4.0))
                        .bg(rgba(tile_bg))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(txt_w(13.0, gpui::FontWeight::SEMIBOLD, fg, d.to_string()))
                        .child(
                            div()
                                .absolute()
                                .left_0()
                                .right_0()
                                .top(px(11.0))
                                .h(px(1.0))
                                .bg(rgba(hinge_bg)),
                        )
                };
                let mut row = hrow(2.0).w_full().justify_center();
                for (i, d) in hh.chars().chain(mm.chars()).take(4).enumerate() {
                    if i == 2 {
                        row = row.child(
                            div()
                                .w(px(6.0))
                                .flex()
                                .flex_col()
                                .items_center()
                                .justify_center()
                                .gap(px(4.0))
                                .child(div().size(px(2.2)).rounded_full().bg(rgba(sub)))
                                .child(div().size(px(2.2)).rounded_full().bg(rgba(sub))),
                        );
                    }
                    row = row.child(flip_digit(d));
                }
                chip_with_pad(row, 6.0)
            }),
            WidgetChipSpec::Awake {
                mood,
                label,
                remaining,
                ..
            } => render_preview_variant(|| {
                let active = mood.is_active();
                let icon_col = if active {
                    crate::design::gpui_rgba(pal.warning, 0xff)
                } else {
                    sub
                };
                let text = remaining.unwrap_or(label);
                let switch_bg = if active {
                    crate::design::gpui_rgba(pal.success, 0xff)
                } else {
                    track_bg
                };
                let switch = div()
                    .w(px(24.0))
                    .h(px(14.0))
                    .rounded(px(7.0))
                    .bg(rgba(switch_bg))
                    .flex()
                    .items_center()
                    .px(px(2.0))
                    .when(active, gpui::Styled::justify_end)
                    .flex_shrink_0()
                    .child(div().size(px(10.0)).rounded_full().bg(rgba(0xffffffff)));
                chip(
                    hrow(7.0)
                        .w_full()
                        .min_w_0()
                        .child(icon_glyph(
                            crate::widgets::awake::AWAKE_GLYPH_STR,
                            14.0,
                            icon_col,
                        ))
                        .child(
                            txt_w(
                                12.0,
                                gpui::FontWeight::SEMIBOLD,
                                if active { fg } else { sub },
                                text,
                            )
                            .flex_1()
                            .min_w_0(),
                        )
                        .child(switch),
                )
            }),
            WidgetChipSpec::Clock {
                layout,
                time,
                date,
                weekday,
                ..
            } => render_preview_variant(|| {
                let show_weekday =
                    !weekday.is_empty() && !clock_weekday_is_redundant(&date, &weekday);
                let stacked = layout == settings::ClockDateLayout::Below || chip_width < 126.0;
                if date.is_empty() {
                    chip(
                        hrow(6.0)
                            .w_full()
                            .justify_center()
                            .when(chip_width >= 106.0, |row| {
                                row.child(icon_glyph("\u{E823}", 13.0, sub))
                            })
                            .child(txt_w(14.0, gpui::FontWeight::BOLD, fg, time)),
                    )
                } else if stacked {
                    chip(
                        hrow(6.0)
                            .when(chip_width >= 106.0, |row| {
                                row.child(icon_glyph("\u{E823}", 13.0, sub))
                            })
                            .child(
                                vcol(0.0)
                                    .flex_1()
                                    .min_w_0()
                                    .child(txt_w(13.0, gpui::FontWeight::BOLD, fg, time))
                                    .child(txt(9.5, sub, date)),
                            ),
                    )
                } else {
                    let row = hrow(6.0).child(icon_glyph("\u{E823}", 13.0, sub));
                    let time_label = txt_w(14.0, gpui::FontWeight::BOLD, fg, time);
                    let date_column = vcol(0.0)
                        .flex_1()
                        .min_w_0()
                        .child(txt_w(12.0, gpui::FontWeight::SEMIBOLD, fg, date))
                        .when(show_weekday, |col| col.child(txt(10.0, sub, weekday)));
                    chip(if layout == settings::ClockDateLayout::DateFirst {
                        row.child(date_column).child(vdiv()).child(time_label)
                    } else {
                        row.child(time_label).child(vdiv()).child(date_column)
                    })
                }
            }),
            WidgetChipSpec::Weather {
                available,
                icon_only,
                icon_color,
                kind,
                temp,
                place,
                condition,
                today_range,
                ..
            } => render_preview_variant(|| {
                if !available {
                    chip(
                        txt(11.0, sub, condition)
                            .whitespace_nowrap()
                            .overflow_hidden(),
                    )
                } else {
                    let show_range = !icon_only
                        && today_range.is_some()
                        && widgets::weather_show_range(chip_width);
                    let temp_size = if show_range { 18.0 } else { 15.0 };
                    let mut row = hrow(7.0)
                        .min_w_0()
                        .child(icon_glyph(
                            match kind {
                                crate::widgets::WeatherKind::Storm => "\u{E945}",
                                crate::widgets::WeatherKind::Snow => "\u{E9CA}",
                                crate::widgets::WeatherKind::Rain => "\u{EB42}",
                                crate::widgets::WeatherKind::Cloudy => "\u{E753}",
                                crate::widgets::WeatherKind::Clear if !sample && scene.is_some_and(crate::dock::dynamic_island::SurfaceAtmosphere::is_clear_night) => "\u{E708}",
                                crate::widgets::WeatherKind::Clear => "\u{E706}",
                            },
                            15.0,
                            crate::design::gpui_rgba(
                                system_colors.map_or_else(
                                    || {
                                        if dark_sky != is_dark {
                                            crate::widgets::weather_icon_color(kind, dark_sky)
                                        } else {
                                            icon_color
                                        }
                                    },
                                    |(ink, _)| ink,
                                ),
                                0xff,
                            ),
                        ))
                        .child(
                            txt_w(temp_size, gpui::FontWeight::BOLD, fg, temp)
                                .whitespace_nowrap()
                                .flex_shrink_0(),
                        )
                        .when(icon_only, |row| row.w_full().justify_center())
                        .when(!icon_only, |row| {
                            row.child(
                                vcol(0.0)
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .child(
                                        txt_w(10.0, gpui::FontWeight::SEMIBOLD, fg, place)
                                            .whitespace_nowrap()
                                            .overflow_hidden(),
                                    )
                                    .child(
                                        txt(9.0, sub, condition)
                                            .whitespace_nowrap()
                                            .overflow_hidden(),
                                    ),
                            )
                        });
                    if let Some(range) = today_range.filter(|_| show_range) {
                        // Secondary info: extra breathing room around the divider and muted
                        // high/low so the current temperature + city stay the focal point.
                        row = row.child(vdiv().mx(px(4.0))).child(
                            vcol(0.0)
                                .flex_shrink_0()
                                .opacity(0.85)
                                .child(txt(9.0, sub, loc::t("Today")))
                                .child(
                                    txt_w(10.0, gpui::FontWeight::MEDIUM, sub, range)
                                        .whitespace_nowrap(),
                                ),
                        );
                    }
                    chip(row)
                }
            }),
            WidgetChipSpec::Currency {
                pair,
                rate,
                change,
                change_positive,
                status,
                stale,
            } => render_preview_variant(|| {
                let badge_col =
                    crate::design::brand_paths::currency_brand_color(&pair).unwrap_or(pal.accent);
                let sym_char = match pair.split('/').next().unwrap_or(&pair) {
                    "USD" | "CAD" | "AUD" => "$",
                    "EUR" => "€",
                    "GBP" => "£",
                    "TRY" => "₺",
                    "JPY" | "CNY" => "¥",
                    _ => "$",
                };
                let badge = div()
                    .size(px(16.0))
                    .rounded_full()
                    .bg(c_rgba(badge_col, 0xff))
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_shrink_0()
                    .child(txt_w(
                        9.5,
                        gpui::FontWeight::BOLD,
                        0xffffffff,
                        sym_char.to_owned(),
                    ));
                let delta_str = if stale { Some(status.clone()) } else { change };
                let delta_col = if stale {
                    crate::design::gpui_rgba(pal.warning, 0xff)
                } else if change_positive {
                    crate::design::gpui_rgba(pal.success, 0xff)
                } else {
                    crate::design::gpui_rgba(pal.danger, 0xff)
                };
                chip(
                    hrow(6.0)
                        .w_full()
                        .min_w_0()
                        .child(badge)
                        .child(txt_w(11.5, gpui::FontWeight::SEMIBOLD, fg, pair).flex_shrink_0())
                        .child(txt(11.5, fg, rate.unwrap_or(status)).flex_1().min_w_0())
                        .when_some(delta_str.filter(|d| !d.is_empty()), |row, d| {
                            row.child(
                                txt_w(10.5, gpui::FontWeight::SEMIBOLD, delta_col, d)
                                    .flex_shrink_0(),
                            )
                        }),
                )
            }),
            WidgetChipSpec::Crypto {
                symbol,
                price,
                change,
                change_positive,
                stale,
                status,
                ..
            } => render_preview_variant(|| {
                let badge_col =
                    crate::design::brand_paths::crypto_brand_color(&symbol).unwrap_or(pal.accent);
                let monogram = match symbol.as_str() {
                    "BTC" => "₿".to_owned(),
                    "ETH" => "Ξ".to_owned(),
                    _ => symbol.chars().next().unwrap_or('C').to_string(),
                };
                let badge = div()
                    .size(px(16.0))
                    .rounded_full()
                    .bg(c_rgba(badge_col, 0xff))
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_shrink_0()
                    .child(txt_w(9.5, gpui::FontWeight::BOLD, 0xffffffff, monogram));
                let delta_col = if stale {
                    crate::design::gpui_rgba(pal.warning, 0xff)
                } else if change_positive {
                    crate::design::gpui_rgba(pal.success, 0xff)
                } else {
                    crate::design::gpui_rgba(pal.danger, 0xff)
                };
                chip(
                    hrow(6.0)
                        .w_full()
                        .min_w_0()
                        .child(badge)
                        .child(txt_w(11.5, gpui::FontWeight::SEMIBOLD, fg, symbol).flex_shrink_0())
                        .child(txt(11.5, fg, price.unwrap_or(status)).flex_1().min_w_0())
                        .when_some(change.filter(|d| !d.is_empty()), |row, d| {
                            row.child(
                                txt_w(10.5, gpui::FontWeight::SEMIBOLD, delta_col, d)
                                    .flex_shrink_0(),
                            )
                        }),
                )
            }),
            WidgetChipSpec::StockMarket {
                symbol,
                price,
                change,
                change_positive,
                stale,
                status,
                ..
            } => render_preview_variant(|| {
                let badge_col =
                    crate::design::brand_paths::stock_brand_color(&symbol).unwrap_or(pal.accent);
                let monogram: String = symbol.chars().take(1).collect();
                let badge = div()
                    .size(px(16.0))
                    .rounded(px(4.0))
                    .bg(c_rgba(badge_col, 0xff))
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_shrink_0()
                    .child(txt_w(
                        9.0,
                        gpui::FontWeight::BOLD,
                        if symbol == "AAPL" {
                            0x15171cff
                        } else {
                            0xffffffff
                        },
                        monogram,
                    ));
                let delta_col = if stale {
                    crate::design::gpui_rgba(pal.warning, 0xff)
                } else if change_positive {
                    crate::design::gpui_rgba(pal.success, 0xff)
                } else {
                    crate::design::gpui_rgba(pal.danger, 0xff)
                };
                chip(
                    hrow(6.0)
                        .w_full()
                        .min_w_0()
                        .child(badge)
                        .child(txt_w(11.5, gpui::FontWeight::SEMIBOLD, fg, symbol).flex_shrink_0())
                        .child(txt(11.5, fg, price.unwrap_or(status)).flex_1().min_w_0())
                        .when_some(change.filter(|d| !d.is_empty()), |row, d| {
                            row.child(
                                txt_w(10.5, gpui::FontWeight::SEMIBOLD, delta_col, d)
                                    .flex_shrink_0(),
                            )
                        }),
                )
            }),
            WidgetChipSpec::Prayer {
                available,
                period: _,
                next_name,
                next_time,
                countdown,
                city,
                status,
            } => render_preview_variant(|| {
                if !available {
                    chip(txt(11.0, sub, status.clone().unwrap_or_default()))
                } else if chip_width < 120.0 {
                    // Compact single-line time layout matching native D2D (`paint.rs`).
                    chip(
                        hrow(6.0)
                            .w_full()
                            .justify_center()
                            .child(icon_glyph("\u{E708}", 13.0, sub))
                            .child(txt_w(12.0, gpui::FontWeight::BOLD, fg, next_time)),
                    )
                } else {
                    let primary = if next_name.is_empty() {
                        next_time.clone()
                    } else {
                        format!("{next_name} · {next_time}")
                    };
                    let secondary = countdown.clone().unwrap_or_else(|| city.clone());
                    chip(
                        hrow(7.0).child(icon_glyph("\u{E708}", 13.0, sub)).child(
                            vcol(0.0)
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .child(txt_w(11.0, gpui::FontWeight::SEMIBOLD, fg, primary))
                                .child(txt(9.0, sub, secondary)),
                        ),
                    )
                }
            }),
            WidgetChipSpec::Markets {
                available,
                trend,
                symbol,
                price,
                delta,
                status,
            } => render_preview_variant(|| {
                use widgets::telemetry::MarketTrend;
                let badge_col = crate::design::brand_paths::crypto_brand_color(&symbol)
                    .or_else(|| crate::design::brand_paths::currency_brand_color(&symbol))
                    .unwrap_or(pal.accent);
                let monogram = match symbol.as_str() {
                    "BTC" => "₿".to_owned(),
                    "ETH" => "Ξ".to_owned(),
                    "USD/TRY" => "$".to_owned(),
                    "EUR/TRY" => "€".to_owned(),
                    _ => symbol.chars().next().unwrap_or('M').to_string(),
                };
                let badge = div()
                    .size(px(16.0))
                    .rounded_full()
                    .bg(c_rgba(badge_col, 0xff))
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_shrink_0()
                    .child(txt_w(9.5, gpui::FontWeight::BOLD, 0xffffffff, monogram));
                if !available {
                    chip(
                        hrow(6.0)
                            .child(badge)
                            .child(txt(11.0, sub, status.unwrap_or(symbol))),
                    )
                } else {
                    let delta_col = match trend {
                        MarketTrend::Bullish => crate::design::gpui_rgba(pal.success, 0xff),
                        MarketTrend::Bearish => crate::design::gpui_rgba(pal.danger, 0xff),
                        MarketTrend::Flat => sub,
                    };
                    chip(
                        hrow(6.0)
                            .w_full()
                            .min_w_0()
                            .child(badge)
                            .child(
                                txt_w(11.5, gpui::FontWeight::SEMIBOLD, fg, symbol).flex_shrink_0(),
                            )
                            .child(txt(11.5, fg, price).flex_1().min_w_0())
                            .when(!delta.is_empty(), |row| {
                                row.child(
                                    txt_w(10.5, gpui::FontWeight::SEMIBOLD, delta_col, delta)
                                        .flex_shrink_0(),
                                )
                            }),
                    )
                }
            }),
            WidgetChipSpec::DayProgress {
                ratio,
                percent,
                unit,
            } => render_preview_variant(|| {
                let short_label = unit.split(" · ").next().unwrap_or(&unit).trim().to_owned();
                let lit = (ratio.clamp(0.0, 1.0) * 10.0).round() as usize;
                let mut segs = hrow(2.0).flex_shrink_0();
                for i in 0..10 {
                    segs = segs.child(div().w(px(4.0)).h(px(11.0)).rounded(px(1.5)).bg(rgba(
                        if i < lit {
                            crate::design::gpui_rgba(pal.accent, 0xff)
                        } else {
                            track_bg
                        },
                    )));
                }
                chip(
                    hrow(5.0)
                        .w_full()
                        .justify_center()
                        .child(txt(10.5, sub, short_label).flex_shrink_0())
                        .child(txt_w(12.0, gpui::FontWeight::SEMIBOLD, fg, percent).flex_shrink_0())
                        .child(segs),
                )
            }),
            WidgetChipSpec::Timed {
                is_focus,
                running: _,
                text,
            } => render_preview_variant(|| {
                let (glyph, glyph_col) = if is_focus {
                    (
                        "\u{E7C8}",
                        crate::design::gpui_rgba((0xd4, 0x54, 0x3b), 0xff),
                    )
                } else if id == "countdown" {
                    ("\u{EA8F}", sub)
                } else {
                    ("\u{E916}", sub)
                };
                chip(
                    hrow(7.0)
                        .w_full()
                        .justify_center()
                        .child(icon_glyph(glyph, 14.0, glyph_col))
                        .child(txt_w(12.5, gpui::FontWeight::SEMIBOLD, fg, text)),
                )
            }),
            WidgetChipSpec::SystemStats { columns } => render_preview_variant(|| {
                if columns.is_empty() {
                    chip(txt(11.0, sub, "—".to_owned()))
                } else {
                    let warm_col = if is_dark {
                        crate::design::gpui_rgba(pal.warning, 0xff)
                    } else {
                        0xb45309ff
                    };
                    let shown = columns.len().min(4);
                    let layout = widgets::stats_column_layout(chip_width / fit_scale, shown);
                    let metrics =
                        widgets::stats_row_layout(chip_height / fit_scale, fonts::scaled_size(1.0));
                    let scaled = |dips: f32| px(dips * fit_scale);
                    let border_inset = if widget_surface.background == SurfaceBackground::None {
                        0.0
                    } else {
                        1.0
                    };
                    let divider = layout.gap >= 1.0;
                    let column_gap = if divider {
                        (layout.gap - 1.0) * 0.5
                    } else {
                        layout.gap
                    } * fit_scale;
                    let stat_text = |size: f32, height: f32, weight, color, text| {
                        txt_w(size, weight, color, text)
                            .text_size(scaled(size))
                            .line_height(scaled(height))
                            .h(scaled(height))
                            .w(scaled(layout.text_width))
                            .flex_shrink_0()
                    };
                    let mut row = hrow(column_gap).h_full();
                    for (idx, col) in columns.into_iter().take(shown).enumerate() {
                        if idx > 0 && divider {
                            row = row.child(vdiv().w(scaled(1.0)).h(scaled(metrics.divider_h)));
                        }
                        let fill_w = layout.column_width * col.ratio.clamp(0.0, 1.0);
                        row = row.child(
                            vcol(0.0)
                                .h_full()
                                .w(scaled(layout.column_width))
                                .flex_shrink_0()
                                .pt(px((metrics.label_top * fit_scale - border_inset).max(0.0)))
                                .child(stat_text(
                                    metrics.label_size,
                                    metrics.label_bottom - metrics.label_top,
                                    gpui::FontWeight::MEDIUM,
                                    sub,
                                    col.label,
                                ))
                                .child(
                                    stat_text(
                                        metrics.value_size,
                                        metrics.value_bottom - metrics.value_top,
                                        gpui::FontWeight::SEMIBOLD,
                                        if col.warm_text { warm_col } else { fg },
                                        col.value_text,
                                    )
                                    .mt(scaled(metrics.value_top - metrics.label_bottom)),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .mt(scaled(metrics.bar_y - metrics.value_bottom))
                                        .h(scaled(metrics.bar_h))
                                        .flex_shrink_0()
                                        .rounded(scaled(metrics.bar_h / 2.0))
                                        .bg(rgba(track_bg))
                                        .overflow_hidden()
                                        .child(
                                            div()
                                                .w(scaled(fill_w))
                                                .h_full()
                                                .rounded(scaled(metrics.bar_h / 2.0))
                                                .bg(c_rgba(col.bar_color, 0xff)),
                                        ),
                                ),
                        );
                    }
                    chip_with_pad(row, (layout.pad_x * fit_scale - border_inset).max(0.0))
                }
            }),
            WidgetChipSpec::NetSpeed {
                down,
                up,
                down_history,
                up_history,
                compact,
            } => render_preview_variant(|| {
                let down_col: (u8, u8, u8) = (0x22, 0xc5, 0x5e);
                let up_col: (u8, u8, u8) = (0xec, 0x48, 0x99);
                let speed_line = |glyph: &'static str, tint: (u8, u8, u8), raw: &str| {
                    let (num, unit) = raw.rsplit_once(' ').map_or_else(
                        || (raw.to_owned(), String::new()),
                        |(n, u)| (n.to_owned(), u.to_owned()),
                    );
                    let num_w = crate::dock::dcomp::compact_netspeed_number_width(
                        chip_width,
                        fonts::scaled_size(30.0),
                    );
                    hrow(if compact { 2.0 } else { 4.0 })
                        .child(
                            icon_glyph(glyph, 9.0, crate::design::gpui_rgba(tint, 0xff))
                                .when(compact, |icon| icon.w(px(10.5))),
                        )
                        .child(txt_w(11.0, gpui::FontWeight::SEMIBOLD, fg, num).when(
                            compact,
                            |number| {
                                number
                                    .w(px(num_w))
                                    .flex_shrink_0()
                                    .text_align(gpui::TextAlign::Right)
                            },
                        ))
                        .child(txt(9.5, sub, unit))
                };
                let lane_bg = if is_dark { 0xffff_ff0c } else { 0x0000_000a };
                let chart_lane = |samples: Vec<f32>, col: (u8, u8, u8)| {
                    div()
                        .w(px(38.0))
                        .h(px(11.0))
                        .px(px(1.5))
                        .py(px(1.0))
                        .rounded(px(3.0))
                        .bg(rgba(lane_bg))
                        .flex()
                        .items_end()
                        .gap(px(1.5))
                        .children(samples.into_iter().take(10).map(|v| {
                            let bh = 9.0 * v.clamp(0.0, 1.0);
                            div()
                                .flex_1()
                                .h(px(bh))
                                .rounded_t(px(1.0))
                                .bg(c_rgba(col, 0xd8))
                        }))
                };
                let speed_rows = vcol(2.0)
                    .child(speed_line("\u{E74A}", up_col, &up))
                    .child(speed_line("\u{E74B}", down_col, &down));
                if compact {
                    chip(hrow(8.0).child(speed_rows))
                } else {
                    let stacked_charts = vcol(2.5)
                        .child(chart_lane(up_history, up_col))
                        .child(chart_lane(down_history, down_col));
                    chip(
                        hrow(8.0)
                            .child(stacked_charts)
                            .child(vdiv())
                            .child(speed_rows),
                    )
                }
            }),
            WidgetChipSpec::BatteryLiquid {
                present,
                percent,
                charging,
                ..
            } => render_preview_variant(|| {
                if !present {
                    chip(
                        hrow(6.0)
                            .child(icon_glyph("\u{E850}", 14.0, sub))
                            .child(txt(11.0, sub, "—".to_owned())),
                    )
                } else {
                    let ratio = (percent as f32 / 100.0).clamp(0.04, 1.0);
                    let fill_col = if percent <= 25 {
                        (0xec, 0x5e, 0x6c)
                    } else if percent <= 50 {
                        (0xf2, 0xb8, 0x4e)
                    } else {
                        (0x34, 0xbf, 0xa3)
                    };
                    let chamber_bg = if is_dark { 0x0000_0048 } else { 0x1818_1b16 };
                    let chamber_bd = if is_dark { 0xffff_ff1f } else { 0x1818_1b1a };
                    let nub_bg = if percent >= 98 {
                        crate::design::gpui_rgba(fill_col, 0xf2)
                    } else if is_dark {
                        0xffff_ff3d
                    } else {
                        0x1818_1b38
                    };
                    let battery_w = chip_width.max(64.0);
                    let chamber_w = (battery_w - 14.0).max(40.0);
                    let fill_w = (chamber_w * ratio).round();
                    let text_col = if !is_dark && percent < 50 {
                        t.text_primary
                    } else {
                        0xffff_ffff
                    };
                    div()
                        .w(px(battery_w))
                        .h(px(chip_height))
                        .p(px(4.0))
                        .rounded(px(12.0))
                        .bg(rgba(chip_bg))
                        .border_1()
                        .border_color(rgba(chip_bd))
                        .flex()
                        .items_center()
                        .gap(px(2.0))
                        .child(
                            div()
                                .relative()
                                .w(px(chamber_w))
                                .h_full()
                                .rounded(px(8.0))
                                .bg(rgba(chamber_bg))
                                .border_1()
                                .border_color(rgba(chamber_bd))
                                .overflow_hidden()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    div()
                                        .absolute()
                                        .left_0()
                                        .top_0()
                                        .bottom_0()
                                        .w(px(fill_w))
                                        .bg(c_rgba(fill_col, 0xf2)),
                                )
                                .child(
                                    hrow(3.0)
                                        .relative()
                                        .when(charging, |row| {
                                            row.child(icon_glyph("\u{E945}", 11.0, text_col))
                                        })
                                        .child(txt_w(
                                            13.0,
                                            gpui::FontWeight::SEMIBOLD,
                                            text_col,
                                            loc::t_fmt("OpacityPercent", &[&percent.to_string()]),
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .w(px(2.5))
                                .h(px(12.0))
                                .rounded(px(1.5))
                                .bg(rgba(nub_bg)),
                        )
                        .into_any_element()
                }
            }),
            WidgetChipSpec::Bluetooth { devices } => chip(
                hrow(8.0)
                    .when(devices.is_empty(), |row| {
                        row.child(txt(11.0, sub, "—".to_owned()))
                    })
                    .children(
                        devices
                            .into_iter()
                            .take(crate::widgets::BLUETOOTH_MAX_TILES)
                            .enumerate()
                            .map(|(i, (kind, pct, low, full))| {
                                let val_col = if low {
                                    crate::design::gpui_rgba(pal.warning, 0xff)
                                } else if full {
                                    0x34d399ff
                                } else {
                                    fg
                                };
                                hrow(5.0)
                                    .when(i > 0, |el| el.child(vdiv()))
                                    .child(icon_glyph(kind.fluent_glyph(), 13.0, sub))
                                    .child(txt_w(
                                        11.0,
                                        gpui::FontWeight::SEMIBOLD,
                                        val_col,
                                        loc::t_fmt("OpacityPercent", &[&pct.to_string()]),
                                    ))
                            }),
                    ),
            ),
            WidgetChipSpec::Storage { drives } => render_preview_variant(|| {
                let shown = drives.len().min(3);
                if shown == 0 {
                    chip(
                        div()
                            .text_size(px(fonts::scaled_size(10.0)))
                            .text_color(rgba(t.dock_preview_sub))
                            .child("—"),
                    )
                } else {
                    let gap = 8.0;
                    let segment_width =
                        ((chip_width - 16.0 - gap * (shown.saturating_sub(1) as f32))
                            / shown as f32)
                            .max(40.0);
                    chip(div().h_full().flex().items_center().gap(px(0.0)).children(
                        drives.into_iter().take(3).enumerate().map(
                            |(index, (letter, capacity))| {
                                let ratio = if sample {
                                    Some(if index == 0 {
                                        156.0 / 256.0
                                    } else {
                                        210.0 / 512.0
                                    })
                                } else {
                                    widgets::chip_storage_ratio(&letter)
                                };
                                let pct = ratio.map(|r| (r * 100.0).round() as u32);
                                let bar_color = match pct {
                                    Some(used) if used >= 90 => pal.danger,
                                    Some(used) if used >= 75 => pal.warning,
                                    _ => pal.accent,
                                };
                                let pct_label =
                                    pct.map_or_else(|| "—".to_owned(), widgets::format_percent);
                                let mut segment = div()
                                    .w(px(segment_width))
                                    .h_full()
                                    .flex_shrink_0()
                                    .flex()
                                    .flex_col()
                                    .justify_center()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .w_full()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .child(txt_w(10.5, gpui::FontWeight::BOLD, fg, letter))
                                            .child(txt_w(
                                                9.5,
                                                gpui::FontWeight::SEMIBOLD,
                                                sub,
                                                pct_label,
                                            )),
                                    )
                                    .when(!capacity.is_empty(), |seg| {
                                        seg.child(txt(9.0, sub, capacity).w_full())
                                    });
                                if let Some(ratio) = ratio {
                                    segment = segment.child(storage_bar(
                                        ratio,
                                        bar_color,
                                        (segment_width - 4.0).max(20.0),
                                    ));
                                }
                                if index == 0 {
                                    segment
                                } else {
                                    hrow(4.0).h_full().child(vdiv()).child(segment)
                                }
                            },
                        ),
                    ))
                }
            }),
            WidgetChipSpec::Media {
                title,
                artist,
                position_text,
                duration_text,
                progress,
                ..
            } => render_preview_variant(|| {
                // Use live cover palette when playing, or extract from the deterministic sample
                // artwork buffer through the exact same `extract_ambient_palette` algorithm.
                let live_palette = (!sample)
                    .then(|| self.widget_runtime.media_ambient_palette())
                    .flatten();
                let preview_palette = live_palette.or_else(|| {
                    let art = widgets::media_ambient::sample_preview_artwork();
                    widgets::media_ambient::extract_ambient_palette(art.0, art.1, &art.2)
                });
                let os_animations = crate::platform::win32::client_area_animations_enabled();
                let playing_preview = if sample {
                    true
                } else {
                    self.widget_runtime.is_media_playing()
                };
                let ambient_mode = widgets::media_ambient::resolve_ambient_mode(
                    &self.settings,
                    widgets::media_ambient::AmbientModeInput {
                        has_palette: preview_palette.is_some(),
                        playing: playing_preview,
                        os_animations,
                        visible: true,
                    },
                );
                let accent_rgb = if ambient_mode.is_active() {
                    preview_palette.map_or(pal.accent, |p| p.accent)
                } else {
                    pal.accent
                };
                let media_w = chip_width;
                let art_sz = (chip_height - 20.0).clamp(16.0, 28.0);
                let (scrim_rgb, scrim_alpha) =
                    widgets::media_ambient::adaptive_scrim_for_foreground(pal.text_primary);
                let scrim_bg = crate::design::gpui_rgba(
                    scrim_rgb,
                    (scrim_alpha * 255.0).round().clamp(0.0, 255.0) as u8,
                );
                let has_timeline = !position_text.is_empty() && !duration_text.is_empty();
                let is_live = !position_text.is_empty() && duration_text.is_empty();

                let mut card = div()
                    .relative()
                    .w(px(media_w))
                    .h(px(chip_height))
                    .flex_shrink_0()
                    .rounded(px(chip_radius))
                    .bg(rgba(chip_bg))
                    .when(widget_surface.background != SurfaceBackground::None, |c| {
                        c.border_1().border_color(rgba(chip_bd))
                    })
                    .overflow_hidden();

                if let Some(palette) = preview_palette
                    && ambient_mode.is_active()
                {
                    card = ambient_layers(card, palette, ambient_mode, scrim_bg);
                }

                // Foreground matches the live dock Media chip: album art, title/artist, transport
                // controls on the upper band and a full-width dynamic progress row on the bottom.
                let art_box = div()
                    .size(px(art_sz))
                    .flex_shrink_0()
                    .rounded(px(6.0))
                    .bg(c_rgba(
                        preview_palette.map_or(pal.accent, |p| p.colors[0]),
                        0xe6,
                    ))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon_glyph(
                        "\u{E8D6}",
                        (art_sz * 0.5).clamp(10.0, 14.0),
                        0xffff_ffff,
                    ));

                let top_row = div()
                    .w_full()
                    .flex_1()
                    .flex()
                    .items_center()
                    .gap(px(7.0))
                    .overflow_hidden()
                    .child(art_box)
                    .child(
                        vcol(0.0)
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .child(
                                txt_w(10.5, gpui::FontWeight::SEMIBOLD, fg, title)
                                    .whitespace_nowrap()
                                    .overflow_hidden(),
                            )
                            .when(!artist.is_empty(), |col| {
                                col.child(
                                    txt(9.0, sub, artist).whitespace_nowrap().overflow_hidden(),
                                )
                            }),
                    )
                    .child(
                        hrow(4.0)
                            .flex_shrink_0()
                            .child(icon_glyph("\u{E892}", 10.0, fg))
                            .child(
                                div()
                                    .size(px(20.0))
                                    .rounded(px(6.0))
                                    .bg(c_rgba(accent_rgb, 0x38))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icon_glyph(
                                        if playing_preview {
                                            "\u{E769}"
                                        } else {
                                            "\u{E768}"
                                        },
                                        10.5,
                                        crate::design::gpui_rgba(accent_rgb, 0xff),
                                    )),
                            )
                            .child(icon_glyph("\u{E893}", 10.0, fg)),
                    );

                let mut foreground = div()
                    .relative()
                    .w_full()
                    .h_full()
                    .px(px(8.0))
                    .py(px(3.0))
                    .flex()
                    .flex_col()
                    .justify_between()
                    .child(top_row);

                if has_timeline {
                    let bar_pct = (progress.clamp(0.0, 1.0) * 100.0).round();
                    foreground = foreground.child(
                        div()
                            .w_full()
                            .h(px(11.0))
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .child(txt(8.5, sub, position_text).flex_shrink_0())
                            .child(
                                div()
                                    .flex_1()
                                    .h(px(2.5))
                                    .rounded(px(1.25))
                                    .bg(rgba(track_bg))
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .w(gpui::relative(bar_pct / 100.0))
                                            .h_full()
                                            .rounded(px(1.25))
                                            .bg(c_rgba(accent_rgb, 0xff)),
                                    ),
                            )
                            .child(txt(8.5, sub, duration_text).flex_shrink_0()),
                    );
                } else if is_live {
                    foreground = foreground.child(
                        hrow(4.0)
                            .h(px(11.0))
                            .child(
                                div()
                                    .size(px(5.0))
                                    .rounded(px(2.5))
                                    .bg(c_rgba(pal.danger, 0xf2)),
                            )
                            .child(txt(8.5, sub, position_text)),
                    );
                }

                card.child(foreground).into_any_element()
            }),
            WidgetChipSpec::Audio { volume, muted } => render_preview_variant(|| {
                let silent = muted || volume == 0;
                let glyph = if silent {
                    "\u{E74F}"
                } else if volume < 50 {
                    "\u{E993}"
                } else {
                    "\u{E995}"
                };
                let display_pct = if muted { 0 } else { volume };
                let col = if silent { sub } else { fg };
                chip(hrow(6.0).child(icon_glyph(glyph, 13.0, col)).child(txt_w(
                    12.0,
                    gpui::FontWeight::SEMIBOLD,
                    col,
                    loc::t_fmt("OpacityPercent", &[&display_pct.to_string()]),
                )))
            }),
            WidgetChipSpec::Brightness {
                percent,
                monitor_count,
                linked,
                show_percent,
            } => render_preview_variant(|| {
                let supported = percent.is_some();
                let warm_sun = if is_dark {
                    (0xe3, 0xa3, 0x36)
                } else {
                    (0xc2, 0x84, 0x1a)
                };
                let icon_col = if !supported {
                    sub
                } else if linked && monitor_count > 1 {
                    crate::design::gpui_rgba(pal.widget_accent, 0xff)
                } else {
                    crate::design::gpui_rgba(warm_sun, 0xff)
                };
                if show_percent {
                    let text = percent.map_or_else(
                        || "—".to_owned(),
                        |p| loc::t_fmt("OpacityPercent", &[&p.to_string()]),
                    );
                    let ratio = percent.map_or(0.0, |p| f32::from(p) / 100.0);
                    chip(
                        hrow(7.0)
                            .w_full()
                            .min_w_0()
                            .child(icon_glyph("\u{E706}", 14.0, icon_col))
                            .when(chip_width >= 96.0, |row| {
                                row.child(meter(ratio, warm_sun, 52.0, 5.0))
                            })
                            .child(txt(11.0, sub, text).flex_shrink_0()),
                    )
                } else {
                    chip(
                        div()
                            .w_full()
                            .h_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon_glyph("\u{E706}", 14.0, icon_col)),
                    )
                }
            }),
            WidgetChipSpec::QuickSettings { pills } => render_preview_variant(|| {
                let (wifi_glyph, wifi_on) = pills[0].clone();
                let (bt_glyph, bt_on) = pills[1].clone();
                let (night_glyph, night_on) = pills[2].clone();
                let accent = crate::design::gpui_rgba(pal.accent, 255);
                let accent_soft =
                    crate::design::gpui_rgba(pal.accent, if is_dark { 40 } else { 30 });
                let outer_bg = if is_dark { 0xffffff0e } else { 0x00000008 };
                let outer_bd = if is_dark { 0xffffff16 } else { 0x00000010 };
                let circle_bg = if is_dark { 0xffffff10 } else { 0x00000009 };
                let icon_color = |on: bool| {
                    if on {
                        accent
                    } else if is_dark {
                        0xf4f4f58c
                    } else {
                        0x18181b8c
                    }
                };
                let split = |glyph: String, on: bool| {
                    div()
                        .flex()
                        .items_center()
                        .h(px(30.0))
                        .gap(px(6.0))
                        .px(px(8.0))
                        .rounded(px(15.0))
                        .when(on, |card| {
                            card.bg(rgba(accent_soft))
                                .border_1()
                                .border_color(rgba(accent))
                        })
                        .child(
                            txt(13.0, icon_color(on), glyph)
                                .font_family(crate::design::icons::icon_font_family()),
                        )
                        .child(div().w(px(1.0)).h(px(15.0)).bg(rgba(outer_bd)))
                        .child(
                            txt(9.5, icon_color(on), "\u{E76C}".to_owned())
                                .font_family(crate::design::icons::icon_font_family()),
                        )
                        .into_any_element()
                };
                let circle = |glyph: String, on: bool, warn: bool| {
                    let color = if warn && on {
                        crate::design::gpui_rgba(pal.warning, 255)
                    } else {
                        icon_color(on)
                    };
                    div()
                        .size(px(30.0))
                        .rounded_full()
                        .bg(rgba(circle_bg))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            txt(13.0, color, glyph)
                                .font_family(crate::design::icons::icon_font_family()),
                        )
                        .into_any_element()
                };
                chip(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .rounded(px(14.0))
                        .bg(rgba(outer_bg))
                        .border_1()
                        .border_color(rgba(outer_bd))
                        .px(px(4.0))
                        .py(px(4.0))
                        .child(split(wifi_glyph, wifi_on))
                        .child(split(bt_glyph, bt_on))
                        .child(circle(night_glyph, night_on, true))
                        .child(circle("\u{E70E}".to_owned(), false, false)),
                )
            }),
            WidgetChipSpec::Keyboard { code, display_name } => chip(
                div()
                    .w_full()
                    .h_full()
                    .px(px(8.0))
                    .gap(px(6.0))
                    .flex()
                    .items_center()
                    .child(icon_glyph_owned("\u{E765}".to_owned(), 13.0, sub))
                    .child(
                        div()
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded(px(8.0))
                            .bg(rgba(if is_dark { 0xFFFFFF1A } else { 0x00000014 }))
                            .child(txt_w(10.0, gpui::FontWeight::BOLD, fg, code)),
                    )
                    .when(!display_name.is_empty(), |el| {
                        el.child(txt(11.0, sub, display_name))
                    }),
            ),
            WidgetChipSpec::Email {
                address,
                unread_count,
                signed_out,
                sign_in_label,
                settings_label,
                ..
            } => chip(
                div()
                    .w_full()
                    .h_full()
                    .px(px(10.0))
                    .gap(px(6.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(icon_glyph_owned("\u{E715}".to_owned(), 13.0, t.accent))
                            .child(txt(
                                11.0,
                                sub,
                                if signed_out { sign_in_label } else { address },
                            )),
                    )
                    .child(if signed_out {
                        txt_w(11.0, gpui::FontWeight::SEMIBOLD, t.accent, settings_label)
                    } else {
                        div()
                            .px(px(6.0))
                            .py(px(1.0))
                            .rounded(px(9.0))
                            .bg(rgba(t.accent))
                            .child(txt_w(
                                10.0,
                                gpui::FontWeight::BOLD,
                                0xFFFF_FFFF,
                                unread_count.unwrap_or(0).to_string(),
                            ))
                    }),
            ),
            WidgetChipSpec::Todo {
                active_task,
                remaining_label,
                ..
            } => chip(
                div()
                    .w_full()
                    .h_full()
                    .px(px(10.0))
                    .gap(px(6.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(icon_glyph_owned("\u{E73A}".to_owned(), 13.0, sub))
                            .child(txt(11.0, fg, active_task)),
                    )
                    .child(
                        div()
                            .px(px(6.0))
                            .py(px(1.0))
                            .rounded(px(9.0))
                            .bg(rgba(if is_dark { 0xFFFFFF18 } else { 0x00000012 }))
                            .child(txt_w(
                                10.0,
                                gpui::FontWeight::SEMIBOLD,
                                sub,
                                remaining_label,
                            )),
                    ),
            ),
            WidgetChipSpec::FileDrop {
                count_label,
                types_summary,
            } => chip(
                div()
                    .w_full()
                    .h_full()
                    .px(px(10.0))
                    .gap(px(6.0))
                    .flex()
                    .items_center()
                    .child(icon_glyph_owned("\u{E8B7}".to_owned(), 13.0, sub))
                    .child(txt_w(11.0, gpui::FontWeight::SEMIBOLD, fg, count_label))
                    .when(!types_summary.is_empty(), |el| {
                        el.child(txt(10.0, sub, types_summary))
                    }),
            ),
            WidgetChipSpec::IslandProductivity(island_chip) => render_preview_variant(|| {
                use crate::widgets::island_productivity::ProductivityChip;
                match island_chip {
                    ProductivityChip::Notes { latest, count } => chip(
                        hrow(7.0)
                            .w_full()
                            .min_w_0()
                            .child(icon_glyph(
                                "\u{E70B}",
                                13.5,
                                crate::design::gpui_rgba(pal.warning, 0xff),
                            ))
                            .child(txt(11.5, fg, latest).flex_1().min_w_0())
                            .child(
                                div()
                                    .px(px(6.0))
                                    .h(px(18.0))
                                    .rounded(px(9.0))
                                    .bg(rgba(track_bg))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .flex_shrink_0()
                                    .child(txt_w(
                                        10.0,
                                        gpui::FontWeight::SEMIBOLD,
                                        sub,
                                        count.to_string(),
                                    )),
                            ),
                    ),
                    ProductivityChip::Clipboard { latest } => chip(
                        hrow(7.0)
                            .w_full()
                            .min_w_0()
                            .child(icon_glyph("\u{E8C8}", 13.5, sub))
                            .child(txt(11.0, fg, latest).flex_1().min_w_0()),
                    ),
                    other => chip(
                        div()
                            .w_full()
                            .h_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(txt_w(12.0, gpui::FontWeight::BOLD, fg, other.summary().0)),
                    ),
                }
            }),
            WidgetChipSpec::AiDual {
                provider_id,
                brand_color,
                rows,
                percent,
                ..
            } => render_preview_variant(|| {
                let dot_col =
                    brand_color.unwrap_or_else(|| widgets::ai_provider_color(provider_id));
                let show_pct = percent != crate::widgets::telemetry::AiPercentMode::Off;
                let bar_w = if show_pct { 38.0 } else { 48.0 };
                chip(
                    hrow(7.0)
                        .w_full()
                        .min_w_0()
                        .child(ai_brand_badge(provider_id, dot_col, is_dark))
                        .child(vdiv())
                        .child(vcol(2.5).flex_1().min_w_0().children(
                            rows.into_iter().take(2).map(|(lbl, used, col, reset)| {
                                let pct_val = show_pct
                                    .then(|| {
                                        used.map(|u| match percent {
                                            crate::widgets::telemetry::AiPercentMode::Remaining => {
                                                widgets::format_percent(
                                                    (crate::design::remaining_quota_ratio(u)
                                                        * 100.0)
                                                        .round()
                                                        as u32,
                                                )
                                            }
                                            crate::widgets::telemetry::AiPercentMode::Used => {
                                                widgets::format_percent(
                                                    (u.clamp(0.0, 1.0) * 100.0).round() as u32,
                                                )
                                            }
                                            crate::widgets::telemetry::AiPercentMode::Off => {
                                                String::new()
                                            }
                                        })
                                    })
                                    .flatten();
                                hrow(4.0)
                                    .min_w_0()
                                    .child(txt_w(9.5, gpui::FontWeight::SEMIBOLD, sub, lbl))
                                    .child(quota_bar(used, col, bar_w))
                                    .when_some(pct_val, |row, pct| row.child(txt(9.0, sub, pct)))
                                    .child(txt(9.0, fg, reset))
                            }),
                        )),
                )
            }),
            WidgetChipSpec::AiOpenCode { columns } => render_preview_variant(|| {
                let col_w = crate::dock::dcomp::ai_opencode_column_width(chip_width).max(36.0);
                chip(
                    hrow(7.0)
                        .w_full()
                        .min_w_0()
                        .child(ai_brand_badge(
                            "aiusage_opencode",
                            widgets::ai_provider_color_for_theme("aiusage_opencode", is_dark),
                            is_dark,
                        ))
                        .child(vdiv())
                        .child(hrow(7.0).children(columns.into_iter().take(3).map(
                            |(lbl, val, used, col, reset)| {
                                vcol(1.5)
                                    .w(px(col_w))
                                    .child(
                                        hrow(2.0)
                                            .w_full()
                                            .justify_between()
                                            .child(txt(8.5, sub, lbl))
                                            .child(txt_w(9.5, gpui::FontWeight::BOLD, fg, val)),
                                    )
                                    .child(quota_bar(used, col, col_w))
                                    .when(!reset.is_empty(), |c| c.child(txt(8.5, sub, reset)))
                            },
                        ))),
                )
            }),
            WidgetChipSpec::AiCopilot {
                value_text,
                meta_text,
                used,
                bar_color,
            } => chip(
                hrow(7.0)
                    .w_full()
                    .min_w_0()
                    .child(ai_brand_badge("aiusage_copilot", bar_color, is_dark))
                    .child(vdiv())
                    .child(
                        vcol(2.5)
                            .flex_1()
                            .min_w_0()
                            .child(
                                hrow(4.0)
                                    .w_full()
                                    .justify_between()
                                    .child(txt_w(10.5, gpui::FontWeight::SEMIBOLD, fg, value_text))
                                    .child(txt(9.0, sub, meta_text)),
                            )
                            .when(used.is_some(), |c| {
                                c.child(quota_bar(used, bar_color, 64.0))
                            }),
                    ),
            ),
            WidgetChipSpec::AiBalance {
                provider_id,
                name,
                value_text,
                credit_ratio,
                brand_color,
                ..
            } => render_preview_variant(|| {
                let accent = brand_color;
                chip(
                    hrow(7.0)
                        .w_full()
                        .min_w_0()
                        .child(ai_brand_badge(provider_id, accent, is_dark))
                        .child(vdiv())
                        .child(
                            vcol(1.5)
                                .flex_1()
                                .min_w_0()
                                .child(txt(9.0, sub, name.to_owned()))
                                .child(txt_w(11.0, gpui::FontWeight::SEMIBOLD, fg, value_text))
                                .when_some(credit_ratio, |c, ratio| {
                                    c.child(storage_bar(
                                        ratio,
                                        accent,
                                        (chip_width - 52.0).max(24.0),
                                    ))
                                }),
                        ),
                )
            }),
            WidgetChipSpec::Analytics {
                provider_id,
                brand_color,
                label,
                value_text,
                trend_positive,
                ..
            } => render_preview_variant(|| {
                let short_name = label
                    .split(" · ")
                    .next()
                    .unwrap_or(&label)
                    .trim()
                    .to_owned();
                let val_col = if trend_positive == Some(true) {
                    crate::design::gpui_rgba(pal.success, 0xff)
                } else {
                    sub
                };
                chip(
                    hrow(7.0)
                        .w_full()
                        .min_w_0()
                        .child(ai_brand_badge(provider_id, brand_color, is_dark))
                        .child(
                            txt_w(11.5, gpui::FontWeight::SEMIBOLD, fg, short_name)
                                .flex_1()
                                .min_w_0(),
                        )
                        .child(txt(11.0, val_col, value_text).flex_shrink_0()),
                )
            }),
            WidgetChipSpec::Social {
                label,
                brand_color,
                playback,
                ambient: Some(_),
                ..
            } => render_preview_variant(|| {
                let ratio = playback
                    .as_ref()
                    .map_or(0.0, |p| f32::from(p.ratio_permille) / 1000.0);
                let bar_color = system_colors.map_or_else(
                    || widgets::live_wash(widgets::LivePlatform::YouTube, true, dark_sky).muted,
                    |(ink, _)| ink,
                );
                chip(
                    hrow(8.0)
                        .w_full()
                        .min_w_0()
                        .child(live_logo(widgets::LivePlatform::YouTube, brand_color))
                        .child(txt_w(13.0, gpui::FontWeight::SEMIBOLD, fg, label).flex_1())
                        .child(mini_bar(
                            ratio,
                            bar_color,
                            (chip_width - 140.0).clamp(16.0, 56.0),
                        ))
                        .when_some(playback, |row, p| {
                            row.child(
                                txt_w(11.5, gpui::FontWeight::SEMIBOLD, fg, p.elapsed)
                                    .flex_shrink_0(),
                            )
                        }),
                )
            }),
            WidgetChipSpec::Social {
                widget_id,
                brand_color,
                label,
                value_text,
                ..
            } => render_preview_variant(|| {
                let compact_social = chip_width < 96.0 || label.is_empty();
                chip(
                    hrow(7.0)
                        .w_full()
                        .min_w_0()
                        .child(ai_brand_badge(widget_id, brand_color, is_dark))
                        .when(!compact_social, |row| row.child(vdiv()))
                        .child(if compact_social {
                            txt_w(11.5, gpui::FontWeight::SEMIBOLD, fg, value_text)
                                .whitespace_nowrap()
                                .into_any_element()
                        } else {
                            vcol(0.0)
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .child(txt(9.0, sub, label).whitespace_nowrap())
                                .child(
                                    txt_w(11.0, gpui::FontWeight::SEMIBOLD, fg, value_text)
                                        .whitespace_nowrap(),
                                )
                                .into_any_element()
                        }),
                )
            }),
            WidgetChipSpec::SocialFollowers {
                widget_id,
                brand_color,
                handle,
                primary_count,
                primary_label,
                secondary_count,
                secondary_label,
                ..
            } => render_preview_variant(|| {
                let display_handle = if handle.is_empty() {
                    loc::t("SocialStatusConfigure")
                } else {
                    handle
                };
                let has_pair = secondary_count.is_some() && secondary_label.is_some();
                chip(
                    hrow(8.0)
                        .w_full()
                        .min_w_0()
                        .child(ai_brand_badge(widget_id, brand_color, is_dark))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .child(txt(11.0, sub, display_handle).whitespace_nowrap()),
                        )
                        .when_some(secondary_count.zip(secondary_label), |row, (sc, sl)| {
                            row.child(
                                hrow(3.0)
                                    .child(
                                        txt_w(11.5, gpui::FontWeight::SEMIBOLD, fg, sc)
                                            .whitespace_nowrap(),
                                    )
                                    .child(txt(10.0, sub, sl).whitespace_nowrap()),
                            )
                            .child(vdiv())
                            .child(
                                hrow(3.0)
                                    .child(
                                        txt_w(
                                            11.5,
                                            gpui::FontWeight::SEMIBOLD,
                                            fg,
                                            primary_count.clone(),
                                        )
                                        .whitespace_nowrap(),
                                    )
                                    .child(
                                        txt(10.0, sub, primary_label.clone()).whitespace_nowrap(),
                                    ),
                            )
                        })
                        .when(!has_pair, |row| {
                            row.child(
                                txt_w(11.5, gpui::FontWeight::SEMIBOLD, fg, primary_count)
                                    .whitespace_nowrap(),
                            )
                        }),
                )
            }),
            WidgetChipSpec::Kick {
                live: Some(pill), ..
            }
            | WidgetChipSpec::Twitch {
                live: Some(pill), ..
            } => render_preview_variant(|| {
                let platform = if id == "kick" {
                    widgets::LivePlatform::Kick
                } else {
                    widgets::LivePlatform::Twitch
                };
                let wash = widgets::live_wash(platform, true, dark_sky);
                let (accent, base) = system_colors.unwrap_or((wash.accent, wash.base));
                let avatar = div()
                    .size(px(22.0))
                    .rounded_full()
                    .flex_shrink_0()
                    .bg(c_rgba(accent, 255))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(txt_w(
                        11.0,
                        gpui::FontWeight::BOLD,
                        crate::design::gpui_rgba(base, 255),
                        pill.monogram,
                    ));
                let badge = hrow(4.0)
                    .flex_shrink_0()
                    .px(px(7.0))
                    .h(px(20.0))
                    .rounded_full()
                    .bg(c_rgba(wash.ink, 23))
                    .child(icon_glyph("\u{E890}", 11.0, fg))
                    .child(txt_w(11.5, gpui::FontWeight::SEMIBOLD, fg, pill.viewers));
                chip(
                    hrow(8.0)
                        .w_full()
                        .min_w_0()
                        .child(live_logo(platform, accent))
                        .when(chip_width >= 160.0, |row| row.child(avatar))
                        .child(txt_w(13.0, gpui::FontWeight::SEMIBOLD, fg, pill.channel).flex_1())
                        .child(badge),
                )
            }),
            WidgetChipSpec::Kick {
                live_count,
                configured,
                channel_count,
                primary_viewers,
                primary_followers,
                ..
            } => render_preview_variant(|| {
                let count = widgets::kick_chip_label(
                    configured,
                    live_count,
                    channel_count,
                    primary_viewers,
                    primary_followers,
                );
                let icon_rgb = if configured && live_count > 0 {
                    widgets::ai_provider_color_for_theme("kick", dark_sky)
                } else {
                    (
                        ((sub >> 24) & 0xff) as u8,
                        ((sub >> 16) & 0xff) as u8,
                        ((sub >> 8) & 0xff) as u8,
                    )
                };
                chip(
                    hrow(7.0)
                        .child(live_logo(widgets::LivePlatform::Kick, icon_rgb))
                        .child(txt_w(15.0, gpui::FontWeight::BOLD, fg, count)),
                )
            }),
            WidgetChipSpec::Twitch { label, .. } => render_preview_variant(|| {
                let muted = ((sub >> 24) as u8, (sub >> 16) as u8, (sub >> 8) as u8);
                chip(
                    hrow(7.0)
                        .child(live_logo(widgets::LivePlatform::Twitch, muted))
                        .child(txt_w(15.0, gpui::FontWeight::BOLD, fg, label)),
                )
            }),
            WidgetChipSpec::Simple {
                icon,
                icon_color,
                top,
                bottom,
                ..
            } => render_preview_variant(|| {
                let tint = crate::design::gpui_rgba(icon_color, 0xff);
                let icon_node: AnyElement = match icon {
                    WidgetIcon::Glyph(code) => icon_glyph_owned(
                        char::from_u32(u32::from(code))
                            .unwrap_or('\u{E81E}')
                            .to_string(),
                        12.5,
                        tint,
                    )
                    .into_any_element(),
                    WidgetIcon::Asset(path) => {
                        img(SharedString::from(path.to_string_lossy().into_owned()))
                            .w(px(13.0))
                            .h(px(13.0))
                            .rounded(px(2.0))
                            .flex_shrink_0()
                            .into_any_element()
                    }
                    WidgetIcon::PathData(data) => path_data_canvas(&data, icon_color, 13.0)
                        .map_or_else(
                            || icon_glyph(widget_glyph(id), 12.5, tint).into_any_element(),
                            IntoElement::into_any_element,
                        ),
                    WidgetIcon::Lucide { name, scale, style } => lucide_icon_canvas(
                        name, scale, style, icon_color, 13.0,
                    )
                    .unwrap_or_else(|| icon_glyph(widget_glyph(id), 12.5, tint).into_any_element()),
                };
                chip(
                    hrow(7.0)
                        .w_full()
                        .min_w_0()
                        .child(icon_well(icon_node, icon_color))
                        .child(
                            vcol(0.0)
                                .flex_1()
                                .min_w_0()
                                .child(txt_w(11.0, gpui::FontWeight::SEMIBOLD, fg, top))
                                .child(txt(9.0, sub, bottom)),
                        ),
                )
            }),
            WidgetChipSpec::Icon { icon, icon_color } => render_preview_variant(|| {
                let tint = crate::design::gpui_rgba(icon_color, 0xff);
                let icon_node: AnyElement = match icon {
                    WidgetIcon::Glyph(code) => icon_glyph_owned(
                        char::from_u32(u32::from(code))
                            .unwrap_or('\u{E8FE}')
                            .to_string(),
                        14.0,
                        tint,
                    )
                    .into_any_element(),
                    WidgetIcon::Asset(path) => {
                        img(SharedString::from(path.to_string_lossy().into_owned()))
                            .w(px(14.0))
                            .h(px(14.0))
                            .rounded(px(2.0))
                            .flex_shrink_0()
                            .into_any_element()
                    }
                    WidgetIcon::PathData(data) => path_data_canvas(&data, icon_color, 14.0)
                        .map_or_else(
                            || icon_glyph(widget_glyph(id), 14.0, tint).into_any_element(),
                            IntoElement::into_any_element,
                        ),
                    WidgetIcon::Lucide { name, scale, style } => lucide_icon_canvas(
                        name, scale, style, icon_color, 14.0,
                    )
                    .unwrap_or_else(|| icon_glyph(widget_glyph(id), 14.0, tint).into_any_element()),
                };
                chip(
                    div()
                        .w_full()
                        .h_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon_node),
                )
            }),
            WidgetChipSpec::Screenshot {
                region_label,
                window_label,
                fullscreen_label,
            } => render_preview_variant(|| {
                let pill_bg = rgba(if is_dark { 0xFFFFFF12 } else { 0x0000000D });
                let pill = |label: &str| {
                    div()
                        .flex_1()
                        .h(px(24.0))
                        .px(px(5.0))
                        .rounded(px(12.0))
                        .bg(pill_bg)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(txt(10.0, sub, label.to_owned()))
                };
                chip(
                    div()
                        .w_full()
                        .h_full()
                        .px(px(6.0))
                        .gap(px(4.0))
                        .flex()
                        .items_center()
                        .child(icon_glyph_owned("\u{E7A8}".to_owned(), 13.0, sub))
                        .child(pill(&region_label))
                        .child(pill(&window_label))
                        .child(pill(&fullscreen_label)),
                )
            }),
            WidgetChipSpec::Custom {
                label,
                value,
                color,
                ratio,
                icon,
                details,
            } => render_preview_variant(|| {
                let tint = crate::design::gpui_rgba(color, 0xff);
                let icon_node: AnyElement = match icon {
                    WidgetIcon::Glyph(code) => icon_glyph_owned(
                        char::from_u32(u32::from(code))
                            .unwrap_or('\u{E81E}')
                            .to_string(),
                        13.0,
                        tint,
                    )
                    .into_any_element(),
                    WidgetIcon::Asset(path) => {
                        img(SharedString::from(path.to_string_lossy().into_owned()))
                            .w(px(13.0))
                            .h(px(13.0))
                            .rounded(px(2.0))
                            .flex_shrink_0()
                            .into_any_element()
                    }
                    WidgetIcon::PathData(data) => path_data_canvas(&data, color, 13.0).map_or_else(
                        || icon_glyph("\u{E81E}", 13.0, tint).into_any_element(),
                        IntoElement::into_any_element,
                    ),
                    WidgetIcon::Lucide { name, scale, style } => {
                        lucide_icon_canvas(name, scale, style, color, 13.0).unwrap_or_else(|| {
                            icon_glyph("\u{E81E}", 13.0, tint).into_any_element()
                        })
                    }
                };
                // Keep 2 lines + icon well + bottom ratio bar (matching native D2D chip).
                let _ = details;
                let column = vcol(1.0)
                    .flex_1()
                    .min_w_0()
                    .child(txt_w(11.0, gpui::FontWeight::SEMIBOLD, fg, value))
                    .child(txt(9.0, sub, label))
                    .when_some(ratio, |col, ratio| {
                        col.child(storage_bar(ratio, color, (chip_width - 44.0).max(24.0)))
                    });
                chip(
                    hrow(7.0)
                        .w_full()
                        .min_w_0()
                        .child(icon_well(icon_node, color))
                        .child(column),
                )
            }),
            WidgetChipSpec::Calendar {
                mood,
                primary,
                secondary,
                has_meeting_link,
                ..
            } => render_preview_variant(|| {
                let accent = sky.map_or(fg, |s| crate::design::gpui_rgba(s.accent, 0xff));
                let glyph = if has_meeting_link
                    && mood == crate::widgets::telemetry::CalendarMood::InMeeting
                {
                    "\u{E714}"
                } else {
                    "\u{E787}"
                };
                let mut col = vcol(0.0).child(txt_w(11.0, gpui::FontWeight::SEMIBOLD, fg, primary));
                if !secondary.is_empty() && chip_width >= 116.0 {
                    col = col.child(txt(9.0, sub, secondary));
                }
                chip(hrow(7.0).child(icon_glyph(glyph, 13.0, accent)).child(col))
            }),
            WidgetChipSpec::GitHubPrIssues {
                prs,
                issues,
                available,
            } => render_preview_variant(|| {
                let pr_col = if available {
                    if is_dark {
                        (0x3f, 0xb9, 0x50)
                    } else {
                        (0x1a, 0x7f, 0x37)
                    }
                } else {
                    pal.text_secondary
                };
                let issue_col = if available {
                    if is_dark {
                        (0x58, 0xa6, 0xff)
                    } else {
                        (0x09, 0x69, 0xda)
                    }
                } else {
                    pal.text_secondary
                };
                let gh_logo: AnyElement =
                    crate::design::brand_paths::brand_path_data("dev_github_notifications")
                        .and_then(|data| path_data_canvas(data, pal.text_primary, 13.0))
                        .map_or_else(
                            || icon_glyph("\u{E943}", 13.0, fg).into_any_element(),
                            IntoElement::into_any_element,
                        );
                let pr_icon: AnyElement =
                    path_data_canvas(crate::design::brand_paths::GITHUB_PR_PATH, pr_col, 11.0)
                        .map_or_else(
                            || {
                                icon_glyph("\u{E8AB}", 11.0, crate::design::gpui_rgba(pr_col, 0xff))
                                    .into_any_element()
                            },
                            IntoElement::into_any_element,
                        );
                let issue_icon: AnyElement = path_data_canvas(
                    crate::design::brand_paths::GITHUB_ISSUE_PATH,
                    issue_col,
                    11.0,
                )
                .map_or_else(
                    || {
                        icon_glyph("\u{E946}", 11.0, crate::design::gpui_rgba(issue_col, 0xff))
                            .into_any_element()
                    },
                    IntoElement::into_any_element,
                );
                let val_fg = if available { fg } else { sub };
                chip(
                    hrow(6.0)
                        .child(gh_logo)
                        .child(hrow(3.0).child(pr_icon).child(txt_w(
                            11.5,
                            gpui::FontWeight::SEMIBOLD,
                            val_fg,
                            prs,
                        )))
                        .child(vdiv())
                        .child(hrow(3.0).child(issue_icon).child(txt_w(
                            11.5,
                            gpui::FontWeight::SEMIBOLD,
                            val_fg,
                            issues,
                        ))),
                )
            }),
            WidgetChipSpec::GitHubStars {
                stars,
                delta,
                sparkline,
                available,
            } => render_preview_variant(|| {
                let star_col = if is_dark {
                    (0xfb, 0xbf, 0x24)
                } else {
                    (0xd9, 0x77, 0x06)
                };
                let delta_col = if is_dark {
                    (0x3f, 0xb9, 0x50)
                } else {
                    (0x1a, 0x7f, 0x37)
                };
                let star_icon: AnyElement = path_data_canvas(
                    crate::design::brand_paths::GITHUB_STAR_PATH,
                    if available {
                        star_col
                    } else {
                        pal.text_secondary
                    },
                    13.0,
                )
                .map_or_else(
                    || {
                        icon_glyph("\u{E735}", 13.0, crate::design::gpui_rgba(star_col, 0xff))
                            .into_any_element()
                    },
                    IntoElement::into_any_element,
                );
                let val_fg = if available { fg } else { sub };
                let mut col_text =
                    vcol(0.0).child(txt_w(11.5, gpui::FontWeight::SEMIBOLD, val_fg, stars));
                if let Some(delta_text) = delta {
                    let positive = delta_text.starts_with('+') && delta_text != "+0";
                    let d_fg = if positive {
                        crate::design::gpui_rgba(delta_col, 0xff)
                    } else {
                        sub
                    };
                    col_text =
                        col_text.child(txt_w(9.5, gpui::FontWeight::SEMIBOLD, d_fg, delta_text));
                }
                let lane_bg = if is_dark { 0xffff_ff0c } else { 0x0000_000a };
                let spark = div()
                    .w(px(42.0))
                    .h(px(22.0))
                    .px(px(2.0))
                    .py(px(2.0))
                    .rounded(px(4.0))
                    .bg(rgba(lane_bg))
                    .flex()
                    .items_end()
                    .gap(px(1.5))
                    .children(sparkline.into_iter().take(12).map(|v| {
                        let bh = (16.0 * v.clamp(0.08, 1.0)).max(2.0);
                        div()
                            .flex_1()
                            .h(px(bh))
                            .rounded_t(px(1.0))
                            .bg(c_rgba(star_col, 0xd8))
                    }));
                chip(hrow(6.0).child(star_icon).child(col_text).child(spark))
            }),
            WidgetChipSpec::Heatmap { palette, cells, .. } => render_preview_variant(|| {
                let grid = div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(2.0))
                    .children((0..10usize).map(|col| {
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .children((0..3usize).map(|row| {
                                let level = cells[col * 3 + row].min(4);
                                let (rgb, alpha) = palette.level_rgba(level, is_dark);
                                let a = (alpha * 255.0).round() as u8;
                                div()
                                    .w(px(7.0))
                                    .h(px(7.0))
                                    .rounded(px(1.5))
                                    .bg(c_rgba(rgb, a))
                            }))
                    }));
                chip(div().flex().items_center().justify_center().child(grid))
            }),
            WidgetChipSpec::IslandDevPill {
                icon,
                primary,
                secondary,
                secondary_positive,
                progress,
                heatmap_strip,
                ..
            } => render_preview_variant(|| {
                use crate::widgets::IslandDevIcon as Icon;
                let (glyph, glyph_col) = match icon {
                    Icon::Star => (
                        "\u{E735}",
                        crate::design::gpui_rgba((0xe3, 0xa3, 0x36), 0xff),
                    ),
                    Icon::GitBranch => (
                        "\u{E8AD}",
                        crate::design::gpui_rgba((0xf0, 0x50, 0x32), 0xff),
                    ),
                    Icon::Linear => (
                        "\u{E9D5}",
                        crate::design::gpui_rgba((0x5e, 0x6a, 0xd2), 0xff),
                    ),
                    Icon::Supabase => (
                        "\u{E945}",
                        crate::design::gpui_rgba((0x3e, 0xcf, 0x8e), 0xff),
                    ),
                    Icon::LeetCode => (
                        "\u{E943}",
                        crate::design::gpui_rgba((0xff, 0xa1, 0x16), 0xff),
                    ),
                    Icon::Plausible => (
                        "\u{E9D2}",
                        crate::design::gpui_rgba((0x58, 0x50, 0xec), 0xff),
                    ),
                    Icon::DataFast => (
                        "\u{E9D9}",
                        crate::design::gpui_rgba((0x3b, 0x82, 0xf6), 0xff),
                    ),
                    Icon::Resend | Icon::Dub => ("\u{E71B}", fg),
                    Icon::GitHub | Icon::PullRequest | Icon::Issue => ("\u{E943}", sub),
                };
                if let Some(strip) = heatmap_strip {
                    let palette = crate::design::HeatmapPalette::GitHubGreen;
                    let mut squares = hrow(2.0).flex_shrink_0();
                    for raw in strip {
                        let (rgb, alpha) = palette.level_rgba(raw.min(4), is_dark);
                        squares = squares.child(
                            div()
                                .size(px(6.0))
                                .rounded(px(1.5))
                                .bg(c_rgba(rgb, (alpha * 255.0).round() as u8)),
                        );
                    }
                    chip(
                        hrow(6.0)
                            .w_full()
                            .child(icon_glyph(glyph, 13.0, glyph_col))
                            .child(squares)
                            .child(
                                txt_w(11.0, gpui::FontWeight::SEMIBOLD, fg, primary)
                                    .flex_shrink_0(),
                            ),
                    )
                } else {
                    let sec_col = if secondary_positive {
                        crate::design::gpui_rgba(pal.success, 0xff)
                    } else {
                        sub
                    };
                    chip(
                        hrow(6.0)
                            .w_full()
                            .min_w_0()
                            .child(icon_glyph(glyph, 13.0, glyph_col))
                            .child(
                                txt_w(11.5, gpui::FontWeight::SEMIBOLD, fg, primary)
                                    .flex_1()
                                    .min_w_0(),
                            )
                            .when_some(progress, |row, r| {
                                row.child(meter(r, pal.text_secondary, 36.0, 2.0))
                            })
                            .when_some(secondary.filter(|s| !s.is_empty()), |row, sec| {
                                row.child(
                                    txt_w(
                                        11.0,
                                        if secondary_positive {
                                            gpui::FontWeight::SEMIBOLD
                                        } else {
                                            gpui::FontWeight::NORMAL
                                        },
                                        sec_col,
                                        sec,
                                    )
                                    .flex_shrink_0(),
                                )
                            }),
                    )
                }
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_fixture_does_not_replace_valid_zero_telemetry() {
        let zero_stat = crate::dock::dcomp::SystemStatColumn {
            label: "CPU".to_owned(),
            value_text: "0%".to_owned(),
            ratio: 0.0,
            bar_color: (0, 0, 0),
            warm_text: false,
        };
        assert!(!stats_preview_needs_fixture(&[zero_stat]));
        assert!(!net_preview_needs_fixture("0 B/s", "0 B/s", true));
    }

    #[test]
    fn preview_fixture_fills_missing_stats_and_network_data() {
        assert!(stats_preview_needs_fixture(&[]));
        let unavailable = loc::t("SystemDataUnavailable");
        assert!(net_preview_needs_fixture(&unavailable, &unavailable, true));
        assert!(!net_preview_needs_fixture(
            &unavailable,
            &unavailable,
            false
        ));
    }

    #[test]
    fn preview_width_uses_the_rendered_spec_not_cached_runtime_counts() {
        use crate::dock::dcomp::{SystemStatColumn, WidgetChipSpec};
        use opentaskbar_core::settings::DockSettings;

        let settings = DockSettings::default();
        let columns = ["CPU", "RAM", "GPU", "GPU °C"]
            .into_iter()
            .map(|label| SystemStatColumn {
                label: label.to_owned(),
                value_text: "100%".to_owned(),
                ratio: 1.0,
                bar_color: (0, 0, 0),
                warm_text: false,
            })
            .collect();
        let stats = WidgetChipSpec::SystemStats { columns };
        // Cached `stats_col_count` is 2 while settings can render four meters.
        assert_eq!(
            preview_width_for_spec(&stats, 114.0, &settings, 1.0),
            widgets::stats_width_dips(4)
        );
        let bluetooth = WidgetChipSpec::Bluetooth {
            devices: vec![
                (
                    widgets::telemetry::BluetoothDeviceKind::Mouse,
                    84,
                    false,
                    false,
                ),
                (
                    widgets::telemetry::BluetoothDeviceKind::Generic,
                    62,
                    false,
                    false,
                ),
            ],
        };
        assert_eq!(
            preview_width_for_spec(&bluetooth, 78.0, &settings, 1.0),
            widgets::bluetooth_width_dips(2)
        );
    }

    #[test]
    fn compact_weather_preview_distinguishes_density_and_icon_only() {
        use opentaskbar_core::settings::{DockSettings, WidgetDensityMode};

        let mut settings = DockSettings {
            global_widget_density: WidgetDensityMode::Compact,
            ..Default::default()
        };
        let runtime = widgets::WidgetRuntime::default();
        let spec = runtime.chip_spec("weather", &settings, true);
        let density = opentaskbar_core::settings::widget_density_for(&settings, "weather");
        let width = preview_width_for_spec(&spec, 196.0, &settings, density);
        assert!(width >= widgets::weather_width_dips(true));
        assert!(!widgets::weather_show_range(width));
        assert!(matches!(
            spec,
            WidgetChipSpec::Weather {
                icon_only: false,
                ..
            }
        ));

        settings
            .extra
            .insert("WeatherCompactMode".into(), serde_json::Value::Bool(true));
        let spec = runtime.chip_spec("weather", &settings, true);
        let icon_only_width = preview_width_for_spec(&spec, 196.0, &settings, density);
        assert!(icon_only_width >= 90.0);
        assert!(matches!(
            spec,
            WidgetChipSpec::Weather {
                icon_only: true,
                ..
            }
        ));
    }

    #[test]
    fn compact_weather_preview_grows_for_long_localized_condition() {
        use opentaskbar_core::settings::{DockSettings, WidgetDensityMode};

        let settings = DockSettings {
            global_widget_density: WidgetDensityMode::Compact,
            ..Default::default()
        };
        let spec = WidgetChipSpec::Weather {
            sky_time: crate::dock::dynamic_island::SkyTime::default(),
            available: true,
            icon_only: false,
            icon_color: (0, 0, 0),
            kind: widgets::WeatherKind::Cloudy,
            temp: "6°C".into(),
            place: "苏州".into(),
            condition: "局部地区多云".into(),
            today_range: None,
        };
        let density = opentaskbar_core::settings::widget_density_for(&settings, "weather");
        let width = preview_width_for_spec(&spec, 196.0, &settings, density);
        assert!(width > widgets::weather_width_dips(true));
        assert!(!widgets::weather_show_range(width));
    }

    #[test]
    fn git_status_preview_preserves_a_real_clean_repository() {
        let clean = crate::widgets::GitStatusDisplay {
            changed_files: Some(0),
            ..crate::widgets::GitStatusDisplay::default()
        };
        let unconfigured = crate::widgets::GitStatusDisplay::default();
        assert!(!git_status_preview_needs_fixture(&clean));
        assert!(git_status_preview_needs_fixture(&unconfigured));
    }

    #[test]
    fn github_activity_preview_preserves_real_zero_counts() {
        let clean = crate::widgets::GitHubActivityDisplay {
            open_pull_requests: Some(0),
            open_issues: Some(0),
            reviews_requested: Some(0),
            ..crate::widgets::GitHubActivityDisplay::default()
        };
        assert!(!github_activity_preview_needs_fixture(&clean));
        assert!(github_activity_preview_needs_fixture(
            &crate::widgets::GitHubActivityDisplay::default()
        ));
    }
}
