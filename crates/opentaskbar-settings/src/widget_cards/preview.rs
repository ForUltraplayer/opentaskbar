#![allow(clippy::unreadable_literal)]
use crate::*;
use opentaskbar_core::settings::{DockSettings, ScreenTimeChipStyle, WidgetDensityMode};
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

fn net_preview_needs_fixture(
    net: &widgets::telemetry::NetSpeedSampler,
    history_missing: bool,
) -> bool {
    history_missing && net.rx_bps.is_none() && net.tx_bps.is_none()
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
            appearance,
            time,
            date,
            weekday,
            ..
        } => {
            use opentaskbar_core::settings::ClockAppearance;
            if appearance.resolved() != ClockAppearance::Original {
                let mut temp = settings.clone();
                temp.clock_appearance = appearance.resolved();
                return widgets::clock_width_dips(&temp) * density;
            }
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
        WidgetChipSpec::SystemStats {
            columns,
            appearance,
            temp_text,
            ..
        } => {
            if appearance.is_original() {
                widgets::stats_width_dips(columns.len().clamp(1, 4) as u8)
            } else {
                widgets::stats_width_dips_for_appearance(
                    *appearance,
                    columns.len().clamp(1, 3) as u8,
                    temp_text.is_some(),
                )
            }
        }
        WidgetChipSpec::NetSpeed {
            appearance,
            compact,
            show_icon,
            ..
        } => widgets::netspeed_width_dips_for(*appearance, *compact, *show_icon),
        WidgetChipSpec::Storage {
            drives,
            appearance,
            entries,
            all_entries,
            ..
        } => {
            if appearance.is_original() {
                widgets::storage_width_dips_for(
                    drives.len(),
                    widgets::setting_bool(settings, "StorageCompactMode", false),
                    resolve_widget_density(settings, "storage") == WidgetDensityMode::Compact,
                )
            } else {
                let shown = entries.len().max(1);
                let total = all_entries.len().max(shown);
                widgets::storage_width_dips_for_appearance(
                    *appearance,
                    shown,
                    total,
                    widgets::setting_bool(settings, "StorageCompactMode", false),
                    resolve_widget_density(settings, "storage") == WidgetDensityMode::Compact,
                )
            }
        }
        WidgetChipSpec::Bluetooth {
            appearance,
            tier,
            devices,
        } => opentaskbar_ui::chip_spec::bluetooth_chip_width_dips(*appearance, *tier, devices),
        WidgetChipSpec::AiOpenCode {
            appearance,
            show_reset,
            compact,
            ..
        } => widgets::opencode::opencode_width_dips(*appearance, *compact, *show_reset),
        WidgetChipSpec::Brightness { show_percent, .. } => {
            let w = widgets::brightness_width_dips(*show_percent) * density;
            return if *show_percent { w } else { w.max(48.0) };
        }
        WidgetChipSpec::DayProgress { mode, .. } => widgets::period_progress_width_dips(*mode),
        WidgetChipSpec::Media { .. } => {
            return opentaskbar_ui::media_style::media_chip_width_dips(
                settings.media_chip_style(),
                settings.media_title_width(),
                true,
            );
        }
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

/// Room for a chip in the preview box of a picker card, in DIPs.
const CARD_CHIP_WIDTH: f32 = 227.0;

/// Width that shows `spec` whole. The painter measures with the fonts it paints with;
/// estimated text falls a few DIPs short, and the look then gives up its own shape.
fn preview_chip_width(
    spec: &WidgetChipSpec,
    base: f32,
    settings: &DockSettings,
    height: f32,
) -> f32 {
    let estimate = preview_width_for_spec(spec, base, settings, 1.0);
    match crate::chip_preview_renderer() {
        Some(renderer) => renderer.widget_chip_width(spec, estimate, height),
        None => estimate,
    }
}

/// Width of the large preview above the settings of a widget. A usage look keeps the size
/// it has always had there, which leaves the reset time out, but never less than the look
/// itself needs.
fn live_preview_width(
    spec: &WidgetChipSpec,
    base: f32,
    settings: &DockSettings,
    height: f32,
) -> f32 {
    let WidgetChipSpec::AiStyled {
        base: chip,
        appearance,
        show_reset: true,
    } = spec
    else {
        return preview_chip_width(spec, base, settings, height);
    };
    let look = WidgetChipSpec::AiStyled {
        base: chip.clone(),
        appearance: *appearance,
        show_reset: false,
    };
    preview_width_for_spec(spec, base, settings, 1.0)
        .max(preview_chip_width(&look, base, settings, height))
}

/// Gives the cards of one widget the same telling sample where its own state would leave
/// them all empty: no switch on, an idle timer or session, a period that has just begun.
fn fill_card_sample(spec: &mut WidgetChipSpec, id: &str) {
    use opentaskbar_ui::atmosphere::CaffeineMood;
    use opentaskbar_ui::chip_look::{ChipLookData, permille};
    const SWITCHES: [bool; 3] = [true, false, true];
    const PASSED: f32 = 0.62;
    let telling = 200..=850;
    let (hours_left, days_left) = match widgets::registry::canonical_widget_id(id) {
        "weekprogress" => (0, 3),
        "monthprogress" => (0, 11),
        "yearprogress" => (0, 139),
        _ => (9, 0),
    };
    let base = match spec {
        WidgetChipSpec::Styled { base, data, .. } => {
            match data {
                ChipLookData::Controls { on, .. } if *on == [false; 3] => *on = SWITCHES,
                ChipLookData::Period {
                    percent,
                    left,
                    share,
                    ..
                } if !telling.contains(share) => {
                    *share = permille(PASSED);
                    *percent = widgets::format_percent(62);
                    *left = if hours_left > 0 {
                        loc::t(loc::Key::DayProgressRemaining.arg(&hours_left.to_string()))
                    } else {
                        loc::t(loc::Key::PeriodProgressRemainingDays.arg(&days_left.to_string()))
                    };
                }
                _ => {}
            }
            &mut **base
        }
        base => base,
    };
    match base {
        WidgetChipSpec::QuickSettings { pills, .. } if pills.iter().all(|(_, on)| !on) => {
            for ((_, on), sample) in pills.iter_mut().zip(SWITCHES) {
                *on = sample;
            }
        }
        WidgetChipSpec::DayProgress {
            ratio,
            percent,
            unit,
            ..
        } if !telling.contains(&permille(*ratio)) => {
            *ratio = PASSED;
            *percent = widgets::format_percent(62);
            let left = if hours_left > 0 {
                loc::t(loc::Key::WidgetDurationHour.arg(&hours_left.to_string()))
            } else {
                loc::t(loc::Key::WidgetDurationDay.arg(&days_left.to_string()))
            };
            let name = unit.split(" · ").next().unwrap_or_default();
            *unit = format!("{name} · {left}");
        }
        WidgetChipSpec::Timed {
            is_focus,
            running: running @ false,
            text,
        } if widgets::registry::canonical_widget_id(id) != "stopwatch" => {
            *running = true;
            *text = widgets::format_mm_secs(if *is_focus {
                widgets::preview_fixtures::SAMPLE_FOCUS_REMAINING_SECS
            } else {
                widgets::preview_fixtures::SAMPLE_COUNTDOWN_REMAINING_SECS
            });
        }
        WidgetChipSpec::Awake {
            mood: mood @ CaffeineMood::Off,
            remaining,
            ..
        } => {
            *mood = CaffeineMood::ActiveTimed;
            *remaining = Some(widgets::awake::duration_label(u64::from(
                widgets::preview_fixtures::SAMPLE_AWAKE_MINUTES,
            )));
        }
        _ => {}
    }
}

/// Time left on the samples of a running countdown and focus round, and of a Keep Awake
/// session, sourced from `widgets::preview_fixtures`.
const AWAKE_SAMPLE_MINUTES: u64 = widgets::preview_fixtures::SAMPLE_AWAKE_MINUTES as u64;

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
    let mut runtime = widgets::WidgetRuntime::for_preview(settings);
    runtime.cpu_pct = 24;
    runtime.ram_pct = 50;
    runtime.gpu_pct = 37;
    runtime.gpu_temp_c = Some(68);
    runtime.gpu_samples = 2;
    runtime.radio_loading = false;
    runtime.wifi_on = true;
    runtime.bluetooth_on = true;
    runtime.set_preview_battery(Some(
        widgets::BatteryPreviewState::Normal75.to_battery_info(),
    ));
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
    settings
}

struct PreviewChip {
    spec: WidgetChipSpec,
    data: ChipPaintData,
    width: f32,
    height: f32,
    glass: Option<u32>,
    image: OnceCell<Option<Arc<gpui::RenderImage>>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum ResourcePreviewOverride {
    Stats(opentaskbar_core::settings::SystemStatsAppearance),
    Storage(opentaskbar_core::settings::StorageAppearance),
    Weather(opentaskbar_core::settings::WeatherAppearance),
}

/// Cache key slice for per-widget personalization so preview entries invalidate
/// whenever a widget's chip part layout, button order or glass tint changes.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct PersonalPreviewKey {
    parts: Option<[(opentaskbar_core::settings::ChipPart, bool); 4]>,
    buttons: Option<opentaskbar_core::settings::QuickSettingsOrder>,
    glass: Option<(String, u8)>,
}

impl PersonalPreviewKey {
    fn for_widget(id: &str, settings: &DockSettings) -> Option<Self> {
        let personal = settings.widget_personal(id)?;
        let parts = personal.layout.as_ref().map(|layout| {
            let mut iter = layout.parts();
            std::array::from_fn(|_| {
                iter.next()
                    .unwrap_or((opentaskbar_core::settings::ChipPart::Icon, true))
            })
        });
        let glass = personal
            .glass
            .as_ref()
            .map(|glass| (glass.color.clone(), glass.opacity));
        let buttons = personal.buttons;
        (parts.is_some() || buttons.is_some() || glass.is_some()).then_some(Self {
            parts,
            buttons,
            glass,
        })
    }
}

