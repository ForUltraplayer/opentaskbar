#![allow(clippy::unreadable_literal)]
use crate::*;
use opentaskbar_core::settings::{DockSettings, WidgetDensityMode};
use opentaskbar_ui::chip_spec::{ChipChrome, ChipPaintData};
use std::{
    cell::{OnceCell, RefCell},
    collections::HashMap,
    rc::Rc,
    sync::Arc,
};

fn stats_preview_needs_fixture(columns: &[opentaskbar_ui::chip_spec::SystemStatColumn]) -> bool {
    columns.is_empty()
}

fn net_preview_needs_fixture(down: &str, up: &str, history_missing: bool) -> bool {
    history_missing
        && down == loc::t(loc::Key::SystemDataUnavailable)
        && up == loc::t(loc::Key::SystemDataUnavailable)
}

/// Preview chips use the same width helpers as the dock, evaluated against the
/// *rendered* spec (after sample fixtures add rows or columns).
fn preview_width_for_spec(
    spec: &WidgetChipSpec,
    default_width: f32,
    settings: &opentaskbar_core::settings::DockSettings,
    density: f32,
) -> f32 {
    use opentaskbar_core::settings::resolve_widget_density;

    let measure = |text: &str, size| {
        opentaskbar_ui::menu::estimate_text_width_dips(
            text,
            opentaskbar_design::fonts::scaled_size(size),
        )
    };
    if let Some(width) =
        spec.live_pill_width_with(|text, size, max| Some(measure(text, size).min(max)))
    {
        return (width * density).max(160.0);
    }
    if let Some(width) =
        spec.count_chip_width_with(|text, size, _, _| Some(measure(text, size).ceil()))
    {
        return width;
    }
    let base = match spec {
        WidgetChipSpec::Clock {
            layout,
            time,
            date,
            weekday,
            ..
        } => {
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
        WidgetChipSpec::SystemStats { columns } => {
            widgets::stats_width_dips(columns.len().clamp(1, 4) as u8)
        }
        WidgetChipSpec::NetSpeed { compact, .. } => widgets::netspeed_width_dips(*compact),
        WidgetChipSpec::Storage { drives } => widgets::storage_width_dips_for(
            drives.len(),
            widgets::setting_bool(settings, "StorageCompactMode", false),
            resolve_widget_density(settings, "storage") == WidgetDensityMode::Compact,
        ),
        WidgetChipSpec::Bluetooth {
            appearance,
            tier,
            devices,
        } => opentaskbar_ui::chip_spec::bluetooth_chip_width_dips(*appearance, *tier, devices),
        WidgetChipSpec::Brightness { show_percent, .. } => {
            let w = widgets::brightness_width_dips(*show_percent) * density;
            return if *show_percent { w } else { w.max(48.0) };
        }
        WidgetChipSpec::DayProgress { mode, .. } => widgets::period_progress_width_dips(*mode),
        WidgetChipSpec::Media { .. } => return default_width,
        WidgetChipSpec::WorldClock { .. } | WidgetChipSpec::Analytics { .. } => default_width,
        WidgetChipSpec::Social {
            label, value_text, ..
        } => widgets::social_chip_width_dips(label, value_text, false),
        WidgetChipSpec::SocialFollowers {
            handle,
            primary_count,
            secondary_count,
            platform,
            ..
        } => {
            let value_display = match secondary_count {
                Some(sec) => format!("{sec}  |  {primary_count}"),
                None => primary_count.clone(),
            };
            widgets::social_chip_width_dips(handle, &value_display, platform.has_following())
        }
        _ => return default_width,
    };
    // Widgets with a dedicated semantic compact base width already return it
    // from the arms above; skip the density multiplier for them (mirrors
    // `widget_width_dips_for_density` in the runtime).
    let semantic_id = match spec {
        WidgetChipSpec::Weather { .. } => Some("weather"),
        WidgetChipSpec::Prayer { .. } => Some("prayer"),
        WidgetChipSpec::NetSpeed { .. } => Some("netspeed"),
        WidgetChipSpec::Storage { .. } => Some("storage"),
        _ => None,
    };
    let semantic_compact = semantic_id
        .is_some_and(|id| resolve_widget_density(settings, id) == WidgetDensityMode::Compact);
    let effective_density = if semantic_compact && density < 1.0 {
        1.0
    } else {
        density
    };
    let width = base * effective_density;
    widgets::registry::weather_width_for_content(spec, width, |text, size, _| {
        opentaskbar_ui::menu::estimate_text_width_dips(text, size).ceil()
    })
}

#[cfg(test)]
fn git_status_preview_needs_fixture(display: &opentaskbar_widgets_ui::GitStatusDisplay) -> bool {
    display.changed_files.is_none()
}

fn github_activity_preview_needs_fixture(
    display: &opentaskbar_widgets_ui::GitHubActivityDisplay,
) -> bool {
    display.open_pull_requests.is_none()
        && display.open_issues.is_none()
        && display.reviews_requested.is_none()
        && display.latest_workflow.is_none()
}

/// The settings runtime never polls CPU or GPU sensors. Seed it before the dock
/// builds its column layout so a missing sample is distinct from a measured zero.
pub(crate) fn preview_runtime(settings: &DockSettings) -> widgets::WidgetRuntime {
    let mut runtime = widgets::WidgetRuntime::with_settings(settings);
    runtime.cpu_pct = 24;
    runtime.ram_pct = 50;
    runtime.gpu_pct = 37;
    runtime.gpu_temp_c = Some(68);
    runtime.gpu_samples = 2;
    if let Some((open, post_genie, notify)) = crate::preview_host_callbacks() {
        runtime.install_host_callbacks(open, post_genie, notify);
    }
    runtime
}

fn expanded_settings(source: &DockSettings) -> DockSettings {
    let mut settings = source.clone();
    settings.global_widget_density = WidgetDensityMode::Full;
    settings.widget_density_overrides.clear();
    for key in [
        "WeatherCompactMode",
        "StorageCompactMode",
        "PrayerCompactMode",
        "NetSpeedCompactMode",
    ] {
        settings.extra.remove(key);
    }
    settings.set_brightness_show_percent(true);
    settings
}

struct PreviewChip {
    spec: WidgetChipSpec,
    data: ChipPaintData,
    width: f32,
    height: f32,
    image: OnceCell<Option<Arc<gpui::RenderImage>>>,
}

pub(crate) struct WidgetPreviews {
    original: DockSettings,
    expanded: DockSettings,
    dark: bool,
    theme_generation: u64,
    scale: f32,
    fit: f32,
    custom_descriptors: Arc<Vec<widgets::WidgetDescriptorHandle>>,
    chips: RefCell<HashMap<String, Rc<PreviewChip>>>,
}

impl WidgetPreviews {
    fn matches(
        &self,
        settings: &DockSettings,
        dark: bool,
        theme_generation: u64,
        scale: f32,
    ) -> bool {
        self.dark == dark
            && self.theme_generation == theme_generation
            && self.scale == scale
            && &self.original == settings
    }
}

impl SettingsView {
    pub(crate) fn sync_widget_previews(&mut self, gallery: bool, dark: bool, window: &mut Window) {
        let scale = window.scale_factor();
        let theme_generation = opentaskbar_design::theme::ThemeManager::generation();
        let custom_descriptors = widgets::custom_widgets::descriptors_arc();
        if gallery
            && self.widget_previews.as_ref().is_some_and(|p| {
                p.matches(&self.settings, dark, theme_generation, scale)
                    && Arc::ptr_eq(&p.custom_descriptors, &custom_descriptors)
            })
        {
            return;
        }
        if let Some(old) = self.widget_previews.take() {
            for chip in old.chips.borrow().values() {
                if let Some(Some(image)) = chip.image.get()
                    && let Err(error) = window.drop_image(image.clone())
                {
                    opentaskbar_core::log::error(format!("Widget preview release failed: {error}"));
                }
            }
        }
        if gallery {
            self.widget_previews = Some(Rc::new(WidgetPreviews {
                original: self.settings.clone(),
                expanded: expanded_settings(&self.settings),
                dark,
                theme_generation,
                scale,
                custom_descriptors,
                fit: opentaskbar_design::widget_fit_scale(
                    opentaskbar_ui::layout::size_profile(&self.settings).shelf,
                ),
                chips: RefCell::new(HashMap::new()),
            }));
        }
    }

    pub(crate) fn render_widget_preview(&self, id: &str) -> AnyElement {
        self.render_chip_preview(id, id, None)
    }

    pub(super) fn render_chip_preview(
        &self,
        id: &str,
        cache_key: &str,
        appearance: Option<opentaskbar_core::settings::WirelessBatteryAppearance>,
    ) -> AnyElement {
        let Some(previews) = self.widget_previews.clone() else {
            return div().into_any_element();
        };
        let cached = previews.chips.borrow().get(cache_key).cloned();
        let chip = if let Some(chip) = cached {
            chip
        } else {
            let settings = &previews.expanded;
            let profile = opentaskbar_ui::layout::size_profile(settings);
            let (mut spec, data) = preview_spec(&self.widget_runtime, id, settings, previews.dark);
            if let (
                Some(choice),
                WidgetChipSpec::Bluetooth {
                    appearance,
                    devices,
                    tier,
                },
            ) = (appearance, &mut spec)
            {
                *appearance = choice;
                *tier = opentaskbar_ui::chip_spec::WirelessBatterySizeTier::Compact;
                devices.truncate(2);
                if let Some(device) = devices.get_mut(1).filter(|d| d.id == "preview-bt") {
                    device.percent = 62;
                    device.state = opentaskbar_ui::chip_spec::WirelessChipState::Charging;
                }
            }
            let base = self
                .widget_runtime
                .widget_width_dips_for_density(id, settings, 1.0);
            let width = preview_width_for_spec(&spec, base, settings, 1.0);
            let chip = Rc::new(PreviewChip {
                spec,
                data,
                width,
                height: if appearance.is_some() {
                    40.0
                } else {
                    profile.cell / previews.fit
                },
                image: OnceCell::new(),
            });
            previews
                .chips
                .borrow_mut()
                .insert(cache_key.to_owned(), chip.clone());
            chip
        };
        let fit = if appearance.is_some() {
            0.78
        } else {
            previews.fit
        };
        let width = chip.width * fit;
        let height = chip.height * fit;
        gpui::canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                if bounds.intersect(&window.content_mask().bounds).is_empty() {
                    return;
                }
                let image = chip.image.get_or_init(|| {
                    let settings = &previews.expanded;
                    let result = match crate::chip_preview_renderer() {
                        Some(renderer) => renderer.paint_widget_chip(
                            &chip.spec,
                            &chip.data,
                            chip.width,
                            chip.height,
                            previews.scale * fit,
                            previews.dark,
                            settings
                                .widget_border_color
                                .as_deref()
                                .and_then(opentaskbar_design::parse_hex_rgb),
                            settings.widget_border_thickness.clamp(0.0, 8.0) as f32,
                            ChipChrome::for_dock(settings),
                        ),
                        None => Err(windows::Win32::Foundation::E_FAIL.into()),
                    };
                    match result {
                        Ok(pixels) => {
                            Some(Arc::new(gpui::RenderImage::new(vec![image::Frame::new(
                                pixels,
                            )])))
                        }
                        Err(error) => {
                            opentaskbar_core::log::error(format!("Widget preview failed: {error}"));
                            None
                        }
                    }
                });
                if let Some(image) = image {
                    let scale = (f32::from(bounds.size.width) / chip.width).min(fit);
                    let size = gpui::size(px(chip.width * scale), px(chip.height * scale));
                    let rect = gpui::Bounds::centered_at(bounds.center(), size);
                    if let Err(error) = window.paint_image(
                        rect,
                        rect,
                        gpui::Corners::default(),
                        image.clone(),
                        0,
                        false,
                    ) {
                        opentaskbar_core::log::error(format!(
                            "Widget preview paint failed: {error}"
                        ));
                    }
                }
            },
        )
        .w(px(width))
        .max_w(gpui::relative(1.0))
        .min_w_0()
        .h(px(height))
        .into_any_element()
    }
}