fn widget_preview_key(id: &str, settings: &DockSettings) -> PreviewKey {
    PreviewKey::Widget(id.to_owned(), PersonalPreviewKey::for_widget(id, settings))
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum PreviewKey {
    Widget(String, Option<PersonalPreviewKey>),
    Override(&'static str, ResourcePreviewOverride),
    NetSpeedAppearance(opentaskbar_core::settings::NetSpeedAppearance),
    OpenCodeAppearance(opentaskbar_core::settings::OpenCodeAppearance),
    AiAppearance(&'static str, opentaskbar_core::settings::AiChipAppearance),
    /// Dock chip ID, so each location of a widget keeps its own miniature.
    ChipLook(String, opentaskbar_core::settings::ChipLook),
    ClockAppearance(opentaskbar_core::settings::ClockAppearance),
    PowerModeAppearance(opentaskbar_core::settings::PowerModeAppearance),
    WirelessBatteryAppearance(opentaskbar_core::settings::WirelessBatteryAppearance),
}

pub(crate) struct WidgetPreviews {
    original: DockSettings,
    expanded: DockSettings,
    dark: bool,
    theme_generation: u64,
    scale: f32,
    fit: f32,
    custom_descriptors: Arc<Vec<widgets::WidgetDescriptorHandle>>,
    chips: RefCell<HashMap<PreviewKey, Rc<PreviewChip>>>,
    screen_time_styles: RefCell<HashMap<ScreenTimeChipStyle, Rc<PreviewChip>>>,
    media_style_chips:
        RefCell<HashMap<opentaskbar_core::settings::MediaChipStyle, Rc<PreviewChip>>>,
}

impl WidgetPreviews {
    fn new(
        settings: &DockSettings,
        dark: bool,
        theme_generation: u64,
        scale: f32,
        custom_descriptors: Arc<Vec<widgets::WidgetDescriptorHandle>>,
    ) -> Self {
        Self {
            original: settings.clone(),
            expanded: expanded_settings(settings),
            dark,
            theme_generation,
            scale,
            custom_descriptors,
            fit: opentaskbar_design::widget_fit_scale(
                opentaskbar_ui::layout::size_profile(settings).shelf,
            ),
            chips: RefCell::new(HashMap::new()),
            screen_time_styles: RefCell::new(HashMap::new()),
            media_style_chips: RefCell::new(HashMap::new()),
        }
    }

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

    /// Builds the chip one card shows, without rendering it.
    fn build_chip(&self, runtime: &widgets::WidgetRuntime, key: &PreviewKey) -> PreviewChip {
        // A saved part layout composes the live chip from scratch. Applying it to
        // the picker would replace every candidate with the same composition.
        let preset = |id: &str| {
            let mut settings = self.expanded.clone();
            settings.set_chip_part_layout(id, None);
            settings
        };
        let mut settings_override = None;
        let (id, settings): (&str, &DockSettings) = match key {
            PreviewKey::Widget(id, _) => (id.as_str(), &self.expanded),
            PreviewKey::Override(id, ResourcePreviewOverride::Stats(appearance)) => {
                let mut s = preset(id);
                s.stats_appearance = *appearance;
                (*id, &*settings_override.insert(s))
            }
            PreviewKey::Override(id, ResourcePreviewOverride::Storage(appearance)) => {
                let mut s = preset(id);
                s.storage_appearance = *appearance;
                (*id, &*settings_override.insert(s))
            }
            PreviewKey::Override(id, ResourcePreviewOverride::Weather(appearance)) => {
                let mut s = preset(id);
                s.weather_appearance = *appearance;
                (*id, &*settings_override.insert(s))
            }
            PreviewKey::NetSpeedAppearance(choice) => {
                let mut s = preset("netspeed");
                s.net_speed_appearance = *choice;
                ("netspeed", &*settings_override.insert(s))
            }
            PreviewKey::OpenCodeAppearance(choice) => {
                // Bars reads remaining quota, the other looks read usage.
                let mut s = preset("aiusage_opencode");
                s.opencode_appearance = *choice;
                ("aiusage_opencode", &*settings_override.insert(s))
            }
            PreviewKey::AiAppearance(id, appearance) => {
                let mut s = preset(id);
                // Cards stay legible in two columns without the reset tail.
                s.set_ai_widget_style(
                    id,
                    opentaskbar_core::settings::AiWidgetStyle {
                        appearance: *appearance,
                        show_reset: false,
                    },
                );
                (*id, &*settings_override.insert(s))
            }
            PreviewKey::ChipLook(id, look) => {
                let mut s = preset(id);
                s.set_chip_look(id, *look);
                (id.as_str(), &*settings_override.insert(s))
            }
            PreviewKey::ClockAppearance(choice) => {
                let mut s = preset("clock");
                s.clock_appearance = *choice;
                ("clock", &*settings_override.insert(s))
            }
            PreviewKey::PowerModeAppearance(choice) => {
                let mut s = preset("powermode");
                s.power_mode_appearance = *choice;
                ("powermode", &*settings_override.insert(s))
            }
            PreviewKey::WirelessBatteryAppearance(_) => (
                "bluetoothbattery",
                &*settings_override.insert(preset("bluetoothbattery")),
            ),
        };
        let profile = opentaskbar_ui::layout::size_profile(settings);
        let (mut spec, data) = preview_spec(runtime, id, settings, self.dark);
        match (key, &mut spec) {
            // The original card compares with samples, not with a loading text.
            // Isolated preview runtimes also populate unconfigured developer cards.
            (PreviewKey::ChipLook(_, _), spec) => {
                if runtime.is_preview() {
                    widgets::fill_preview_look_sample(spec, id, settings);
                } else {
                    widgets::fill_look_sample(spec, id, settings);
                }
                fill_card_sample(spec, id);
            }
            (
                PreviewKey::NetSpeedAppearance(choice),
                WidgetChipSpec::NetSpeed {
                    appearance,
                    show_icon,
                    ..
                },
            ) => {
                *appearance = *choice;
                // The real chip passes the user's icon preference to the painter
                // for every appearance, so the preview must not hide the icon on
                // wider looks either.
                *show_icon = settings.net_speed_show_icon;
            }
            (
                PreviewKey::OpenCodeAppearance(choice),
                WidgetChipSpec::AiOpenCode {
                    show_reset,
                    compact,
                    ..
                },
            ) => {
                // The reset time is what one of the looks is about.
                *show_reset = matches!(
                    choice,
                    opentaskbar_core::settings::OpenCodeAppearance::Reset
                );
                *compact = false;
            }
            (
                PreviewKey::WirelessBatteryAppearance(choice),
                WidgetChipSpec::Bluetooth {
                    appearance,
                    devices,
                    tier,
                },
            ) => {
                *appearance = *choice;
                *tier = opentaskbar_ui::chip_spec::WirelessBatterySizeTier::Compact;
                devices.truncate(2);
                if let Some(device) = devices.get_mut(1).filter(|d| d.id == "preview-bt") {
                    device.percent = 62;
                    device.state = opentaskbar_ui::chip_spec::WirelessChipState::Charging;
                }
            }
            _ => {}
        }
        let height = match key {
            PreviewKey::Override(_, ResourcePreviewOverride::Weather(_)) => 38.0,
            PreviewKey::Override(_, _) | PreviewKey::WirelessBatteryAppearance(_) => 40.0,
            PreviewKey::Widget(_, _)
            | PreviewKey::NetSpeedAppearance(_)
            | PreviewKey::OpenCodeAppearance(_)
            | PreviewKey::AiAppearance(_, _)
            | PreviewKey::ChipLook(_, _)
            | PreviewKey::ClockAppearance(_)
            | PreviewKey::PowerModeAppearance(_) => profile.cell / self.fit,
        };
        let base = runtime.widget_width_dips_for_density(id, settings, 1.0);
        let mut width = if let PreviewKey::Widget(_, _) = key {
            live_preview_width(&spec, base, settings, height)
        } else {
            preview_chip_width(&spec, base, settings, height)
        };
        // The card shows the forecast as the dock paints it, and the compact variant only
        // when large text would shrink it past reading.
        if matches!(
            key,
            PreviewKey::Override(_, ResourcePreviewOverride::Weather(_))
        ) && width * self.fit_for(key, height) > CARD_CHIP_WIDTH
            && let WidgetChipSpec::Weather {
                style: Some(style), ..
            } = &mut spec
        {
            style.mini = true;
            width = preview_chip_width(&spec, base, settings, height);
        }
        let glass = matches!(key, PreviewKey::Widget(_, _))
            .then(|| {
                let glass = settings.widget_personal(id)?.glass.as_ref()?;
                if glass.opacity == 0 {
                    return None;
                }
                let rgb = glass.rgb()?;
                let alpha = ((u16::from(glass.opacity) * 255 + 50) / 100).min(255) as u8;
                Some(opentaskbar_design::gpui_rgba(rgb, alpha))
            })
            .flatten();
        PreviewChip {
            spec,
            data,
            width,
            height,
            glass,
            image: OnceCell::new(),
        }
    }

    fn screen_time_chip(
        &self,
        runtime: &widgets::WidgetRuntime,
        style: ScreenTimeChipStyle,
    ) -> PreviewChip {
        let settings = &self.expanded;
        let profile = opentaskbar_ui::layout::size_profile(settings);
        let mut spec = opentaskbar_widgets_ui::screen_time::sample_screen_time_chip_spec_with_style(
            settings, style,
        );
        // Style cards are mini samples; the paused marker belongs to the live preview only.
        if let WidgetChipSpec::ScreenTime { paused, .. } = &mut spec {
            *paused = false;
        }
        let base = runtime.widget_width_dips_for_density("screentime", settings, 1.0);
        let height = profile.cell / self.fit;
        let width = preview_chip_width(&spec, base, settings, height);
        PreviewChip {
            spec,
            data: ChipPaintData::Live,
            width,
            height,
            glass: None,
            image: OnceCell::new(),
        }
    }

    fn media_chip(&self, style: opentaskbar_core::settings::MediaChipStyle) -> PreviewChip {
        let settings = &self.expanded;
        let profile = opentaskbar_ui::layout::size_profile(settings);
        let (spec, data) = media_preview_spec_for_style(settings, style);
        let width = opentaskbar_ui::media_style::media_chip_width_dips(
            style,
            settings.media_title_width(),
            true,
        );
        PreviewChip {
            spec,
            data,
            width,
            height: profile.cell / self.fit,
            glass: None,
            image: OnceCell::new(),
        }
    }

    /// Scale a card of this kind shows its chip at.
    fn fit_for(&self, key: &PreviewKey, height: f32) -> f32 {
        match key {
            PreviewKey::Widget(_, _) => self.fit,
            PreviewKey::Override(_, _)
            | PreviewKey::NetSpeedAppearance(_)
            | PreviewKey::WirelessBatteryAppearance(_) => APPEARANCE_CHIP_FIT,
            PreviewKey::OpenCodeAppearance(_) => OPENCODE_CHIP_FIT,
            PreviewKey::AiAppearance(_, _) | PreviewKey::ChipLook(_, _) => APPEARANCE_CHIP_FIT,
            PreviewKey::ClockAppearance(_) | PreviewKey::PowerModeAppearance(_) => {
                (34.0 / height.max(1.0)).min(self.fit).min(0.84)
            }
        }
    }
}

/// Chip scale for the appearance cards that share the standard preview fit
/// (NetSpeed, Wireless Battery, AI, Chip Look and Override samples).
pub(crate) const APPEARANCE_CHIP_FIT: f32 = 0.78;
/// Chip scale for the slightly smaller OpenCode appearance card examples.
pub(crate) const OPENCODE_CHIP_FIT: f32 = 0.72;
const APPEARANCE_PREVIEW_MIN_HEIGHT: f32 = 38.0;

/// Height the appearance card's preview box must reserve for a chip drawn at
/// `chip_fit`. `build_chip` sizes appearance chips from the dock's cell
/// profile (`cell / dock_fit`) and paint draws them at `chip_fit`, so a fixed
/// 38 px box clipped the chip top and bottom on Large and ExtraLarge docks.
/// Smaller docks keep the 38 px minimum.
pub(crate) fn appearance_preview_box_height(settings: &DockSettings, chip_fit: f32) -> f32 {
    let profile = opentaskbar_ui::layout::size_profile(settings);
    let dock_fit = opentaskbar_design::widget_fit_scale(profile.shelf);
    (profile.cell * chip_fit / dock_fit).max(APPEARANCE_PREVIEW_MIN_HEIGHT)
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
            for chip in old
                .chips
                .borrow()
                .values()
                .chain(old.screen_time_styles.borrow().values())
                .chain(old.media_style_chips.borrow().values())
            {
                if let Some(Some(image)) = chip.image.get()
                    && let Err(error) = window.drop_image(image.clone())
                {
                    opentaskbar_core::log::error(format!("Widget preview release failed: {error}"));
                }
            }
        }
        if gallery {
            self.widget_previews = Some(Rc::new(WidgetPreviews::new(
                &self.settings,
                dark,
                theme_generation,
                scale,
                custom_descriptors,
            )));
        }
    }

    pub(crate) fn render_widget_preview(&self, id: &str) -> AnyElement {
        self.render_preview_entry(widget_preview_key(id, &self.settings))
    }

    pub(super) fn render_chip_preview(
        &self,
        id: &str,
        _cache_key: &str,
        appearance: Option<opentaskbar_core::settings::WirelessBatteryAppearance>,
    ) -> AnyElement {
        match appearance {
            Some(choice) => {
                self.render_preview_entry(PreviewKey::WirelessBatteryAppearance(choice))
            }
            None => self.render_preview_entry(widget_preview_key(id, &self.settings)),
        }
    }

    pub(crate) fn render_netspeed_appearance_preview(
        &self,
        appearance: opentaskbar_core::settings::NetSpeedAppearance,
        _key: &'static str,
    ) -> AnyElement {
        self.render_preview_entry(PreviewKey::NetSpeedAppearance(appearance))
    }

    /// Renders a miniature D2D preview chip for an OpenCode appearance picker card.
    pub(crate) fn render_opencode_appearance_preview(
        &self,
        _key: &'static str,
        appearance: opentaskbar_core::settings::OpenCodeAppearance,
    ) -> AnyElement {
        self.render_preview_entry(PreviewKey::OpenCodeAppearance(appearance))
    }

    /// Miniature chip of AI provider `id` for one appearance picker card.
    pub(crate) fn render_ai_appearance_preview(
        &self,
        id: &'static str,
        appearance: opentaskbar_core::settings::AiChipAppearance,
    ) -> AnyElement {
        self.render_preview_entry(PreviewKey::AiAppearance(id, appearance))
    }

    /// Miniature of dock chip `id` for one appearance picker card.
    pub(super) fn render_chip_look_preview(
        &self,
        id: &str,
        look: opentaskbar_core::settings::ChipLook,
    ) -> AnyElement {
        self.render_preview_entry(PreviewKey::ChipLook(id.to_owned(), look))
    }

    pub(super) fn render_resource_chip_preview(
        &self,
        id: &'static str,
        _cache_key: &'static str,
        override_kind: ResourcePreviewOverride,
    ) -> AnyElement {
        self.render_preview_entry(PreviewKey::Override(id, override_kind))
    }

    pub(super) fn render_weather_appearance_preview(
        &self,
        _cache_key: &'static str,
        appearance: opentaskbar_core::settings::WeatherAppearance,
    ) -> AnyElement {
        self.render_preview_entry(PreviewKey::Override(
            "weather",
            ResourcePreviewOverride::Weather(appearance),
        ))
    }

    pub(crate) fn render_clock_appearance_preview(
        &self,
        choice: opentaskbar_core::settings::ClockAppearance,
    ) -> AnyElement {
        self.render_preview_entry(PreviewKey::ClockAppearance(choice))
    }

    pub(crate) fn render_power_mode_appearance_preview(
        &self,
        choice: opentaskbar_core::settings::PowerModeAppearance,
    ) -> AnyElement {
        self.render_preview_entry(PreviewKey::PowerModeAppearance(choice))
    }

    fn render_preview_entry(&self, key: PreviewKey) -> AnyElement {
        let Some(previews) = self.widget_previews.clone() else {
            return div().into_any_element();
        };
        let chip = previews
            .chips
            .borrow_mut()
            .entry(key.clone())
            .or_insert_with(|| Rc::new(previews.build_chip(&self.widget_runtime, &key)))
            .clone();
        let fit = previews.fit_for(&key, chip.height);
        self.paint_preview_chip(previews, chip, fit)
    }

    pub(crate) fn render_screen_time_style_preview(
        &self,
        style: ScreenTimeChipStyle,
    ) -> AnyElement {
        let Some(previews) = self.widget_previews.clone() else {
            return div().into_any_element();
        };
        let chip = previews
            .screen_time_styles
            .borrow_mut()
            .entry(style)
            .or_insert_with(|| Rc::new(previews.screen_time_chip(&self.widget_runtime, style)))
            .clone();
        let fit = previews.fit;
        self.paint_preview_chip(previews, chip, fit)
    }

    fn paint_preview_chip(
        &self,
        previews: Rc<WidgetPreviews>,
        chip: Rc<PreviewChip>,
        fit: f32,
    ) -> AnyElement {
        let width = chip.width * fit;
        let height = chip.height * fit;
        let glass = chip.glass;
        let canvas = gpui::canvas(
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
                    let scale = (f32::from(bounds.size.width) / chip.width.max(1.0))
                        .min(f32::from(bounds.size.height) / chip.height.max(1.0))
                        .min(fit);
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
        .max_h(gpui::relative(1.0));
        match glass {
            Some(color) => div()
                .rounded(px((8.0 * fit).max(4.0)))
                .bg(rgba(color))
                .overflow_hidden()
                .child(canvas)
                .into_any_element(),
            None => canvas.into_any_element(),
        }
    }

    /// Renders a real Direct2D offscreen preview of a specific `MediaChipStyle`
    /// for the selectable Appearance cards in the Media settings modal.
    pub(crate) fn render_media_style_preview(
        &self,
        style: opentaskbar_core::settings::MediaChipStyle,
    ) -> AnyElement {
        let Some(previews) = self.widget_previews.clone() else {
            return div().into_any_element();
        };
        let chip = previews
            .media_style_chips
            .borrow_mut()
            .entry(style)
            .or_insert_with(|| Rc::new(previews.media_chip(style)))
            .clone();
        let fit = previews.fit;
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
                            opentaskbar_core::log::error(format!(
                                "Media style preview failed: {error}"
                            ));
                            None
                        }
                    }
                });
                if let Some(image) = image {
                    let max_w = f32::from(bounds.size.width).max(1.0);
                    let max_h = f32::from(bounds.size.height).max(1.0);
                    let scale = (max_w / chip.width).min(max_h / chip.height).min(fit);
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
                            "Media style preview paint failed: {error}"
                        ));
                    }
                }
            },
        )
        .w_full()
        .h_full()
        .into_any_element()
    }
}

/// One appearance of a widget as Settings and the dock show it.
#[doc(hidden)]
pub struct AppearanceSample {
    pub widget: String,
    /// Locale key of the look's title.
    pub look: &'static str,
    /// Miniature on the picker card, and the scale it is shown at.
    pub card: ChipSample,
    pub card_fit: f32,
    /// Preview at the top of the widget's settings while the look is selected.
    pub live: ChipSample,
}

#[doc(hidden)]
pub struct ChipSample {
    pub spec: WidgetChipSpec,
    pub data: ChipPaintData,
    pub width: f32,
    pub height: f32,
}

impl From<PreviewChip> for ChipSample {
    fn from(chip: PreviewChip) -> Self {
        Self {
            spec: chip.spec,
            data: chip.data,
            width: chip.width,
            height: chip.height,
        }
    }
}

/// Widgets with an appearance picker built from [`ChipLook`].
const CHIP_LOOK_WIDGETS: [&str; 44] = [
    "dayprogress",
    "weekprogress",
    "monthprogress",
    "yearprogress",
    "worldclock",
    "prayer",
    "stopwatch",
    "countdown",
    "focus",
    "battery",
    "audio",
    "brightness",
    "quicksettings",
    "keyboard",
    "awake",
    "screenshot",
    "currency",
    "crypto",
    "stockmarket",
    "dev_github_notifications",
    "dev_github_activity",
    "dev_github_overview",
    "githubactivity",
    "gitstatus",
    "dev_resend",
    "dev_linear",
    "dev_supabase",
    "dev_leetcode",
    "dev_plausible",
    "dev_datafast",
    "dev_dub",
    "twitch",
    "kick",
    "social_youtube",
    "social_twitch",
    "social_kick",
    "social_instagram",
    "social_x",
    "quicknotes",
    "stickynotes",
    "todo",
    "filedrop",
    "clipboardhistory",
    "email",
];

const AI_STYLE_WIDGETS: [&str; 8] = [
    "aiusage_claude",
    "aiusage_codex",
    "aiusage_copilot",
    "aiusage_cursor",
    "aiusage_openrouter",
    "aiusage_ollama",
    "aiusage_deepseek",
    "aiusage_kimi",
];

/// Every look of every appearance picker, filled with the samples Settings shows. Tests
/// of the painter compare these; nothing in the app calls it.
#[doc(hidden)]
#[must_use]
pub fn appearance_samples(settings: &DockSettings, dark: bool) -> Vec<AppearanceSample> {
    appearance_samples_with_battery(settings, dark, widgets::BatteryPreviewState::Normal75)
}

/// Same as [`appearance_samples`], overriding the synthetic battery state inside the
/// isolated preview runtime.
#[doc(hidden)]
#[must_use]
pub fn appearance_samples_with_battery(
    settings: &DockSettings,
    dark: bool,
    battery: widgets::BatteryPreviewState,
) -> Vec<AppearanceSample> {
    use opentaskbar_core::settings::{
        AiWidgetFamily, AiWidgetStyle, ChipLookFamily, ClockAppearance, MediaChipStyle,
        NetSpeedAppearance, OpenCodeAppearance, PowerModeAppearance, StorageAppearance,
        SystemStatsAppearance, WeatherAppearance, WirelessBatteryAppearance,
    };
    let cards = WidgetPreviews::new(settings, dark, 0, 1.0, Arc::default());
    let runtime = preview_runtime(settings);
    runtime.set_preview_battery(Some(battery.to_battery_info()));
    let mut samples = Vec::new();
    let mut push = |widget: &str,
                    look: &'static str,
                    key: Option<PreviewKey>,
                    select: &dyn Fn(&mut DockSettings)| {
        let mut chosen = settings.clone();
        select(&mut chosen);
        let previews = WidgetPreviews::new(&chosen, dark, 0, 1.0, Arc::default());
        let live = previews.build_chip(&runtime, &widget_preview_key(widget, &chosen));
        let (card, card_fit) = match key {
            Some(key) => {
                let card = cards.build_chip(&runtime, &key);
                let fit = cards.fit_for(&key, card.height);
                (card, fit)
            }
            None if widget == "media" => (cards.media_chip(chosen.media_chip_style()), cards.fit),
            None => (
                cards.screen_time_chip(&runtime, chosen.screen_time_chip_style()),
                cards.fit,
            ),
        };
        samples.push(AppearanceSample {
            widget: widget.to_owned(),
            look,
            card: card.into(),
            card_fit,
            live: live.into(),
        });
    };
    for look in ClockAppearance::ALL {
        let key = PreviewKey::ClockAppearance(look);
        push("clock", look.label_key(), Some(key), &|s| {
            s.clock_appearance = look;
        });
    }
    for look in PowerModeAppearance::ALL {
        let key = PreviewKey::PowerModeAppearance(look);
        push("powermode", look.label_key(), Some(key), &|s| {
            s.power_mode_appearance = look;
        });
    }
    for look in NetSpeedAppearance::ALL {
        let key = PreviewKey::NetSpeedAppearance(look);
        push("netspeed", look.label_key(), Some(key), &|s| {
            s.net_speed_appearance = look;
        });
    }
    for look in OpenCodeAppearance::ALL {
        let key = PreviewKey::OpenCodeAppearance(look);
        push("aiusage_opencode", look.label_key(), Some(key), &|s| {
            s.opencode_appearance = look;
        });
    }
    for look in SystemStatsAppearance::ALL {
        let key = PreviewKey::Override("stats", ResourcePreviewOverride::Stats(look));
        push("stats", look.label_key(), Some(key), &|s| {
            s.stats_appearance = look;
        });
    }
    for look in StorageAppearance::ALL {
        let key = PreviewKey::Override("storage", ResourcePreviewOverride::Storage(look));
        push("storage", look.label_key(), Some(key), &|s| {
            s.storage_appearance = look;
        });
    }
    for look in WeatherAppearance::ALL {
        let key = PreviewKey::Override("weather", ResourcePreviewOverride::Weather(look));
        push("weather", look.label_key(), Some(key), &|s| {
            s.weather_appearance = look;
        });
    }
    for look in WirelessBatteryAppearance::ALL {
        let key = PreviewKey::WirelessBatteryAppearance(look);
        push("bluetoothbattery", look.label_key(), Some(key), &|s| {
            s.wireless_battery_appearance = look;
        });
    }
    for look in MediaChipStyle::ALL {
        push("media", look.title_locale_key(), None, &|s| {
            s.set_media_chip_style(look);
        });
    }
    for look in ScreenTimeChipStyle::ALL {
        push(
            "screentime",
            super::screen_time::style_title_and_desc(look).0,
            None,
            &|s| s.set_screen_time_chip_style(look),
        );
    }
    for widget in AI_STYLE_WIDGETS {
        let Some(family) = AiWidgetFamily::for_widget(widget) else {
            continue;
        };
        for &appearance in family.appearances() {
            let key = PreviewKey::AiAppearance(widget, appearance);
            push(widget, appearance.text_keys(family).0, Some(key), &|s| {
                let style = AiWidgetStyle {
                    appearance,
                    ..s.ai_widget_style(widget)
                };
                s.set_ai_widget_style(widget, style);
            });
        }
    }
    for widget in CHIP_LOOK_WIDGETS.into_iter().chain(["custom:preview-test"]) {
        let Some(family) = ChipLookFamily::for_widget(widget) else {
            continue;
        };
        for &look in ChipLookFamily::looks_for_widget(widget) {
            let key = PreviewKey::ChipLook(widget.to_owned(), look);
            push(widget, look.text_keys(family).0, Some(key), &|s| {
                s.set_chip_look(widget, look);
            });
        }
    }
    samples
}