fn preview_spec(
    runtime: &widgets::WidgetRuntime,
    id: &str,
    settings: &DockSettings,
    is_dark: bool,
) -> (WidgetChipSpec, ChipPaintData) {
    // These chips normally publish side data to live paint caches. Keep preview
    // artwork and drive ratios local, including while the editor is open.
    match id {
        "storage" => {
            let (drives, ratios) = widgets::build_storage_chip_drives(
                &[
                    widgets::telemetry::DriveSpace {
                        letter: 'C',
                        free_gb: 100.0,
                        total_gb: 256.0,
                    },
                    widgets::telemetry::DriveSpace {
                        letter: 'D',
                        free_gb: 302.0,
                        total_gb: 512.0,
                    },
                ],
                false,
                false,
            );
            return (
                WidgetChipSpec::Storage { drives },
                ChipPaintData::Storage(ratios),
            );
        }
        "media" => {
            let progress = 84.0 / 222.0;
            return (
                WidgetChipSpec::Media {
                    title: "Midnight Drive".into(),
                    artist: loc::t(loc::Key::WidgetPreviewSampleData).to_owned(),
                    position_text: "1:24".into(),
                    duration_text: "3:42".into(),
                    progress,
                },
                ChipPaintData::Media(widgets::MediaChipHint {
                    has_media: true,
                    playing: true,
                    progress,
                    cover_pixels: Some(widgets::media_ambient::sample_preview_artwork()),
                    timeline_status: widgets::telemetry::TimelineStatus::Ready,
                    ..Default::default()
                }),
            );
        }
        _ => {}
    }
    let spec = if id == "screentime" {
        opentaskbar_widgets_ui::screen_time::sample_screen_time_chip_spec()
    } else {
        runtime.chip_spec(id, settings, is_dark)
    };
    with_preview_fixtures(runtime, id, settings, is_dark, spec)
}