pub(crate) fn media_preview_spec_for_style(
    settings: &DockSettings,
    style: opentaskbar_core::settings::MediaChipStyle,
) -> (WidgetChipSpec, ChipPaintData) {
    let progress = 84.0 / 222.0;
    let artwork = widgets::media_ambient::sample_preview_artwork();
    let adaptive_bg_enabled = settings.media_adaptive_background_enabled();
    let color_intensity = settings.media_color_intensity();
    let ambient_accent = (adaptive_bg_enabled && color_intensity > 0)
        .then(|| {
            widgets::media_ambient::extract_ambient_palette(artwork.0, artwork.1, &artwork.2)
                .map(|palette| palette.accent)
        })
        .flatten();
    (
        WidgetChipSpec::Media {
            title: "Midnight Drive".into(),
            artist: "Neon Harbor".into(),
            position_text: "1:24".into(),
            duration_text: "3:42".into(),
            progress,
        },
        ChipPaintData::Media(widgets::MediaChipHint {
            has_media: true,
            playing: true,
            progress,
            cover_pixels: Some(artwork),
            timeline_status: widgets::telemetry::TimelineStatus::Ready,
            style,
            title_width: settings.media_title_width(),
            adaptive_bg_enabled,
            color_intensity,
            ambient_accent,
            ..Default::default()
        }),
    )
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
            let appearance = settings.storage_appearance.resolved();
            let sample = if appearance.is_original() {
                vec![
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
                ]
            } else {
                vec![
                    widgets::telemetry::DriveSpace {
                        letter: 'C',
                        free_gb: 118.4,
                        total_gb: 476.0,
                    },
                    widgets::telemetry::DriveSpace {
                        letter: 'D',
                        free_gb: 1126.4,
                        total_gb: 1863.0,
                    },
                    widgets::telemetry::DriveSpace {
                        letter: 'E',
                        free_gb: 82.0,
                        total_gb: 931.5,
                    },
                ]
            };
            let (drives, ratios) = widgets::build_storage_chip_drives(&sample, false, false);
            let (entries, all_entries, show_all_drives) = if appearance.is_original() {
                (Vec::new(), Vec::new(), false)
            } else {
                widgets::build_storage_entries(&sample, settings)
            };
            return (
                opentaskbar_widgets_ui::personalize::personalize(
                    id,
                    WidgetChipSpec::Storage {
                        drives,
                        appearance,
                        entries,
                        all_entries,
                        alert_colors: settings.storage_alert_colors,
                        show_all_drives,
                    },
                    settings,
                    false,
                ),
                ChipPaintData::Storage(ratios),
            );
        }
        "media" => {
            let (spec, data) = media_preview_spec_for_style(settings, settings.media_chip_style());
            let has_layout = settings
                .widget_personal("media")
                .is_some_and(|personal| personal.layout.is_some());
            if !has_layout {
                return (spec, data);
            }
            let previous_hint = opentaskbar_ui::chip_spec::chip_media_hint();
            if let ChipPaintData::Media(ref hint) = data {
                opentaskbar_ui::chip_spec::set_chip_media_hint(hint.clone());
            }
            let spec =
                opentaskbar_widgets_ui::personalize::personalize("media", spec, settings, false);
            opentaskbar_ui::chip_spec::set_chip_media_hint(previous_hint);
            return (spec, data);
        }
        _ => {}
    }
    let spec = if id == "screentime" {
        opentaskbar_widgets_ui::screen_time::sample_screen_time_chip_spec_for(settings)
    } else {
        runtime.chip_spec(id, settings, is_dark)
    };
    let (spec, data) = with_preview_fixtures(runtime, id, settings, is_dark, spec);
    // A card shows the chip at rest, without the button that opens its details.
    let spec = opentaskbar_widgets_ui::personalize::personalize(id, spec, settings, false);
    (spec.body().clone(), data)
}

/// Sample of an idle timer, an idle Keep Awake session, a missing display, or
/// of prayer times without a location. Anything with a live value, including a finished
/// countdown at zero, is shown as reported.
fn chip_look_sample(
    data: opentaskbar_ui::chip_look::ChipLookData,
    base: &WidgetChipSpec,
    settings: &DockSettings,
) -> opentaskbar_ui::chip_look::ChipLookData {
    use opentaskbar_ui::chip_look::{ChipLookData, TimerKind, TimerState};
    match (data, base) {
        (data @ (ChipLookData::Composed(_) | ChipLookData::Extended(_)), _) => data,
        (
            ChipLookData::Notice(_),
            WidgetChipSpec::Prayer {
                next_name,
                next_time,
                countdown: Some(countdown),
                city,
                ..
            },
        ) => ChipLookData::Prayer {
            name: next_name.clone(),
            time: next_time.clone(),
            countdown: countdown.clone(),
            city: city.clone(),
            share: Some(620),
            soon: false,
        },
        (
            ChipLookData::Timer {
                kind,
                state: TimerState::Ready,
                label,
                laps,
                sessions,
                ..
            },
            _,
        ) => {
            let running = || loc::t(loc::Key::StopwatchStateRunning).to_owned();
            let (time, total, share, label) = match kind {
                TimerKind::Stopwatch => ("02:34.56".to_owned(), None, Some(576), running()),
                TimerKind::Countdown => (
                    widgets::format_mm_secs(
                        widgets::preview_fixtures::SAMPLE_COUNTDOWN_REMAINING_SECS,
                    ),
                    Some(widgets::format_mm_secs(
                        widgets::preview_fixtures::SAMPLE_COUNTDOWN_TOTAL_SECS,
                    )),
                    Some(620),
                    running(),
                ),
                TimerKind::Focus => (
                    widgets::format_mm_secs(widgets::preview_fixtures::SAMPLE_FOCUS_REMAINING_SECS),
                    Some("25:00".to_owned()),
                    Some(750),
                    label,
                ),
                TimerKind::Break => (
                    "03:45".to_owned(),
                    Some("05:00".to_owned()),
                    Some(750),
                    label,
                ),
            };
            ChipLookData::Timer {
                kind,
                state: TimerState::Running,
                time,
                total,
                share,
                label,
                laps: if kind == TimerKind::Stopwatch {
                    loc::t(loc::Key::StopwatchLapCount.arg("3"))
                } else {
                    laps
                },
                // A round that has just begun has no finished step to show yet.
                sessions: sessions.map(|(done, all)| (done.max(1).min(all), all)),
            }
        }
        // The fixtures already filled a missing display into `base`.
        (data, base) => match widgets::control_look_data(base) {
            Some(
                ChipLookData::Awake { active: false, .. } | ChipLookData::Awake { until: None, .. },
            ) => ChipLookData::Awake {
                active: true,
                value: widgets::awake::duration_label(AWAKE_SAMPLE_MINUTES),
                status: loc::t(loc::Key::WidgetDetailOn).to_owned(),
                detail: loc::t(loc::Key::ChipLookDisplayOn).to_owned(),
                until: Some(widgets::clock_after(
                    16 * 3600,
                    AWAKE_SAMPLE_MINUTES * 60,
                    settings.clock_24_hour,
                )),
                share: Some(750),
                tone: opentaskbar_ui::chip_marks::MarkTone::Warn,
            },
            Some(sample) => sample,
            None => data,
        },
    }
}