fn with_preview_fixtures(
    runtime: &widgets::WidgetRuntime,
    id: &str,
    settings: &DockSettings,
    is_dark: bool,
    mut spec: WidgetChipSpec,
) -> (WidgetChipSpec, ChipPaintData) {
    let pal = opentaskbar_design::active_palette(is_dark);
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
                match id {
                    "dev_github_activity" => {
                        "14d".clone_into(primary);
                        *heatmap_strip =
                            Some(opentaskbar_widgets_ui::developer::sample_heatmap_cells(
                                "dev_github_activity",
                            ));
                    }
                    "dev_github_overview" => {
                        *primary = opentaskbar_widgets_ui::developer::sample_stars_value();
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
                        *secondary = Some(loc::t(loc::Key::GitStatusChangedFiles.arg("3")));
                    }
                    _ => {
                        let _ = icon;
                    }
                }
            }
        }
        WidgetChipSpec::Custom { value, .. }
            if opentaskbar_widgets::telemetry::DeveloperWidget::from_id(id).is_some()
                && matches!(value.as_str(), "—" | "…") =>
        {
            *value = opentaskbar_widgets_ui::developer::sample_value(id);
        }
        WidgetChipSpec::GitHubPrIssues {
            prs,
            issues,
            available,
            issues_muted,
        } if (!*available
            && opentaskbar_widgets_ui::canonical_widget_id(id) != "githubactivity")
            || (opentaskbar_widgets_ui::canonical_widget_id(id) == "githubactivity"
                && github_activity_preview_needs_fixture(
                    &runtime.github_activity_display_for_id(id),
                )) =>
        {
            *available = true;
            *issues_muted = false;
            "4".clone_into(prs);
            "7".clone_into(issues);
        }
        WidgetChipSpec::GitHubStars {
            stars,
            delta,
            sparkline,
            available,
        } if !*available => {
            *available = true;
            *stars = opentaskbar_widgets_ui::developer::sample_stars_value();
            *delta = Some("+14".to_owned());
            *sparkline = vec![0.12, 0.18, 0.24, 0.36, 0.42, 0.58, 0.72, 0.85, 1.0];
        }
        WidgetChipSpec::Heatmap { cells, .. } if cells.iter().all(|&c| c == 0) => {
            *cells = opentaskbar_widgets_ui::developer::sample_heatmap_cells(id);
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
            *available = true;
            *icon_color = pal.warning;
            *kind = opentaskbar_widgets_ui::WeatherKind::Clear;
            "22°".clone_into(temp);
            "Ankara".clone_into(place);
            loc::t(loc::Key::WeatherClear).clone_into(condition);
            *today_range = Some("18° / 24°".to_owned());
        }
        WidgetChipSpec::BatteryLiquid {
            present,
            percent,
            charging,
            ..
        } if !*present => {
            *present = true;
            *percent = 78;
            *charging = true;
        }
        WidgetChipSpec::Bluetooth { devices, .. } if devices.is_empty() => {
            use opentaskbar_ui::chip_spec::{BluetoothChipDevice, WirelessChipState};
            devices.push(BluetoothChipDevice::simple(
                "preview-mouse",
                loc::t("WirelessBatterySampleMouse"),
                widgets::telemetry::BluetoothDeviceKind::Mouse,
                84,
                WirelessChipState::Normal,
            ));
            let mut earbuds = BluetoothChipDevice::simple(
                "preview-bt",
                loc::t("WirelessBatterySampleEarbuds"),
                widgets::telemetry::BluetoothDeviceKind::Headphones,
                76,
                WirelessChipState::Normal,
            );
            earbuds.is_earbuds = true;
            devices.push(earbuds);
            devices.push(BluetoothChipDevice::simple(
                "preview-keyboard",
                loc::t("WirelessBatterySampleKeyboard"),
                widgets::telemetry::BluetoothDeviceKind::Keyboard,
                16,
                WirelessChipState::Low,
            ));
        }

        WidgetChipSpec::SystemStats { columns } => {
            use opentaskbar_ui::chip_spec::SystemStatColumn;
            if stats_preview_needs_fixture(columns) {
                let show_cpu = settings.stats_meters & 1 != 0;
                let show_ram = settings.stats_meters & 2 != 0;
                let show_gpu = settings.stats_meters & 16 != 0;
                let show_gpu_temp = settings.stats_meters & 32 != 0;
                if show_cpu || show_ram || show_gpu || show_gpu_temp {
                    columns.clear();
                    for (show, key, pct, color) in [
                        (show_cpu, loc::Key::StatsCpuShort, 24, pal.widget_blue),
                        (show_ram, loc::Key::StatsRamShort, 50, pal.widget_accent),
                        (show_gpu, loc::Key::StatsGpuShort, 37, pal.success),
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
                        let unit = widgets::weather_unit(settings);
                        columns.push(SystemStatColumn {
                            label: loc::t(match unit {
                                opentaskbar_core::settings::TemperatureUnit::Celsius
                                | opentaskbar_core::settings::TemperatureUnit::Unknown => {
                                    loc::Key::GpuCelsius
                                }
                                opentaskbar_core::settings::TemperatureUnit::Fahrenheit => {
                                    loc::Key::GpuFahrenheit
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
            "12.4 MB/s".clone_into(down);
            "2.1 MB/s".clone_into(up);
            *down_history = vec![0.25, 0.6, 0.45, 0.8, 0.5, 0.9, 0.7, 0.55];
            *up_history = vec![0.2, 0.3, 0.5, 0.25, 0.4, 0.6, 0.3, 0.45];
        }
        WidgetChipSpec::AiDual { rows, .. } => {
            for (index, (_, used, color, reset)) in rows.iter_mut().enumerate() {
                if used.is_none() {
                    *used = Some(if index == 0 { 0.36 } else { 0.62 });
                    *color = pal.accent;
                    "2h".clone_into(reset);
                }
            }
        }
        WidgetChipSpec::AiOpenCode { columns } => {
            for (_, value, used, color, reset) in columns {
                if used.is_none() {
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
            *value_text = widgets::format_percent(58);
            "2h".clone_into(meta_text);
            *used = Some(0.42);
        }
        WidgetChipSpec::AiBalance { value_text, .. }
            if matches!(value_text.as_str(), "" | "-" | "—" | "…") =>
        {
            "$12.50".clone_into(value_text);
        }
        WidgetChipSpec::Analytics {
            provider_id,
            value_text,
            trend_text,
            trend_positive,
            ..
        } if value_text == "-" || value_text == "—" || value_text == "…" => {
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
            configured, live, ..
        }
        | WidgetChipSpec::Kick {
            configured, live, ..
        } => {
            *configured = true;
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
            configured,
            playback,
            ambient,
            label,
            ..
        } => {
            *configured = true;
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
            *configured = true;
            let lang = loc::language();
            match platform {
                opentaskbar_widgets::telemetry::SocialFollowerPlatform::Twitch => {
                    if handle.is_empty() {
                        "@denizplays".clone_into(handle);
                    }
                    *primary_count =
                        opentaskbar_widgets::telemetry::format_social_compact_count_for_locale(
                            48_240, lang,
                        );
                }
                opentaskbar_widgets::telemetry::SocialFollowerPlatform::Kick => {
                    if handle.is_empty() {
                        "@eceatolye".clone_into(handle);
                    }
                    *primary_count =
                        opentaskbar_widgets::telemetry::format_social_compact_count_for_locale(
                            12_680, lang,
                        );
                }
                opentaskbar_widgets::telemetry::SocialFollowerPlatform::YouTube => {
                    if handle.is_empty() {
                        "@kentarsivi".clone_into(handle);
                    }
                    *primary_count =
                        opentaskbar_widgets::telemetry::format_social_compact_count_for_locale(
                            134_500, lang,
                        );
                }
                opentaskbar_widgets::telemetry::SocialFollowerPlatform::Instagram => {
                    if handle.is_empty() {
                        "@arda.dev".clone_into(handle);
                    }
                    *secondary_count = Some("312".to_owned());
                    *primary_count =
                        opentaskbar_widgets::telemetry::format_social_compact_count_for_locale(
                            18_940, lang,
                        );
                }
                opentaskbar_widgets::telemetry::SocialFollowerPlatform::X => {
                    if handle.is_empty() {
                        "@kspinf".clone_into(handle);
                    }
                    *secondary_count = Some("248".to_owned());
                    *primary_count =
                        opentaskbar_widgets::telemetry::format_social_compact_count_for_locale(
                            6_890, lang,
                        );
                }
            }
        }
        WidgetChipSpec::Custom { value, .. }
            if value.is_empty() || value == "-" || value == "—" =>
        {
            "42".clone_into(value);
        }
        WidgetChipSpec::IslandProductivity(
            widgets::island_productivity::ProductivityChip::Notes { latest, count },
        ) => {
            loc::t(loc::Key::CalendarSampleMeeting).clone_into(latest);
            *count = 3;
        }
        WidgetChipSpec::IslandProductivity(
            widgets::island_productivity::ProductivityChip::Clipboard { latest },
        ) => {
            "opentaskbar".clone_into(latest);
        }
        WidgetChipSpec::Timed { text, .. } if id == "stopwatch" => {
            "02:34.56".clone_into(text);
        }
        WidgetChipSpec::Email {
            signed_out,
            address,
            unread_count,
            ..
        } if *signed_out || unread_count.is_none() => {
            *signed_out = false;
            "mail@example.com".clone_into(address);
            *unread_count = Some(5);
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
            *available = true;
            *period = Some(opentaskbar_widgets::telemetry::PrayerPeriod::Asr);
            loc::t(loc::Key::PrayerMaghrib).clone_into(next_name);
            "17:41".clone_into(next_time);
            *countdown = Some(loc::t(loc::Key::PrayerRemaining.arg("42")));
            "Ankara".clone_into(city);
            *status = None;
        }
        WidgetChipSpec::Brightness {
            percent,
            monitor_count,
            ..
        } if percent.is_none() => {
            *percent = Some(75);
            *monitor_count = 2;
        }
        WidgetChipSpec::PowerMode {
            mode,
            label,
            available,
        } if !*available => {
            *mode = opentaskbar_ui::chip_spec::PowerModeChipLevel::Balanced;
            *label = loc::t("PowerModeShortBalanced").into();
            *available = true;
        }
        _ => {}
    }
    (spec, ChipPaintData::Live)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wireless_preview_cache_tracks_appearance_theme_and_scale() {
        use opentaskbar_core::settings::WirelessBatteryAppearance as Look;
        let mut settings = DockSettings::default();
        let cache = WidgetPreviews {
            original: settings.clone(),
            expanded: expanded_settings(&settings),
            dark: true,
            theme_generation: 7,
            scale: 1.0,
            fit: 1.0,
            custom_descriptors: Arc::default(),
            chips: RefCell::new(HashMap::new()),
        };
        assert!(cache.matches(&settings, true, 7, 1.0));
        assert!(!cache.matches(&settings, false, 7, 1.0));
        assert!(!cache.matches(&settings, true, 8, 1.0));
        assert!(!cache.matches(&settings, true, 7, 1.5));
        let runtime = preview_runtime(&settings);
        for choice in Look::ALL {
            settings.wireless_battery_appearance = choice;
            assert_eq!(
                cache.matches(&settings, true, 7, 1.0),
                choice == Look::Classic
            );
            for dark in [false, true] {
                let (spec, _) = preview_spec(
                    &runtime,
                    "bluetoothbattery",
                    &expanded_settings(&settings),
                    dark,
                );
                assert!(
                    matches!(spec, WidgetChipSpec::Bluetooth { appearance, ref devices, .. } if appearance == choice && !devices.is_empty())
                );
            }
        }
    }

    #[test]
    fn gallery_uses_expanded_specs_without_changing_dock_settings() {
        let mut source = DockSettings {
            global_widget_density: WidgetDensityMode::Compact,
            ..DockSettings::default()
        };
        source
            .extra
            .insert("WeatherCompactMode".into(), true.into());
        source
            .extra
            .insert("NetSpeedCompactMode".into(), true.into());
        source.set_brightness_show_percent(false);
        let settings = expanded_settings(&source);
        let runtime = preview_runtime(&settings);
        let spec = |id| preview_spec(&runtime, id, &settings, true).0;
        assert!(matches!(
            spec("weather"),
            WidgetChipSpec::Weather {
                available: true,
                icon_only: false,
                ..
            }
        ));
        assert!(matches!(
            spec("netspeed"),
            WidgetChipSpec::NetSpeed { compact: false, .. }
        ));
        assert!(matches!(
            spec("battery"),
            WidgetChipSpec::BatteryLiquid { present: true, .. }
        ));
        assert!(
            matches!(spec("stats"), WidgetChipSpec::SystemStats { columns } if columns.iter().any(|c| c.ratio > 0.0))
        );
        assert!(
            matches!(spec("currency"), WidgetChipSpec::Currency { pair, rate: None, .. } if pair == "USD/TRY")
        );
        assert_eq!(source.global_widget_density, WidgetDensityMode::Compact);
        assert!(!source.brightness_show_percent());
        assert!(widgets::setting_bool(&source, "WeatherCompactMode", false));
    }

    #[test]
    fn battery_preview_only_fills_in_for_missing_hardware() {
        let settings = DockSettings::default();
        let runtime = preview_runtime(&settings);
        let battery = |present| {
            let spec = WidgetChipSpec::BatteryLiquid {
                present,
                percent: 0,
                charging: false,
                wave_phase: 0.0,
            };
            with_preview_fixtures(&runtime, "battery", &settings, true, spec).0
        };
        assert!(matches!(
            battery(false),
            WidgetChipSpec::BatteryLiquid {
                present: true,
                percent: 78,
                charging: true,
                ..
            }
        ));
        assert!(matches!(
            battery(true),
            WidgetChipSpec::BatteryLiquid {
                present: true,
                percent: 0,
                charging: false,
                ..
            }
        ));
    }

    #[test]
    fn preview_supplies_the_painters_drive_and_media_data() {
        let settings = DockSettings::default();
        let runtime = preview_runtime(&settings);
        let (WidgetChipSpec::Storage { drives }, ChipPaintData::Storage(ratios)) =
            preview_spec(&runtime, "storage", &settings, true)
        else {
            panic!("missing drives")
        };
        assert_eq!(drives.len(), 2);
        for (letter, label) in drives {
            assert!(label.contains(" / "));
            assert!(
                ratios
                    .get(&letter)
                    .is_some_and(|ratio| (0.0..1.0).contains(ratio))
            );
        }
        let (WidgetChipSpec::Media { progress, .. }, ChipPaintData::Media(hint)) =
            preview_spec(&runtime, "media", &settings, true)
        else {
            panic!("missing media")
        };
        assert!(hint.has_media && hint.cover_pixels.is_some() && hint.timeline_status.is_ready());
        assert_eq!(hint.progress, progress);
    }

    #[test]
    fn preview_fixture_does_not_replace_valid_zero_telemetry() {
        let zero_stat = opentaskbar_ui::chip_spec::SystemStatColumn {
            label: "CPU",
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
        let unavailable = loc::t(loc::Key::SystemDataUnavailable);
        assert!(net_preview_needs_fixture(unavailable, unavailable, true));
        assert!(!net_preview_needs_fixture(unavailable, unavailable, false));
    }

    #[test]
    fn preview_width_uses_the_rendered_spec_not_cached_runtime_counts() {
        use opentaskbar_core::settings::DockSettings;
        use opentaskbar_ui::chip_spec::{SystemStatColumn, WidgetChipSpec};

        let settings = DockSettings::default();
        let columns = ["CPU", "RAM", "GPU", "GPU °C"]
            .into_iter()
            .map(|label| SystemStatColumn {
                label,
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
            appearance: opentaskbar_core::settings::WirelessBatteryAppearance::Classic,
            tier: opentaskbar_ui::chip_spec::WirelessBatterySizeTier::Compact,
            devices: vec![
                opentaskbar_ui::chip_spec::BluetoothChipDevice::simple(
                    "m",
                    "Mouse",
                    widgets::telemetry::BluetoothDeviceKind::Mouse,
                    84,
                    opentaskbar_ui::chip_spec::WirelessChipState::Normal,
                ),
                opentaskbar_ui::chip_spec::BluetoothChipDevice::simple(
                    "g",
                    "Device",
                    widgets::telemetry::BluetoothDeviceKind::Generic,
                    62,
                    opentaskbar_ui::chip_spec::WirelessChipState::Normal,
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
            sky_time: opentaskbar_ui::atmosphere::SkyTime::default(),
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
        let clean = opentaskbar_widgets_ui::GitStatusDisplay {
            changed_files: Some(0),
            ..opentaskbar_widgets_ui::GitStatusDisplay::default()
        };
        let unconfigured = opentaskbar_widgets_ui::GitStatusDisplay::default();
        assert!(!git_status_preview_needs_fixture(&clean));
        assert!(git_status_preview_needs_fixture(&unconfigured));
    }

    #[test]
    fn github_activity_preview_preserves_real_zero_counts() {
        let clean = opentaskbar_widgets_ui::GitHubActivityDisplay {
            open_pull_requests: Some(0),
            open_issues: Some(0),
            reviews_requested: Some(0),
            ..opentaskbar_widgets_ui::GitHubActivityDisplay::default()
        };
        assert!(!github_activity_preview_needs_fixture(&clean));
        assert!(github_activity_preview_needs_fixture(
            &opentaskbar_widgets_ui::GitHubActivityDisplay::default()
        ));
    }

    #[test]
    fn dev_github_activity_sample_heatmap_has_thirty_cells() {
        let cells = opentaskbar_widgets_ui::developer::sample_heatmap_cells("dev_github_activity");
        assert_eq!(cells.len(), 30);
        assert!(cells.iter().any(|&level| level > 0));
    }

    #[test]
    fn preview_spec_dev_github_activity_shows_sample_heatmap() {
        let settings = DockSettings::default();
        let runtime = preview_runtime(&settings);
        let (spec, _) = preview_spec(&runtime, "dev_github_activity", &settings, true);
        assert!(matches!(
            spec,
            WidgetChipSpec::IslandDevPill {
                ref primary,
                heatmap_strip: Some(cells),
                ..
            } if primary == "14d" && cells.len() == 30 && cells.iter().any(|&cell| cell > 0)
        ));
    }

    #[test]
    fn preview_spec_github_pr_issues_uses_sample_counts_when_unconfigured() {
        let settings = DockSettings::default();
        let runtime = preview_runtime(&settings);
        for id in ["dev_github_notifications", "githubactivity"] {
            let (spec, _) = preview_spec(&runtime, id, &settings, true);
            assert!(
                matches!(
                    spec,
                    WidgetChipSpec::GitHubPrIssues {
                        ref prs,
                        ref issues,
                        available: true,
                        issues_muted: false,
                    } if prs == "4" && issues == "7"
                ),
                "{id}"
            );
        }
    }

    #[test]
    fn preview_spec_githubactivity_preserves_real_zero_counts() {
        let settings = DockSettings::default();
        let runtime = preview_runtime(&settings);
        if let Ok(mut guard) = runtime.github_activity.lock() {
            guard.snapshot = Some(widgets::telemetry::GitHubActivitySnapshot {
                repository: "owner/repo".to_owned(),
                account_login: "octocat".to_owned(),
                open_pull_requests: 0,
                open_issues: 0,
                reviews_requested: 0,
                latest_workflow: None,
                pull_requests: Vec::new(),
                issues: Vec::new(),
                reviews: Vec::new(),
                retrieved_at_unix: 0,
            });
            guard.state = widgets::telemetry::GitHubActivityState::Available;
        }
        let (spec, _) = preview_spec(&runtime, "githubactivity", &settings, true);
        assert!(matches!(
            spec,
            WidgetChipSpec::GitHubPrIssues {
                ref prs,
                ref issues,
                available: true,
                issues_muted: false,
            } if prs == "0" && issues == "0"
        ));
    }

    #[test]
    fn period_progress_previews_render_day_progress_specs() {
        use opentaskbar_core::settings::PeriodProgressChipMode;
        let mut settings = DockSettings::default();
        let runtime = preview_runtime(&settings);
        for id in [
            "dayprogress",
            "weekprogress",
            "monthprogress",
            "yearprogress",
        ] {
            for (mode, expected_w) in [
                (PeriodProgressChipMode::Both, 112.0),
                (PeriodProgressChipMode::Bar, 76.0),
                (PeriodProgressChipMode::Percent, 52.0),
            ] {
                settings.set_period_progress_chip_mode(id, mode);
                let (spec, _) = preview_spec(&runtime, id, &settings, true);
                assert!(
                    matches!(spec, WidgetChipSpec::DayProgress { mode: actual, .. } if actual == mode),
                    "{id} {mode:?}"
                );
                let width = preview_width_for_spec(&spec, 112.0, &settings, 1.0);
                assert!(
                    (width - expected_w).abs() < f32::EPSILON,
                    "{id} {mode:?} preview width: {width}"
                );
            }
        }
    }
}