fn with_preview_fixtures(
    runtime: &widgets::WidgetRuntime,
    id: &str,
    settings: &DockSettings,
    is_dark: bool,
    mut spec: WidgetChipSpec,
) -> (WidgetChipSpec, ChipPaintData) {
    if let WidgetChipSpec::AiStyled {
        base,
        appearance,
        show_reset,
    } = spec
    {
        use opentaskbar_core::settings::AiWidgetFamily;
        let no_balance = matches!(
            &*base,
            WidgetChipSpec::AiBalance { value_text, credit_ratio: None, .. }
                if matches!(value_text.as_str(), "" | "-" | "–" | "…")
        );
        let (mut base, data) = with_preview_fixtures(runtime, id, settings, is_dark, *base);
        // Sample allowance beside the sample balance; a real balance is left as reported.
        if no_balance
            && AiWidgetFamily::for_widget(id) == Some(AiWidgetFamily::CreditBalance)
            && let WidgetChipSpec::AiBalance { credit_ratio, .. } = &mut base
        {
            *credit_ratio = Some(0.62);
        }
        let spec = WidgetChipSpec::AiStyled {
            base: Box::new(base),
            appearance,
            show_reset,
        };
        return (spec, data);
    }
    if let WidgetChipSpec::Styled { base, look, data } = spec {
        let (base, paint) = with_preview_fixtures(runtime, id, settings, is_dark, *base);
        let mut spec = WidgetChipSpec::Styled {
            data: chip_look_sample(data, &base, settings),
            base: Box::new(base),
            look,
        };
        if runtime.is_preview() {
            widgets::fill_preview_look_sample(&mut spec, id, settings);
        } else {
            widgets::fill_look_sample(&mut spec, id, settings);
        }
        return (spec, paint);
    }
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
            let needs_sample = matches!(primary.as_str(), "–" | "…")
                || secondary.as_deref().is_some_and(|s| matches!(s, "–" | "…"))
                || (id == "gitstatus" && secondary.is_none());
            if needs_sample {
                match id {
                    "dev_github_activity" => {
                        *primary = loc::t(opentaskbar_core::i18n::StrTranslationExt::count(
                            "PeriodDaysValue",
                            14,
                        ));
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
                        *secondary = Some(opentaskbar_widgets_ui::developer::sample_value(id));
                    }
                    "dev_resend" => {
                        *secondary = Some(widgets::format_percent(99));
                    }
                    "dev_leetcode" => {
                        *secondary = Some(opentaskbar_widgets_ui::developer::sample_value(id));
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
                && matches!(value.as_str(), "–" | "…") =>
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
            style,
            ..
        } if !*available => {
            let unit = widgets::weather_unit(settings);
            *available = true;
            *icon_color = pal.warning;
            *kind = opentaskbar_widgets_ui::WeatherKind::Clear;
            *temp = widgets::telemetry::format_temperature(22.0, unit);
            "Ankara".clone_into(place);
            loc::t(loc::Key::WeatherClear).clone_into(condition);
            *today_range = Some(match unit {
                opentaskbar_core::settings::TemperatureUnit::Fahrenheit => "75° / 57°".to_owned(),
                _ => "24° / 14°".to_owned(),
            });
            *style = opentaskbar_widgets_ui::weather_style::sample_weather_style_data(
                settings.weather_appearance,
                settings.weather_detail_mode,
                unit,
                false,
            );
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

        WidgetChipSpec::SystemStats {
            columns,
            appearance,
            temp_text,
            histories,
            ..
        } => {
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
                        let unit = settings.effective_stats_temperature_unit();
                        if appearance.is_original() {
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
                        } else if temp_text.is_none() {
                            *temp_text = Some(widgets::telemetry::format_temperature(68.0, unit));
                        }
                    }
                }
            }
            if *appearance == opentaskbar_core::settings::SystemStatsAppearance::Sparklines
                && (histories.is_empty() || histories.iter().all(Vec::is_empty))
            {
                *histories = widgets::sample_stats_histories(columns.len());
            }
        }
        WidgetChipSpec::NetSpeed {
            down,
            up,
            down_history,
            up_history,
            down_ratio,
            up_ratio,
            down_dominant,
            ..
        } if net_preview_needs_fixture(
            &runtime.net,
            down_history.is_empty() && up_history.is_empty(),
        ) =>
        {
            // Sample rates matching the approved prototype: 12.4 MB/s down, 3.2 MB/s up.
            const SAMPLE_DOWN_BPS: u64 = 13_002_342;
            const SAMPLE_UP_BPS: u64 = 3_355_443;
            *down = widgets::network_speed_text_with(
                Some(SAMPLE_DOWN_BPS),
                settings.net_speed_unit,
                settings.net_speed_show_decimals,
            );
            *up = widgets::network_speed_text_with(
                Some(SAMPLE_UP_BPS),
                settings.net_speed_unit,
                settings.net_speed_show_decimals,
            );
            *down_history = vec![0.25, 0.6, 0.45, 0.8, 0.5, 0.9, 0.7, 0.76];
            *up_history = vec![0.2, 0.3, 0.5, 0.25, 0.4, 0.6, 0.3, 0.34];
            *down_ratio = 0.76;
            *up_ratio = 0.34;
            *down_dominant = true;
        }
        WidgetChipSpec::AiDual { rows, .. } => {
            for (index, (_, used, color, reset)) in rows.iter_mut().enumerate() {
                if used.is_none() {
                    *used = Some(if index == 0 { 0.36 } else { 0.62 });
                    *color = pal.accent;
                    *reset = widgets::awake::duration_label(120);
                }
            }
        }
        WidgetChipSpec::AiOpenCode {
            columns,
            appearance,
            warning_threshold,
            ..
        } => {
            if columns.iter().all(|(_, _, used, _, _)| used.is_none()) {
                let focus = widgets::opencode::opencode_effective_focus_period(settings);
                *columns = widgets::opencode::sample_opencode_columns(
                    focus,
                    *appearance,
                    *warning_threshold,
                    &pal,
                );
            }
        }
        WidgetChipSpec::AiCopilot {
            value_text,
            meta_text,
            used,
            ..
        } if used.is_none() => {
            *value_text = widgets::format_percent(58);
            *meta_text = widgets::awake::duration_label(120);
            *used = Some(0.42);
        }
        WidgetChipSpec::AiBalance { value_text, .. }
            if matches!(value_text.as_str(), "" | "-" | "–" | "…") =>
        {
            "$12.50".clone_into(value_text);
        }
        WidgetChipSpec::Analytics {
            provider_id,
            value_text,
            trend_text,
            trend_positive,
            ..
        } if value_text == "-" || value_text == "–" || value_text == "…" => {
            let (count, trend, _) = widgets::analytics_sample_metrics(provider_id);
            *value_text = widgets::compact_count(count);
            *trend_text = widgets::telemetry::format_trend_pct(trend);
            *trend_positive = widgets::telemetry::trend_is_positive(Some(trend));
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
        WidgetChipSpec::Keyboard { code, display_name } if code.is_empty() || code == "–" => {
            "EN".clone_into(code);
            "English (US)".clone_into(display_name);
        }
        WidgetChipSpec::Social {
            configured,
            playback,
            ambient,
            label,
            value_text,
            ..
        } => {
            *configured = true;
            "Kent Arşivi".clone_into(label);
            *value_text = opentaskbar_widgets::telemetry::format_social_compact_count_for_locale(
                134_500,
                loc::language(),
            );
            *playback = None;
            *ambient = None;
        }
        WidgetChipSpec::SocialFollowers {
            platform,
            handle,
            primary_count,
            secondary_count,
            configured,
            ..
        } if !*configured || primary_count == "–" => {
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
        WidgetChipSpec::Custom {
            label,
            value,
            ratio,
            ..
        } if value.is_empty() || value == "-" || value == "–" || value == "!" => {
            if value == "!" {
                opentaskbar_core::i18n::t(opentaskbar_core::i18n::Key::WidgetDetailStatus)
                    .clone_into(label);
                "72%".clone_into(value);
                *ratio = Some(0.72);
            } else {
                "42".clone_into(value);
            }
        }
        WidgetChipSpec::Awake {
            mood,
            label,
            remaining,
            ..
        } if *mood == opentaskbar_ui::atmosphere::CaffeineMood::Off => {
            *mood = opentaskbar_ui::atmosphere::CaffeineMood::ActiveTimed;
            *label = "Awake";
            *remaining = Some("1h 30m".to_owned());
        }
        WidgetChipSpec::Timed { running, text, .. } if id == "stopwatch" => {
            *running = true;
            "02:34.56".clone_into(text);
        }
        WidgetChipSpec::Timed { running, text, .. } if id == "countdown" => {
            *running = true;
            "09:18".clone_into(text);
        }
        WidgetChipSpec::Timed { running, text, .. } if id == "focus" => {
            *running = true;
            "18:45".clone_into(text);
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
            source_label,
            available,
            ..
        } if !*available => {
            *mode = opentaskbar_ui::chip_spec::PowerModeChipLevel::Balanced;
            *label = loc::t("PowerModeShortBalanced").into();
            if source_label.is_empty() {
                *source_label = loc::t("PowerModePluggedIn").into();
            }
            *available = true;
        }
        // Finance original chips share the same deterministic sample quotes as their
        // styled looks. The user's own notes, tasks, files, clips and emails never reach a preview.
        spec => {
            widgets::fill_quote_sample(spec, settings);
            widgets::fill_personal_sample(spec, id, settings);
        }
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
            screen_time_styles: RefCell::new(HashMap::new()),
            media_style_chips: RefCell::new(HashMap::new()),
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
            WidgetChipSpec::BatteryLiquid { present, .. } if present == matches!(runtime.chip_spec("battery", &settings, true), WidgetChipSpec::BatteryLiquid {present: true, ..})
        ));
        assert!(
            matches!(spec("stats"), WidgetChipSpec::SystemStats { columns, .. } if columns.iter().any(|c| c.ratio > 0.0))
        );
        assert!(
            matches!(spec("currency"), WidgetChipSpec::Currency { pair, rate: Some(_), change: Some(_), change_positive: true, .. } if pair == "USD/TRY")
        );
        assert!(matches!(
            spec("crypto"),
            WidgetChipSpec::Crypto {
                price: Some(_),
                change: Some(_),
                change_positive: true,
                ..
            }
        ));
        assert!(matches!(
            spec("stockmarket"),
            WidgetChipSpec::StockMarket {
                price: Some(_),
                change: Some(_),
                change_positive: true,
                ..
            }
        ));
        assert_eq!(source.global_widget_density, WidgetDensityMode::Compact);
        assert!(!source.brightness_show_percent());
        assert!(widgets::setting_bool(&source, "WeatherCompactMode", false));
    }

    #[test]
    fn battery_preview_preserves_absent_hardware_and_zero_charge() {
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
                present: false,
                percent: 0,
                charging: false,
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
        let (WidgetChipSpec::Storage { drives, .. }, ChipPaintData::Storage(ratios)) =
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
        assert_eq!(
            hint.style,
            opentaskbar_core::settings::MediaChipStyle::Original
        );
    }

    #[test]
    fn media_style_previews_propagate_style_title_width_and_adaptive_accent() {
        use opentaskbar_core::settings::{MediaChipStyle, MediaTitleWidth};
        let mut settings = DockSettings::default();
        settings.set_media_title_width(MediaTitleWidth::Wide);
        settings.set_media_color_intensity(65);
        for style in MediaChipStyle::ALL {
            let (spec, ChipPaintData::Media(hint)) = media_preview_spec_for_style(&settings, style)
            else {
                panic!("missing media preview for {style:?}");
            };
            assert_eq!(hint.style, style);
            assert_eq!(hint.title_width, MediaTitleWidth::Wide);
            assert_eq!(hint.color_intensity, 65);
            assert!(hint.ambient_accent.is_some());
            assert!(matches!(spec, WidgetChipSpec::Media { .. }));
        }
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
        let mut runtime = widgets::WidgetRuntime::default();
        runtime.net.rx_bps = Some(0);
        assert!(!net_preview_needs_fixture(&runtime.net, true));
        runtime.net.tx_bps = Some(0);
        assert!(!net_preview_needs_fixture(&runtime.net, true));
        let settings = DockSettings::default();
        let (spec, _) = preview_spec(&runtime, "netspeed", &settings, true);
        let zero = widgets::network_speed_text_with(
            Some(0),
            settings.net_speed_unit,
            settings.net_speed_show_decimals,
        );
        assert!(
            matches!(spec, WidgetChipSpec::NetSpeed {down, up, ..} if down == zero && up == zero)
        );
    }

    #[test]
    fn preview_fixture_fills_missing_stats_and_network_data() {
        assert!(stats_preview_needs_fixture(&[]));
        let net = widgets::telemetry::NetSpeedSampler::default();
        assert!(net_preview_needs_fixture(&net, true));
        assert!(!net_preview_needs_fixture(&net, false));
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
        let stats = WidgetChipSpec::SystemStats {
            columns,
            appearance: opentaskbar_core::settings::SystemStatsAppearance::Original,
            alert_colors: true,
            temp_text: None,
            temp_alert: 0,
            histories: Vec::new(),
        };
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
            style: None,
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
            } if primary == &loc::t(opentaskbar_core::i18n::StrTranslationExt::count("PeriodDaysValue", 14)) && cells.len() == 30 && cells.iter().any(|&cell| cell > 0)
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
                (PeriodProgressChipMode::Both, 152.0),
                (PeriodProgressChipMode::Bar, 116.0),
                (PeriodProgressChipMode::Percent, 92.0),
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

    #[test]
    fn netspeed_preview_cache_and_fixtures_track_appearance_unit_decimals_and_icon() {
        use opentaskbar_core::settings::{NetSpeedAppearance as Look, NetSpeedUnit};
        let mut settings = DockSettings::default();
        let cache = WidgetPreviews {
            original: settings.clone(),
            expanded: expanded_settings(&settings),
            dark: true,
            theme_generation: 3,
            scale: 1.0,
            fit: 1.0,
            custom_descriptors: Arc::default(),
            chips: RefCell::new(HashMap::new()),
            screen_time_styles: RefCell::new(HashMap::new()),
            media_style_chips: RefCell::new(HashMap::new()),
        };
        assert!(cache.matches(&settings, true, 3, 1.0));
        assert!(!cache.matches(&settings, false, 3, 1.0));
        assert!(!cache.matches(&settings, true, 4, 1.0));
        assert!(!cache.matches(&settings, true, 3, 1.5));

        let runtime = preview_runtime(&settings);
        for choice in Look::ALL {
            settings.net_speed_appearance = choice;
            assert_eq!(
                cache.matches(&settings, true, 3, 1.0),
                choice == Look::Original
            );
            let (spec, _) = preview_spec(&runtime, "netspeed", &expanded_settings(&settings), true);
            assert!(matches!(
                spec,
                WidgetChipSpec::NetSpeed {
                    appearance,
                    ref down,
                    ref up,
                    show_icon: true,
                    down_dominant: true,
                    ..
                } if appearance == choice && down.ends_with("MB/s") && up.ends_with("MB/s")
            ));
        }

        settings.net_speed_unit = NetSpeedUnit::Bits;
        settings.net_speed_show_decimals = false;
        settings.net_speed_show_icon = false;
        let (spec, _) = preview_spec(&runtime, "netspeed", &expanded_settings(&settings), true);
        assert!(matches!(
            spec,
            WidgetChipSpec::NetSpeed {
                ref down,
                ref up,
                show_icon: false,
                ..
            } if down.ends_with("Mbps") && !down.contains('.') && up.ends_with("Mbps") && !up.contains('.')
        ));
    }

    #[test]
    fn brightness_preview_follows_the_user_show_percent_setting() {
        // Regression: expanded_settings used to force show_percent on, so the
        // toggle appeared broken: turning it off left the preview unchanged.
        let mut off = DockSettings::default();
        off.set_brightness_show_percent(false);
        let runtime = preview_runtime(&off);
        let spec = preview_spec(&runtime, "brightness", &off, true).0;
        assert!(matches!(
            spec,
            WidgetChipSpec::Brightness {
                show_percent: false,
                ..
            }
        ));

        let mut on = DockSettings::default();
        on.set_brightness_show_percent(true);
        let runtime = preview_runtime(&on);
        let spec = preview_spec(&runtime, "brightness", &on, true).0;
        assert!(matches!(
            spec,
            WidgetChipSpec::Brightness {
                show_percent: true,
                ..
            }
        ));
    }

    #[test]
    fn netspeed_preview_keeps_the_icon_for_every_appearance() {
        // Regression: the appearance preview used to hide the icon on every
        // look except Stacked/SingleFocus while the dock chip draws it for
        // all appearances, so the preview misrepresents the result.
        use opentaskbar_core::settings::NetSpeedAppearance;
        let settings = DockSettings::default();
        assert!(settings.net_speed_show_icon);
        let runtime = preview_runtime(&settings);
        let cache = WidgetPreviews::new(&settings, false, 0, 1.0, Arc::default());
        for choice in NetSpeedAppearance::ALL {
            let spec = cache
                .build_chip(&runtime, &PreviewKey::NetSpeedAppearance(choice))
                .spec;
            assert!(
                matches!(
                    spec,
                    WidgetChipSpec::NetSpeed {
                        show_icon: true,
                        ..
                    }
                ),
                "icon must stay visible with the user setting on"
            );
        }

        // With the icon disabled the preview hides it everywhere too.
        let mut no_icon = settings.clone();
        no_icon.net_speed_show_icon = false;
        let runtime = preview_runtime(&no_icon);
        let cache = WidgetPreviews::new(&no_icon, false, 0, 1.0, Arc::default());
        for choice in NetSpeedAppearance::ALL {
            let spec = cache
                .build_chip(&runtime, &PreviewKey::NetSpeedAppearance(choice))
                .spec;
            assert!(
                matches!(
                    spec,
                    WidgetChipSpec::NetSpeed {
                        show_icon: false,
                        ..
                    }
                ),
                "icon must stay hidden with the user setting off"
            );
        }
    }

    #[test]
    fn opencode_preview_cache_tracks_appearance_options_theme_and_scale() {
        use opentaskbar_core::settings::{OpenCodeAppearance, OpenCodeFocusPeriod};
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
            screen_time_styles: RefCell::new(HashMap::new()),
            media_style_chips: RefCell::new(HashMap::new()),
        };
        assert!(cache.matches(&settings, true, 7, 1.0));
        assert!(!cache.matches(&settings, false, 7, 1.0));
        assert!(!cache.matches(&settings, true, 8, 1.0));
        assert!(!cache.matches(&settings, true, 7, 1.5));

        let runtime = preview_runtime(&settings);
        for choice in OpenCodeAppearance::ALL {
            settings.opencode_appearance = choice;
            assert_eq!(
                cache.matches(&settings, true, 7, 1.0),
                choice == OpenCodeAppearance::Bars
            );
            for dark in [false, true] {
                let (spec, _) = preview_spec(
                    &runtime,
                    "aiusage_opencode",
                    &expanded_settings(&settings),
                    dark,
                );
                assert!(matches!(
                    spec,
                    WidgetChipSpec::AiOpenCode {
                        appearance,
                        ref columns,
                        warning_threshold: 75,
                        show_reset: true,
                        compact: false,
                    } if appearance == choice && columns.len() == 3 && columns.iter().all(|c| c.2.is_some())
                ));
                let WidgetChipSpec::AiOpenCode { columns, .. } = spec else {
                    panic!("expected AiOpenCode preview spec");
                };
                let pal = opentaskbar_design::active_palette(dark);
                let (percent, color) = if choice == OpenCodeAppearance::Bars {
                    (18, pal.danger)
                } else {
                    (82, pal.warning)
                };
                assert_eq!(columns[0].2, Some(0.82));
                assert_eq!(columns[0].1, widgets::format_percent(percent), "{choice:?}");
                assert_eq!(columns[0].3, color, "{choice:?}");
            }
        }

        settings.opencode_appearance = OpenCodeAppearance::Bars;
        settings.opencode_focus_period = OpenCodeFocusPeriod::Monthly;
        settings.opencode_warning_threshold = 90;
        settings.opencode_show_reset = false;
        settings.opencode_compact = true;
        assert!(!cache.matches(&settings, true, 7, 1.0));
        let (spec, _) = preview_spec(
            &runtime,
            "aiusage_opencode",
            &expanded_settings(&settings),
            true,
        );
        let WidgetChipSpec::AiOpenCode {
            columns,
            warning_threshold,
            show_reset,
            compact,
            ..
        } = spec
        else {
            panic!("expected AiOpenCode preview spec");
        };
        assert_eq!(columns[0].0, widgets::ai_period_label("30d"));
        assert_eq!(warning_threshold, 90);
        assert!(!show_reset);
        assert!(compact);
    }

    #[test]
    fn ai_appearance_previews_fill_missing_data_for_every_provider() {
        use opentaskbar_core::settings::{AiWidgetFamily, AiWidgetStyle};
        use opentaskbar_ui::ai_style::{AiStyleData, AiStyleView};
        for id in [
            "aiusage_claude",
            "aiusage_codex",
            "aiusage_copilot",
            "aiusage_cursor",
            "aiusage_openrouter",
            "aiusage_ollama",
            "aiusage_deepseek",
            "aiusage_kimi",
        ] {
            let family = AiWidgetFamily::for_widget(id).expect(id);
            for &look in &family.appearances()[1..] {
                let mut settings = DockSettings::default();
                settings.set_ai_widget_style(
                    id,
                    AiWidgetStyle {
                        appearance: look,
                        show_reset: false,
                    },
                );
                let runtime = preview_runtime(&settings);
                let (spec, _) = preview_spec(&runtime, id, &settings, true);
                let WidgetChipSpec::AiStyled {
                    base, appearance, ..
                } = &spec
                else {
                    panic!("{id} {look:?} preview must use the styled chip");
                };
                assert_eq!(*appearance, look);
                let view = AiStyleView::from_spec(base).expect(id);
                assert_eq!(view.effective_look(look), look, "{id}");
                match view.data {
                    AiStyleData::Quota(windows) => {
                        assert!(windows.iter().all(|window| window.ratio.is_some()), "{id}");
                    }
                    AiStyleData::Balance { value, ratio, .. } => {
                        assert_ne!(value, "–", "{id}");
                        assert_eq!(ratio.is_some(), family == AiWidgetFamily::CreditBalance);
                    }
                    AiStyleData::Status(status) => panic!("{id} preview shows {status}"),
                }
            }
        }
    }

    #[test]
    fn chip_look_previews_show_a_filled_sample_for_every_look() {
        use opentaskbar_core::settings::ChipLookFamily;
        use opentaskbar_ui::chip_look::{ChipLookData, TimerKind, TimerState};
        for id in [
            "dayprogress",
            "weekprogress",
            "monthprogress",
            "yearprogress",
            "worldclock",
            "prayer",
            "stopwatch",
            "countdown",
            "focus",
            "battery",
            "audio",
            "brightness",
            "quicksettings",
            "keyboard",
            "awake",
            "screenshot",
            "currency",
            "currency:EUR-GBP",
            "crypto",
            "stockmarket",
            "dev_github_notifications",
            "dev_github_activity",
            "dev_github_overview",
            "githubactivity",
            "gitstatus",
            "dev_resend",
            "dev_linear",
            "dev_supabase",
            "dev_leetcode",
            "dev_plausible",
            "dev_datafast",
            "dev_dub",
            "twitch",
            "kick",
            "social_youtube",
            "social_twitch",
            "social_kick",
            "social_instagram",
            "social_x",
            "quicknotes",
            "stickynotes",
            "todo",
            "filedrop",
            "clipboardhistory",
            "email",
            "custom:preview-test",
        ] {
            let family = ChipLookFamily::for_widget(id).expect(id);
            for &choice in &family.looks()[1..] {
                let mut settings = DockSettings::default();
                settings.set_chip_look(id, choice);
                let runtime = preview_runtime(&settings);
                let (spec, _) = preview_spec(&runtime, id, &settings, true);
                let WidgetChipSpec::Styled { look, data, .. } = &spec else {
                    panic!("{id} {choice:?} preview must use the chosen look");
                };
                assert_eq!(*look, choice);
                match data {
                    ChipLookData::Notice(text) => panic!("{id} preview shows {text}"),
                    ChipLookData::Timer {
                        kind,
                        state,
                        share,
                        laps,
                        sessions,
                        ..
                    } => {
                        assert_eq!(*state, TimerState::Running, "{id}");
                        assert!(share.is_some(), "{id}");
                        assert_eq!(laps.is_empty(), *kind != TimerKind::Stopwatch, "{id}");
                        let round = sessions.is_some_and(|(done, all)| done > 0 && done < all);
                        assert_eq!(round, *kind == TimerKind::Focus, "{id}");
                    }
                    ChipLookData::Level {
                        value,
                        share,
                        caption,
                        ..
                    } if id == "battery" && share.is_none() => {
                        assert_eq!(value, loc::t(loc::Key::BatteryAc));
                        assert_eq!(caption, loc::t(loc::Key::WidgetDetailNoBattery));
                        assert!(share.is_none());
                    }
                    ChipLookData::Level { value, share, .. } => {
                        assert!(share.is_some() && !value.is_empty(), "{id}: {data:?}");
                    }
                    ChipLookData::Awake { active, until, .. } => {
                        assert!(*active && until.is_some());
                    }
                    ChipLookData::Quote {
                        price,
                        change,
                        trend,
                        stale,
                        ..
                    } => {
                        assert!(price.is_some() && change.is_some() && !stale, "{id}");
                        assert!(trend.len() > 1, "{id}");
                    }
                    ChipLookData::Waiting {
                        placeholder,
                        status,
                        ..
                    } => {
                        // Developer previews keep an error or unconfigured reason instead of samples.
                        assert_eq!(
                            placeholder, "–",
                            "{id} {choice:?} preview is still loading: {status}"
                        );
                        assert!(
                            id.starts_with("dev_") || id == "githubactivity",
                            "{id} {choice:?} preview shows {status}"
                        );
                    }
                    ChipLookData::Pulls {
                        total,
                        share,
                        stale,
                        ..
                    } => {
                        assert!(total.is_some() && share.is_some() && !stale, "{id}");
                    }
                    ChipLookData::Repo { sync, commit, .. } => {
                        assert!(sync.is_some() && commit.is_some(), "{id}");
                    }
                    ChipLookData::Service { badge, fill, .. } => {
                        assert!(badge.is_some() && fill.is_some(), "{id}");
                    }
                    ChipLookData::Traffic {
                        change,
                        trend,
                        periods,
                        ..
                    } => {
                        assert!(change.is_some() && periods.is_some(), "{id}");
                        assert_eq!(trend.is_empty(), id == "dev_plausible", "{id}");
                    }
                    ChipLookData::Stream { live, viewers, .. } => {
                        assert!(*live && viewers.is_some(), "{id}");
                    }
                    ChipLookData::Audience {
                        count,
                        following,
                        goal,
                        ..
                    } => {
                        assert!(count != "–" && goal.is_some(), "{id}");
                        let pair = matches!(id, "social_instagram" | "social_x");
                        assert_eq!(following.is_some(), pair, "{id}");
                    }
                    ChipLookData::Items {
                        state, count, done, ..
                    } => {
                        assert_eq!(done.is_some(), id == "todo", "{id}");
                        assert_eq!(*state, opentaskbar_ui::chip_look::ItemState::Filled, "{id}");
                        assert_eq!(count.as_deref(), Some("3"), "{id}");
                    }
                    ChipLookData::Custom { share, value, .. } => {
                        assert!(share.is_some() && value != "!", "{id}: {data:?}");
                    }
                    ChipLookData::Stars { trend, .. } => assert!(trend.len() > 1, "{id}"),
                    ChipLookData::City { minute, .. } => assert!(minute.is_some(), "{id}"),
                    ChipLookData::Contributions { .. }
                    | ChipLookData::Period { .. }
                    | ChipLookData::Prayer { .. }
                    | ChipLookData::Controls { .. }
                    | ChipLookData::Layout { .. }
                    | ChipLookData::Capture(_)
                    | ChipLookData::Composed(_)
                    | ChipLookData::Extended(_) => {}
                }
                let width = preview_width_for_spec(&spec, 0.0, &settings, 1.0);
                assert!((40.0..260.0).contains(&width), "{id} {choice:?}: {width}");
            }
        }
    }

    #[test]
    fn repository_samples_fill_the_original_card_and_never_replace_real_data() {
        use opentaskbar_core::settings::ChipLook;
        use opentaskbar_ui::chip_look::ChipLookData;
        let mut settings = DockSettings::default();
        let runtime = preview_runtime(&settings);
        let original = |runtime: &widgets::WidgetRuntime, settings: &DockSettings| {
            let (mut spec, _) = preview_spec(runtime, "gitstatus", settings, true);
            widgets::fill_look_sample(&mut spec, "gitstatus", settings);
            match spec {
                WidgetChipSpec::IslandDevPill {
                    primary, secondary, ..
                } => (primary, secondary),
                other => panic!("{other:?}"),
            }
        };
        let (branch, state) = original(&runtime, &settings);
        assert!(branch == "main" && state.is_some());

        {
            let mut cache = runtime.git_status.lock().expect("cache");
            cache.snapshot = Some(widgets::telemetry::GitStatusSnapshot {
                repository_name: "api".into(),
                branch: Some("develop".into()),
                ahead: Some(0),
                behind: Some(0),
                changed_files: 0,
                last_commit: None,
                retrieved_at_unix: 0,
            });
            cache.state = widgets::telemetry::GitStatusState::Available;
        }
        assert_eq!(original(&runtime, &settings).0, "develop");
        settings.set_chip_look("gitstatus", ChipLook::Commit);
        let (spec, _) = preview_spec(&runtime, "gitstatus", &settings, true);
        assert!(matches!(
            spec,
            WidgetChipSpec::Styled {
                data: ChipLookData::Repo { name, sync: None, clean: Some(true), commit: None, .. },
                ..
            } if name == "api"
        ));
    }

    #[test]
    fn quote_samples_never_replace_a_reported_price() {
        let mut settings = DockSettings::default();
        let chip = |rate: Option<&str>| WidgetChipSpec::Currency {
            pair: "USD/TRY".into(),
            rate: rate.map(str::to_owned),
            change: None,
            change_positive: false,
            stale: true,
            status: String::new(),
        };
        let read = |rate, settings: &DockSettings| {
            let mut spec = chip(rate);
            widgets::fill_look_sample(&mut spec, "currency", settings);
            match spec {
                WidgetChipSpec::Currency {
                    rate,
                    change,
                    stale,
                    ..
                } => (rate, change.is_some(), stale),
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(
            read(Some("42.18"), &settings),
            (Some("42.18".to_owned()), false, true)
        );
        let (rate, change, stale) = read(None, &settings);
        assert!(rate.is_some() && change && !stale);
        settings.set_currency_show_change(false);
        assert!(!read(None, &settings).1, "a hidden change stays hidden");
    }

    #[test]
    fn chip_look_previews_keep_live_timer_readings() {
        use opentaskbar_core::settings::ChipLook;
        use opentaskbar_ui::chip_look::{ChipLookData, TimerState};
        let mut settings = DockSettings::default();
        settings.set_chip_look("countdown", ChipLook::Ring);
        let mut runtime = preview_runtime(&settings);
        runtime.countdown_running = false;
        runtime.countdown_remaining_secs = 0;
        runtime.countdown_total_secs = 60;
        let (spec, _) = preview_spec(&runtime, "countdown", &settings, true);
        assert!(matches!(
            spec,
            WidgetChipSpec::Styled {
                data: ChipLookData::Timer {
                    state: TimerState::Done,
                    share: Some(0),
                    ..
                },
                ..
            }
        ));
    }

    #[test]
    fn resource_preview_cache_and_all_appearances_render_valid_specs() {
        use opentaskbar_core::settings::{StorageAppearance, SystemStatsAppearance};
        let mut settings = DockSettings::default();
        let cache = WidgetPreviews {
            original: settings.clone(),
            expanded: expanded_settings(&settings),
            dark: true,
            theme_generation: 3,
            scale: 1.0,
            fit: 1.0,
            custom_descriptors: Arc::default(),
            chips: RefCell::new(HashMap::new()),
            screen_time_styles: RefCell::new(HashMap::new()),
            media_style_chips: RefCell::new(HashMap::new()),
        };
        assert!(cache.matches(&settings, true, 3, 1.0));
        assert!(!cache.matches(&settings, false, 3, 1.0));
        assert!(!cache.matches(&settings, true, 4, 1.0));
        assert!(!cache.matches(&settings, true, 3, 1.25));

        let runtime = preview_runtime(&settings);
        for choice in SystemStatsAppearance::ALL {
            settings.stats_appearance = choice;
            assert_eq!(
                cache.matches(&settings, true, 3, 1.0),
                choice == SystemStatsAppearance::Original
            );
            for dark in [false, true] {
                let (spec, _) =
                    preview_spec(&runtime, "stats", &expanded_settings(&settings), dark);
                assert!(matches!(
                    spec,
                    WidgetChipSpec::SystemStats {
                        appearance,
                        ref columns,
                        ref histories,
                        ..
                    } if appearance == choice
                        && !columns.is_empty()
                        && (choice != SystemStatsAppearance::Sparklines || !histories.is_empty())
                ));
                assert!(preview_width_for_spec(&spec, 114.0, &settings, 1.0) >= 64.0);
            }
        }

        settings.stats_appearance = SystemStatsAppearance::Original;
        for choice in StorageAppearance::ALL {
            settings.storage_appearance = choice;
            assert_eq!(
                cache.matches(&settings, true, 3, 1.0),
                choice == StorageAppearance::Original
            );
            for dark in [false, true] {
                let (spec, _) =
                    preview_spec(&runtime, "storage", &expanded_settings(&settings), dark);
                assert!(matches!(
                    spec,
                    WidgetChipSpec::Storage {
                        appearance,
                        ref drives,
                        ref entries,
                        ..
                    } if appearance == choice
                        && !drives.is_empty()
                        && (choice.is_original() || !entries.is_empty())
                ));
                assert!(preview_width_for_spec(&spec, 104.0, &settings, 1.0) >= 76.0);
            }
        }
    }

    #[test]
    fn weather_preview_cache_tracks_appearance_detail_unit_theme_and_scale() {
        use opentaskbar_core::settings::{TemperatureUnit, WeatherAppearance, WeatherDetailMode};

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
            screen_time_styles: RefCell::new(HashMap::new()),
            media_style_chips: RefCell::new(HashMap::new()),
        };
        assert!(cache.matches(&settings, true, 7, 1.0));
        assert!(!cache.matches(&settings, false, 7, 1.0));
        assert!(!cache.matches(&settings, true, 8, 1.0));
        assert!(!cache.matches(&settings, true, 7, 1.5));

        let runtime = preview_runtime(&settings);
        for appearance in WeatherAppearance::ALL {
            settings.weather_appearance = appearance;
            assert_eq!(
                cache.matches(&settings, true, 7, 1.0),
                appearance == WeatherAppearance::Original
            );
            for detail in WeatherDetailMode::ALL {
                settings.weather_detail_mode = detail;
                settings.weather_unit = TemperatureUnit::Fahrenheit;
                let (spec, _) =
                    preview_spec(&runtime, "weather", &expanded_settings(&settings), true);
                match spec {
                    WidgetChipSpec::Weather {
                        available,
                        temp,
                        style,
                        ..
                    } => {
                        assert!(available);
                        assert!(temp.ends_with("°F"), "expected Fahrenheit temp, got {temp}");
                        if appearance.is_original() {
                            assert!(style.is_none());
                        } else {
                            let s = style.expect("styled preview fixture");
                            assert_eq!(s.appearance, appearance);
                            assert_eq!(s.detail, detail);
                            assert_eq!(s.hourly.len(), 3);
                        }
                    }
                    other => panic!("expected Weather chip spec, got {other:?}"),
                }
            }
        }
    }

    #[test]
    fn clock_and_power_mode_preview_cache_tracks_appearance_theme_and_scale() {
        use opentaskbar_core::settings::{
            ClockAppearance, PowerModeAppearance, PowerModeLabelMode,
        };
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
            screen_time_styles: RefCell::new(HashMap::new()),
            media_style_chips: RefCell::new(HashMap::new()),
        };
        assert!(cache.matches(&settings, true, 7, 1.0));
        assert!(!cache.matches(&settings, false, 7, 1.0));
        assert!(!cache.matches(&settings, true, 8, 1.0));
        assert!(!cache.matches(&settings, true, 7, 1.5));

        let runtime = preview_runtime(&settings);
        for choice in ClockAppearance::ALL {
            settings.clock_appearance = choice;
            assert_eq!(
                cache.matches(&settings, true, 7, 1.0),
                choice == ClockAppearance::Original
            );
            for dark in [false, true] {
                let (spec, _) =
                    preview_spec(&runtime, "clock", &expanded_settings(&settings), dark);
                assert!(matches!(
                    spec,
                    WidgetChipSpec::Clock { appearance, .. } if appearance == choice
                ));
            }
        }
        settings.clock_appearance = ClockAppearance::Original;

        for choice in PowerModeAppearance::ALL {
            settings.power_mode_appearance = choice;
            assert_eq!(
                cache.matches(&settings, true, 7, 1.0),
                choice == PowerModeAppearance::GaugeLabel
            );
            for dark in [false, true] {
                let (spec, _) =
                    preview_spec(&runtime, "powermode", &expanded_settings(&settings), dark);
                assert!(matches!(
                    spec,
                    WidgetChipSpec::PowerMode {
                        appearance,
                        available: true,
                        ..
                    } if appearance == choice
                ));
            }
        }
        settings.power_mode_appearance = PowerModeAppearance::GaugeLabel;
        settings.power_mode_label_mode = PowerModeLabelMode::Full;
        assert!(!cache.matches(&settings, true, 7, 1.0));
        settings.power_mode_label_mode = PowerModeLabelMode::Short;
        settings.power_mode_color_emphasis = true;
        assert!(!cache.matches(&settings, true, 7, 1.0));
    }

    /// Asks for a little more room than the estimate, like a font that runs wide.
    struct WideFonts;

    const EXTRA: f32 = 17.0;

    impl crate::ChipPreviewRenderer for WideFonts {
        fn paint_widget_chip(
            &self,
            _spec: &WidgetChipSpec,
            _data: &ChipPaintData,
            _width: f32,
            _height: f32,
            _scale: f32,
            _is_dark: bool,
            _border_color: Option<opentaskbar_design::Rgb>,
            _border_thickness: f32,
            _chrome: opentaskbar_ui::chip_spec::ChipChrome,
        ) -> windows::core::Result<image::RgbaImage> {
            Ok(image::RgbaImage::new(1, 1))
        }

        fn widget_chip_width(&self, _spec: &WidgetChipSpec, width: f32, _height: f32) -> f32 {
            width + EXTRA
        }
    }

    #[test]
    fn cards_are_as_wide_as_the_painter_needs_and_the_large_preview_keeps_its_size() {
        use opentaskbar_core::settings::AiWidgetStyle;
        let id = "aiusage_claude";
        let mut settings = DockSettings::default();
        let looks = opentaskbar_core::settings::AiWidgetFamily::for_widget(id)
            .expect("usage widget")
            .appearances();
        let widths = |settings: &DockSettings, look| {
            let previews = WidgetPreviews::new(settings, true, 0, 1.0, Arc::default());
            let runtime = preview_runtime(settings);
            let width = |key: &PreviewKey| previews.build_chip(&runtime, key).width;
            (
                width(&PreviewKey::AiAppearance(id, look)),
                width(&widget_preview_key(id, settings)),
            )
        };
        for &appearance in &looks[1..] {
            settings.set_ai_widget_style(
                id,
                AiWidgetStyle {
                    appearance,
                    show_reset: true,
                },
            );
            let estimated = widths(&settings, appearance);
            // The renderer is installed per thread; no other test may see this one.
            let settings = settings.clone();
            let measured = std::thread::spawn(move || {
                crate::install_chip_preview_renderer(Arc::new(WideFonts));
                widths(&settings, appearance)
            })
            .join()
            .expect("measure widths");
            assert_eq!(measured.0, estimated.0 + EXTRA, "{appearance:?}");
            assert_eq!(
                measured.1,
                estimated.1.max(measured.0),
                "{appearance:?}: only a look that would not fit may widen the large preview"
            );
        }
    }

    #[test]
    fn idle_widgets_borrow_a_telling_sample_and_live_ones_keep_their_own() {
        use opentaskbar_ui::atmosphere::CaffeineMood;
        use opentaskbar_ui::chip_look::ChipLookData;
        let filled = |mut spec: WidgetChipSpec, id: &str| {
            fill_card_sample(&mut spec, id);
            spec
        };
        let controls = |on: [bool; 3]| WidgetChipSpec::QuickSettings {
            pills: on.map(|on| ("W".to_owned(), on)),
            order: opentaskbar_core::settings::QuickSettingsGroup::ALL,
        };
        let states = |spec: &WidgetChipSpec| match spec {
            WidgetChipSpec::QuickSettings { pills, .. } => pills.clone().map(|(_, on)| on),
            other => panic!("unexpected {other:?}"),
        };
        assert_eq!(
            states(&filled(controls([false; 3]), "quicksettings")),
            [true, false, true]
        );
        let own = [false, true, false];
        assert_eq!(states(&filled(controls(own), "quicksettings")), own);

        let timer = |running, text: &str| WidgetChipSpec::Timed {
            is_focus: false,
            running,
            text: text.to_owned(),
        };
        let text = |spec: &WidgetChipSpec| match spec {
            WidgetChipSpec::Timed { text, running, .. } => (text.clone(), *running),
            other => panic!("unexpected {other:?}"),
        };
        assert_eq!(
            text(&filled(timer(false, "00:00"), "countdown")),
            (
                widgets::format_mm_secs(widgets::preview_fixtures::SAMPLE_COUNTDOWN_REMAINING_SECS),
                true,
            )
        );
        for (id, running, own) in [("countdown", true, "04:12"), ("stopwatch", false, "00:00")] {
            assert_eq!(
                text(&filled(timer(running, own), id)),
                (own.to_owned(), running)
            );
        }

        let awake = |mood, remaining: Option<&str>| WidgetChipSpec::Awake {
            mood,
            label: "Awake",
            remaining: remaining.map(str::to_owned),
            keep_display: false,
        };
        let session = |spec: &WidgetChipSpec| match spec {
            WidgetChipSpec::Awake {
                mood, remaining, ..
            } => (*mood, remaining.clone()),
            other => panic!("unexpected {other:?}"),
        };
        let (mood, remaining) = session(&filled(awake(CaffeineMood::Off, None), "awake"));
        assert!(mood == CaffeineMood::ActiveTimed && remaining.is_some());
        let own = awake(CaffeineMood::ActiveTimed, Some("12m"));
        assert_eq!(
            session(&filled(own, "awake")),
            (CaffeineMood::ActiveTimed, Some("12m".to_owned()))
        );

        let share = |share| {
            let spec = WidgetChipSpec::Styled {
                base: Box::new(timer(false, "")),
                look: opentaskbar_core::settings::ChipLook::Ring,
                data: ChipLookData::Period {
                    unit: "Day".into(),
                    percent: "own".into(),
                    left: "own".into(),
                    share,
                },
            };
            match filled(spec, "weekprogress") {
                WidgetChipSpec::Styled {
                    data: ChipLookData::Period { share, percent, .. },
                    ..
                } => (share, percent == "own"),
                other => panic!("unexpected {other:?}"),
            }
        };
        assert_eq!(share(430), (430, true));
        assert_eq!(share(20), (620, false));
    }

    #[test]
    fn appearance_cards_ignore_part_layout_but_live_preview_keeps_it() {
        use opentaskbar_core::settings::{
            ChipPartLayout, ClockAppearance, NetSpeedAppearance, PowerModeAppearance,
        };
        use opentaskbar_ui::chip_look::ChipLookData;
        let mut settings = DockSettings::default();
        for id in ["clock", "powermode", "netspeed"] {
            settings.set_chip_part_layout(id, Some(ChipPartLayout::default()));
        }
        let runtime = preview_runtime(&settings);
        let cache = WidgetPreviews::new(&settings, false, 0, 1.0, Arc::default());
        let build = |key| cache.build_chip(&runtime, &key).spec;
        for choice in ClockAppearance::ALL {
            assert!(
                matches!(build(PreviewKey::ClockAppearance(choice)),WidgetChipSpec::Clock{appearance,..} if appearance==choice)
            );
        }
        for choice in NetSpeedAppearance::ALL {
            assert!(
                matches!(build(PreviewKey::NetSpeedAppearance(choice)),WidgetChipSpec::NetSpeed{appearance,..} if appearance==choice)
            );
        }
        for choice in PowerModeAppearance::ALL {
            assert!(!matches!(
                build(PreviewKey::PowerModeAppearance(choice)),
                WidgetChipSpec::Styled {
                    data: ChipLookData::Composed(_),
                    ..
                }
            ));
        }
        assert!(matches!(
            build(widget_preview_key("clock", &settings)),
            WidgetChipSpec::Styled {
                data: ChipLookData::Composed(_),
                ..
            }
        ));
        assert_eq!(
            cache.expanded.widget_personal("clock"),
            settings.widget_personal("clock")
        );
    }

    #[test]
    fn personalized_layout_changes_preview_key_and_produces_composed_spec() {
        use opentaskbar_core::settings::{ChipPart, ChipPartLayout};
        use opentaskbar_ui::chip_look::ChipLookData;

        let baseline = DockSettings::default();
        let mut custom = baseline.clone();
        let mut layout = ChipPartLayout::default();
        assert!(layout.move_part(ChipPart::Icon, true));
        custom.set_chip_part_layout("stats", Some(layout));

        assert_ne!(
            widget_preview_key("stats", &baseline),
            widget_preview_key("stats", &custom),
        );
        let cache = WidgetPreviews::new(&baseline, true, 1, 1.0, Arc::default());
        assert!(!cache.matches(&custom, true, 1, 1.0));

        let runtime = preview_runtime(&custom);
        let (spec, _) = preview_spec(&runtime, "stats", &custom, true);
        assert!(matches!(
            spec,
            WidgetChipSpec::Styled {
                data: ChipLookData::Composed(_),
                ..
            }
        ));
    }

    #[test]
    fn personalized_layout_previews_cover_special_widgets_and_restore_media_hint() {
        use opentaskbar_core::settings::{ChipPart, ChipPartLayout};
        use opentaskbar_ui::chip_look::ChipLookData;
        use opentaskbar_ui::chip_spec::{MediaChipHint, chip_media_hint, set_chip_media_hint};

        let mut layout = ChipPartLayout::default();
        assert!(layout.move_part(ChipPart::Icon, true));

        let original_hint = chip_media_hint();
        let sentinel = MediaChipHint {
            has_media: false,
            playing: false,
            progress: 0.25,
            ..MediaChipHint::default()
        };
        set_chip_media_hint(sentinel.clone());

        for id in [
            "media",
            "screenshot",
            "awake",
            "bluetoothbattery",
            "powermode",
            "stopwatch",
            "countdown",
            "focus",
            "filedrop",
        ] {
            let baseline = DockSettings::default();
            let mut custom = baseline.clone();
            custom.set_chip_part_layout(id, Some(layout.clone()));
            assert_ne!(
                widget_preview_key(id, &baseline),
                widget_preview_key(id, &custom),
                "{id}"
            );

            let runtime = preview_runtime(&custom);
            let (plain, _) = preview_spec(&runtime, id, &baseline, true);
            assert!(
                !matches!(
                    plain,
                    WidgetChipSpec::Styled {
                        data: ChipLookData::Composed(_),
                        ..
                    }
                ),
                "{id} without layout must stay uncomposed"
            );

            let (composed, _) = preview_spec(&runtime, id, &custom, true);
            assert!(
                matches!(
                    composed,
                    WidgetChipSpec::Styled {
                        data: ChipLookData::Composed(_),
                        ..
                    }
                ),
                "{id} with layout must produce composed spec"
            );
            assert!(
                preview_width_for_spec(&composed, 0.0, &custom, 1.0) > 0.0,
                "{id} composed width must be computed"
            );
        }

        // Quick Settings never becomes composed.
        let baseline = DockSettings::default();
        let mut custom = baseline.clone();
        custom.set_chip_part_layout("quicksettings", Some(layout));
        assert_eq!(
            widget_preview_key("quicksettings", &baseline),
            widget_preview_key("quicksettings", &custom)
        );
        let runtime = preview_runtime(&custom);
        let (qs_spec, _) = preview_spec(&runtime, "quicksettings", &custom, true);
        assert!(matches!(qs_spec, WidgetChipSpec::QuickSettings { .. }));

        // Its button order does reach the card.
        let mut order = opentaskbar_core::settings::QuickSettingsGroup::ALL;
        order.reverse();
        custom.set_quick_settings_order(order);
        assert_ne!(
            widget_preview_key("quicksettings", &baseline),
            widget_preview_key("quicksettings", &custom)
        );
        let (qs_spec, _) = preview_spec(&runtime, "quicksettings", &custom, true);
        assert!(
            matches!(qs_spec, WidgetChipSpec::QuickSettings { order: drawn, .. } if drawn == order)
        );

        // A card shows the chip at rest, without the button that opens its details.
        custom.set_widget_expand("screenshot", true);
        let (shot, _) = preview_spec(&runtime, "screenshot", &custom, true);
        assert!(shot.tail().is_none());

        // Building a media preview must not leak sample data into the live hint.
        assert_eq!(chip_media_hint(), sentinel);
        set_chip_media_hint(original_hint);
    }

    #[test]
    fn appearance_preview_box_fits_large_and_extra_large_chips() {
        use opentaskbar_core::settings::DockSize;
        for size in [DockSize::Large, DockSize::ExtraLarge] {
            let settings = DockSettings {
                size,
                ..DockSettings::default()
            };
            let profile = opentaskbar_ui::layout::size_profile(&settings);
            let dock_fit = opentaskbar_design::widget_fit_scale(profile.shelf);
            for chip_fit in [APPEARANCE_CHIP_FIT, OPENCODE_CHIP_FIT] {
                let drawn = profile.cell * chip_fit / dock_fit;
                let box_height = appearance_preview_box_height(&settings, chip_fit);
                assert!(
                    box_height >= drawn,
                    "{size:?}: preview box {box_height} clips drawn chip {drawn}"
                );
            }
            assert!(
                appearance_preview_box_height(&settings, APPEARANCE_CHIP_FIT) > 38.0,
                "{size:?}: the old fixed 38 px box was too small"
            );
        }

        // Small docks keep the original 38 px preview well.
        let compact = DockSettings {
            size: DockSize::Compact,
            ..DockSettings::default()
        };
        assert_eq!(
            appearance_preview_box_height(&compact, APPEARANCE_CHIP_FIT),
            38.0
        );
    }

    #[test]
    fn wp2_dev_and_finance_looks_share_populated_preview_data() {
        use opentaskbar_ui::chip_look::ChipLookData;
        let settings = DockSettings::default();
        let samples = appearance_samples(&settings, true);
        let dev_ids = [
            "dev_resend",
            "dev_linear",
            "dev_supabase",
            "dev_github_notifications",
            "dev_github_activity",
            "dev_github_overview",
            "dev_leetcode",
            "dev_plausible",
            "dev_datafast",
            "dev_dub",
        ];
        for id in dev_ids {
            let matching: Vec<_> = samples.iter().filter(|s| s.widget == id).collect();
            assert!(!matching.is_empty(), "missing samples for {id}");
            for sample in matching {
                let is_error_wait = matches!(
                    &sample.live.spec,
                    WidgetChipSpec::Styled {
                        data: ChipLookData::Waiting { placeholder, .. },
                        ..
                    } if placeholder == "–"
                );
                assert!(
                    !is_error_wait,
                    "{id} ({}) must not fall back to unconfigured dash in preview",
                    sample.look
                );
            }
        }
        for id in ["currency", "crypto", "stockmarket"] {
            let matching: Vec<_> = samples.iter().filter(|s| s.widget == id).collect();
            assert!(!matching.is_empty(), "missing samples for {id}");
            for sample in matching {
                let populated = match &sample.live.spec {
                    WidgetChipSpec::Currency { rate, .. } => rate.is_some(),
                    WidgetChipSpec::Crypto { price, .. }
                    | WidgetChipSpec::StockMarket { price, .. } => price.is_some(),
                    WidgetChipSpec::Styled {
                        data: ChipLookData::Quote { price, .. },
                        ..
                    } => price.is_some(),
                    _ => false,
                };
                assert!(
                    populated,
                    "{id} ({}) must expose populated deterministic quote data",
                    sample.look
                );
            }
        }
    }
}
