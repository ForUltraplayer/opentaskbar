//! Deterministic, isolated fixture seeders used ONLY by Preview Studio
//! (`OpenTaskBar.exe --preview`) and its offscreen renderer.
//!
//! Nothing in the live dock, Dynamic Island, or background telemetry workers
//! calls this module. No OS power requests, network requests, or disk writes
//! are performed when seeding a preview runtime.

use std::sync::{Arc, Mutex};

use opentaskbar_core::i18n::{self as loc, StrTranslationExt as _};
use opentaskbar_core::settings::DockSettings;
use opentaskbar_widgets::media_ambient::sample_preview_artwork;
use opentaskbar_widgets::telemetry::{
    self, AnalyticsDailyPoint, AnalyticsSnapshot, BluetoothBatteryDevice, BluetoothDeviceKind,
    CryptoAssetSnapshot, CryptoAssetStatus, CryptoMarketSnapshot, CryptoStatus,
    CurrencyQuoteSnapshot, CurrencyRatePoint, CurrencyStatus, DriveSpace, KickChannelStatus,
    PrayerCache, PrayerDay, StockCandle, StockListQuote, StockMarketSnapshot, StockMarketStatus,
    TimelineStatus, TwitchChannelStatus, WeatherHourlyPoint, WeatherKind,
};

use crate::{PreviewClock, WidgetPollSnapshot, WidgetRuntime, awake};

/// Shared deterministic sample durations for timers and Keep Awake across widget
/// card previews, styled chip looks, and Preview Studio.
pub const SAMPLE_COUNTDOWN_TOTAL_SECS: u64 = 900;
pub const SAMPLE_COUNTDOWN_REMAINING_SECS: u64 = 558;
pub const SAMPLE_FOCUS_REMAINING_SECS: u64 = 18 * 60 + 45;
pub const SAMPLE_AWAKE_MINUTES: u32 = 90;
pub const SAMPLE_STOPWATCH_SECS: u64 = 154;
pub const SAMPLE_STOPWATCH_CS: u32 = 56;

/// Deterministic render configuration for future visual regression tests
/// (fixed clock, theme polarity, locale, DPI scale, and logical viewport).
#[derive(Clone, Debug, PartialEq)]
pub struct PreviewRenderConfig {
    pub clock: PreviewClock,
    pub is_dark: bool,
    pub locale: String,
    pub dpi_scale: f32,
    pub width_dips: f32,
    pub height_dips: f32,
}

impl Default for PreviewRenderConfig {
    fn default() -> Self {
        Self {
            clock: PreviewClock::default_fixed(),
            is_dark: true,
            locale: "en-US".to_owned(),
            dpi_scale: 1.0,
            width_dips: 420.0,
            height_dips: 320.0,
        }
    }
}

impl PreviewRenderConfig {
    /// Builds an isolated `DockSettings` from defaults matching this config's
    /// locale and theme polarity.
    #[must_use]
    pub fn isolated_settings(&self) -> DockSettings {
        let mut settings = DockSettings::default();
        if !self.locale.trim().is_empty() {
            self.locale.clone_into(&mut settings.language);
        }
        settings.theme = if self.is_dark {
            opentaskbar_core::settings::AppTheme::Dark
        } else {
            opentaskbar_core::settings::AppTheme::Light
        };
        preview_studio_settings(&settings)
    }

    /// Creates a fail-closed seeded `WidgetRuntime` pinned to this config.
    #[must_use]
    pub fn build_runtime(&self) -> (DockSettings, WidgetRuntime) {
        let settings = self.isolated_settings();
        let mut runtime = WidgetRuntime::for_preview_with_clock(&settings, self.clock);
        seed_preview_studio_runtime(&mut runtime, &settings);
        (settings, runtime)
    }
}

/// Deterministic 24x16 slate-indigo gradient PNG encoded as base64 for isolated
/// Clipboard History Media previews (zero disk or user-data access).
const PREVIEW_CLIPBOARD_PNG_B64: &str = "iVBORw0KGgoAAAANSUhEUgAAABgAAAAQCAIAAACDRijCAAACvklEQVR42g3MwQZoRQAA0PmiJyIiIpMbQyPD0MjEMHTlxnDlxiwiWkS8xSNaxOMtIlpEtIh4X9Y5H3DCi/hteCd+F96NO7wXvw/vxx/CB/HH8GH8KXwUfw4fx5fhk/gqpPhL+DT+Gj6Lv4USX4ca34TP4+/hi/hH+DL+GUb8K8z4d/gq/hO+jv+Gb+J/YcW34cXhP/yH//Af/sN/+A//4T/8h//wH/7Df/gP/+E//If/8B/+w3/4D3/yJ3/yJ3/yJ3/yJ3/yJ3/yJ3/yJ3/yJ3/yJ3/yJ3/yJ3/2Z3/2Z3/2Z3/2Z3/2Z3/2Z3/2Z3/2Z3/2Z3/2Z3/2Z3/2Z3/xF3/xF3/xF3/xF3/xF3/xF3/xF3/xF3/xF3/xF3/xF3/xF3/1V3/1V3/1V3/1V3/1V3/1V3/1V3/1V3/1V3/1V3/1V3/1V3/zN3/zN3/zN3/zN3/zN3/zN3/zN3/zN3/zN3/zN3/zN3/zN3/3d3/3d3/3d3/3d3/3d3/3d3/3d3/3d3/3d3/3d3/3d3/3d//wD//wD//wD//wD//wD//wD//wD//wD//wD//wD//wD//wD//0T//0T//0T//0T//0T//0T//0T//0T//0T//0T//0T//0T//pP/2n//Sf/tN/+k//6T/9p//0n/7Tf/pP/+k//af/9J/+03/6T//lv/yX//Jf/st/+S//5b/8l//yX/7Lf/kv/+W//Jf/8l/+y3/5L//yL//yL//yL//yL//yL//yL//yL//yL//yL//yL//yL//yL//tv/23//bf/tt/+2//7b/9t//23/7bf/tv/+2//bf/9t/+23/7b//jf/yP//E//sf/+B//43/8j//xP/7H//gf/+N//I//8T/+x//4H//2b//2b//2b//2b//2b//2b//2b//2b//2b//2b//2b//277f/A9YE8FAt5AScAAAAAElFTkSuQmCC";

/// Returns an isolated `DockSettings` built strictly from `DockSettings::default()`
/// plus only non-personal display overrides (`language`, `theme`), so real user
/// cities, social handles, channels, repository paths, AI consent flags, clipboard
/// preferences, and custom tokens can never leak into Preview Studio.
#[must_use]
pub fn preview_studio_settings(source: &DockSettings) -> DockSettings {
    let mut settings = DockSettings::default();
    if !source.language.trim().is_empty() {
        source.language.clone_into(&mut settings.language);
    } else {
        "en-US".clone_into(&mut settings.language);
    }
    settings.theme = match source.theme {
        opentaskbar_core::settings::AppTheme::Light => opentaskbar_core::settings::AppTheme::Light,
        _ => opentaskbar_core::settings::AppTheme::Dark,
    };
    "Ankara".clone_into(&mut settings.weather_city);
    "TR".clone_into(&mut settings.prayer_country);
    "Ankara".clone_into(&mut settings.prayer_city);
    settings.prayer_method = Some(13);
    settings.set_widget_enabled("prayer", true);
    // Non-personal synthetic handles & channel lists so Twitch, Kick, Plausible,
    // Social, and Clipboard History preview their populated surfaces cleanly.
    settings.extra.insert(
        crate::catalog_ops::TWITCH_CHANNELS_SETTING.to_owned(),
        serde_json::json!(["denizplays", "atolye"]),
    );
    settings.extra.insert(
        crate::catalog_ops::KICK_CHANNELS_SETTING.to_owned(),
        serde_json::json!(["eceatolye"]),
    );
    "opentaskbar.dev".clone_into(&mut settings.plausible_site_id);
    "@opentaskbarstudio".clone_into(&mut settings.youtube_channel_id);
    "denizplays".clone_into(&mut settings.social_twitch_handle);
    "eceatolye".clone_into(&mut settings.social_kick_handle);
    "opentaskbar".clone_into(&mut settings.social_instagram_handle);
    "opentaskbar".clone_into(&mut settings.social_x_handle);
    settings.set_clipboard_history_enabled(true);
    settings
}

/// Deterministic clear-sky Ankara weather cache with hourly and 3-day forecast.
#[must_use]
pub fn sample_weather_cache(settings: &DockSettings) -> telemetry::WeatherCache {
    sample_weather_cache_at(settings, PreviewClock::default_fixed())
}

/// Clock-injected variant of [`sample_weather_cache`] for deterministic tests.
#[must_use]
pub fn sample_weather_cache_at(
    settings: &DockSettings,
    clock: PreviewClock,
) -> telemetry::WeatherCache {
    let city = if settings.weather_city.trim().is_empty() {
        "Ankara".to_owned()
    } else {
        settings.weather_city.clone()
    };
    telemetry::WeatherCache {
        requested_city: city.clone(),
        city,
        temp_c: "22°C".to_owned(),
        temp_c_val: Some(22.0),
        condition: loc::t(loc::Key::WeatherClear).to_owned(),
        is_rain: false,
        kind: WeatherKind::Clear,
        feels_like: "21°C".to_owned(),
        feels_like_c_val: Some(21.0),
        humidity: "44%".to_owned(),
        wind: "12 km/h".to_owned(),
        wind_kmh_val: Some(12.0),
        today_range: "24° / 14°".to_owned(),
        today_hi_c: Some(24.0),
        today_lo_c: Some(14.0),
        forecast_days: vec![
            (
                loc::t(loc::Key::WeatherTomorrow).to_owned(),
                loc::t(loc::Key::WeatherClear).to_owned(),
                "25° / 15°".to_owned(),
            ),
            (
                loc::t(loc::Key::WidgetWeekdayShortMon).to_owned(),
                loc::t(loc::Key::WeatherCloudy).to_owned(),
                "20° / 12°".to_owned(),
            ),
            (
                loc::t(loc::Key::WidgetWeekdayShortTue).to_owned(),
                loc::t(loc::Key::WeatherRain).to_owned(),
                "17° / 10°".to_owned(),
            ),
        ],
        forecast_hi_lo_c: vec![
            (Some(25.0), Some(15.0)),
            (Some(20.0), Some(12.0)),
            (Some(17.0), Some(10.0)),
        ],
        forecast_kinds: vec![WeatherKind::Clear, WeatherKind::Cloudy, WeatherKind::Rain],
        hourly: vec![
            WeatherHourlyPoint {
                hour_label: "15:00".to_owned(),
                temp_c: 22.0,
                kind: WeatherKind::Clear,
                precip_prob: Some(0),
            },
            WeatherHourlyPoint {
                hour_label: "16:00".to_owned(),
                temp_c: 23.0,
                kind: WeatherKind::Clear,
                precip_prob: Some(5),
            },
            WeatherHourlyPoint {
                hour_label: "17:00".to_owned(),
                temp_c: 21.0,
                kind: WeatherKind::Cloudy,
                precip_prob: Some(10),
            },
            WeatherHourlyPoint {
                hour_label: "18:00".to_owned(),
                temp_c: 19.0,
                kind: WeatherKind::Cloudy,
                precip_prob: Some(15),
            },
            WeatherHourlyPoint {
                hour_label: "19:00".to_owned(),
                temp_c: 17.0,
                kind: WeatherKind::Cloudy,
                precip_prob: Some(20),
            },
            WeatherHourlyPoint {
                hour_label: "20:00".to_owned(),
                temp_c: 15.0,
                kind: WeatherKind::Clear,
                precip_prob: Some(5),
            },
        ],
        utc_offset_secs: Some(3 * 3600),
        fetch_failed: false,
        wmo_code: Some(0),
        last_fetch: Some(clock.instant),
        loading: false,
        geocoded_place: None,
    }
}

/// Builds a valid two-day `PrayerCache` anchored to the fixed preview clock so
/// prayer period resolution and countdowns are deterministic in Preview Studio.
#[must_use]
pub fn sample_prayer_cache(settings: &DockSettings) -> PrayerCache {
    sample_prayer_cache_at(settings, PreviewClock::default_fixed())
}

/// Clock-injected variant of [`sample_prayer_cache`] for deterministic tests.
#[must_use]
pub fn sample_prayer_cache_at(settings: &DockSettings, clock: PreviewClock) -> PrayerCache {
    let now_secs = clock.utc_unix_secs;
    let offset_min: i16 = clock.local_offset_mins as i16;
    let local_days = (now_secs + i64::from(offset_min) * 60).div_euclid(86_400);
    let make_day = |day_offset: i64| -> PrayerDay {
        let day = local_days + day_offset;
        let (y, m, d) = opentaskbar_core::civil_from_days(day);
        let date_str = format!("{y:04}-{m:02}-{d:02}");
        let base_utc_min = day * 1440 - i64::from(offset_min);
        PrayerDay {
            d: date_str,
            u: [
                base_utc_min + 6 * 60 + 25,  // Fajr
                base_utc_min + 7 * 60 + 52,  // Sunrise
                base_utc_min + 12 * 60 + 56, // Dhuhr
                base_utc_min + 15 * 60 + 24, // Asr
                base_utc_min + 17 * 60 + 46, // Maghrib
                base_utc_min + 19 * 60 + 8,  // Isha
            ],
            o: [offset_min; 6],
        }
    };
    let (cc, city) = settings.prayer_location().unwrap_or(("TR", "Ankara"));
    let key = telemetry::PrayerRefreshKey::new(cc, city, settings.prayer_method_id());
    PrayerCache {
        v: telemetry::PRAYER_CACHE_VERSION,
        cc: key.country,
        city: key.city,
        m: key.method,
        tz: "Europe/Istanbul".to_owned(),
        days: [make_day(0), make_day(1)],
    }
}

/// Seeds an isolated `WidgetRuntime` with deterministic fixtures for every
/// atmosphere- and telemetry-backed widget so Preview Studio displays complete
/// surfaces without polling hardware, network, or OS power APIs.
pub fn seed_preview_studio_runtime(runtime: &mut WidgetRuntime, settings: &DockSettings) {
    let clock = runtime
        .preview_clock
        .unwrap_or_else(PreviewClock::default_fixed);
    let now = clock.instant;

    // System stats (synthetic histories + top processes; zero host process probes)
    runtime.cpu_pct = 24;
    runtime.ram_pct = 50;
    runtime.gpu_pct = 37;
    runtime.gpu_temp_c = Some(68);
    runtime.gpu_samples = 2;
    runtime.stats_uptime = loc::t("StatsUptimeDaysFormat".args(&["4", "12", "34"]));
    for (c, r, g) in [
        (0.18_f32, 0.44_f32, 0.24_f32),
        (0.22, 0.45, 0.29),
        (0.29, 0.47, 0.34),
        (0.26, 0.48, 0.31),
        (0.31, 0.49, 0.42),
        (0.27, 0.49, 0.39),
        (0.21, 0.48, 0.33),
        (0.25, 0.50, 0.38),
        (0.28, 0.50, 0.41),
        (0.23, 0.49, 0.35),
        (0.26, 0.50, 0.39),
        (0.24, 0.50, 0.37),
    ] {
        runtime.stats.cpu_history.push(c);
        runtime.stats.ram_history.push(r);
        runtime.stats.gpu_history.push(g);
    }
    if let Ok(mut top) = runtime.stats_top.lock() {
        *top = vec![
            crate::TopProcessRow {
                name: "Firefox".to_owned(),
                icon: None,
                bytes: 2_140_000_000,
                cpu_percent: Some(12.4),
                gpu_percent: Some(14.0),
            },
            crate::TopProcessRow {
                name: "Code".to_owned(),
                icon: None,
                bytes: 1_480_000_000,
                cpu_percent: Some(7.2),
                gpu_percent: Some(6.5),
            },
            crate::TopProcessRow {
                name: "Windows Terminal".to_owned(),
                icon: None,
                bytes: 420_000_000,
                cpu_percent: Some(2.6),
                gpu_percent: Some(1.8),
            },
            crate::TopProcessRow {
                name: "Explorer".to_owned(),
                icon: None,
                bytes: 310_000_000,
                cpu_percent: Some(1.4),
                gpu_percent: Some(0.9),
            },
        ];
    }
    if let Ok(mut top_cpu) = runtime.stats_top_cpu.lock() {
        *top_cpu = vec![
            ("Firefox".to_owned(), None, 12.4),
            ("Code".to_owned(), None, 7.2),
            ("Windows Terminal".to_owned(), None, 2.6),
        ];
    }

    // Network Speed (synthetic bps, session totals, adapter, and sparklines)
    runtime.net.rx_bps = Some(13_002_342);
    runtime.net.tx_bps = Some(3_355_443);
    runtime.net.session_rx = Some(1_845_000_000);
    runtime.net.session_tx = Some(412_000_000);
    "Wi-Fi · Preview".clone_into(&mut runtime.net.adapter_name);
    runtime.net_down_history.clear();
    runtime.net_up_history.clear();
    for down in [
        6_400_000_u64,
        8_100_000,
        10_200_000,
        7_900_000,
        11_500_000,
        14_200_000,
        12_000_000,
        9_800_000,
        11_400_000,
        13_500_000,
        12_100_000,
        13_002_342,
    ] {
        runtime.net_down_history.push_back(down);
    }
    for up in [
        1_200_000_u64,
        1_800_000,
        2_100_000,
        1_650_000,
        2_900_000,
        3_400_000,
        2_700_000,
        2_250_000,
        2_800_000,
        3_150_000,
        2_950_000,
        3_355_443,
    ] {
        runtime.net_up_history.push_back(up);
    }

    // Storage & Keyboard (deterministic synthetic drives & layout; never calls GetDriveTypeW)
    let sample_drives = vec![
        DriveSpace {
            letter: 'C',
            free_gb: 213.0,
            total_gb: 476.0,
        },
        DriveSpace {
            letter: 'D',
            free_gb: 640.0,
            total_gb: 1024.0,
        },
    ];
    if let Ok(mut poll) = runtime.poll_snapshot.lock() {
        *poll = WidgetPollSnapshot::with_fixed_samples(
            sample_drives.clone(),
            sample_drives,
            "TR".to_owned(),
            now,
        );
    }
    runtime.keyboard_layouts_cache = Some(crate::KeyboardLayoutsCache {
        checked: now,
        layouts: vec![
            (1, "TR".to_owned(), "Türkçe Q".to_owned()),
            (2, "EN".to_owned(), "English (US)".to_owned()),
        ],
    });

    // Display Brightness (threadless MockBrightnessBackend; zero WMI/DDC probes)
    runtime.brightness = Arc::new(
        opentaskbar_platform::brightness::BrightnessController::for_preview(vec![
            opentaskbar_platform::brightness::MonitorBrightness {
                id: "preview-internal".to_owned(),
                name: "Built-in Display".to_owned(),
                device_name: r"\\.\DISPLAY1".to_owned(),
                is_primary: true,
                is_internal: true,
                level: 75,
                min_raw: 0,
                max_raw: 100,
                source: opentaskbar_platform::brightness::BrightnessSource::InternalWmi,
            },
            opentaskbar_platform::brightness::MonitorBrightness {
                id: "preview-external".to_owned(),
                name: "Studio Display 27".to_owned(),
                device_name: r"\\.\DISPLAY2".to_owned(),
                is_primary: false,
                is_internal: false,
                level: 62,
                min_raw: 0,
                max_raw: 100,
                source: opentaskbar_platform::brightness::BrightnessSource::ExternalDdcCi,
            },
        ]),
    );

    // Power Mode (ephemeral in-memory backend with 3 synthetic Windows plans)
    let pm_snapshot = opentaskbar_platform::power_mode::PowerModeSnapshot {
        has_battery: true,
        source: opentaskbar_platform::power_mode::PowerSource::PluggedIn,
        battery_mode: opentaskbar_platform::power_mode::PowerMode::Balanced,
        plugged_in_mode: opentaskbar_platform::power_mode::PowerMode::Balanced,
        effective_mode: opentaskbar_platform::power_mode::PowerMode::Balanced,
        overlay_supported: true,
        plans: vec![
            opentaskbar_platform::power_mode::PowerPlan {
                id: opentaskbar_platform::power_mode::GUID_PLAN_POWER_SAVER,
                name: "Power saver".to_owned(),
                is_active: false,
            },
            opentaskbar_platform::power_mode::PowerPlan {
                id: opentaskbar_platform::power_mode::GUID_PLAN_BALANCED,
                name: "Balanced".to_owned(),
                is_active: true,
            },
            opentaskbar_platform::power_mode::PowerPlan {
                id: opentaskbar_platform::power_mode::GUID_PLAN_HIGH_PERFORMANCE,
                name: "High performance".to_owned(),
                is_active: false,
            },
        ],
        active_plan: Some(opentaskbar_platform::power_mode::GUID_PLAN_BALANCED),
        available: true,
    };
    runtime.power_mode = Arc::new(Mutex::new(crate::power_mode::PowerModeController::new(
        Arc::new(crate::power_mode::PreviewPowerModeBackend::new(pm_snapshot)),
    )));

    // Screen Time (in-memory sample tracker; zero disk I/O)
    if let Ok(mut st) = runtime.screen_time.lock() {
        *st = Some(crate::screen_time::preview_sample_tracker());
    }

    // Sticky Notes & Local Widgets (pathless in-memory stores; zero disk/clipboard)
    let _ = runtime.sticky_notes.add("Check Dark & Light contrast");
    let _ = runtime.sticky_notes.add("Verify DPI scaling at 1.5x");
    let now_ms = u64::try_from(clock.utc_unix_secs)
        .unwrap_or(0)
        .saturating_mul(1_000);
    if let Ok(mut store) = runtime.local_widget_store.lock() {
        let _ = store.transact(|data| {
            let _ = data.add_note(
                "Design Review".to_owned(),
                "Check contrast, spacing, and DPI scaling.".to_owned(),
                now_ms,
            );
            let _ = data.add_note(
                "Release Notes".to_owned(),
                "Summarize verified layout and fixture fixes.".to_owned(),
                now_ms.saturating_sub(60_000),
            );
            let _ = data.add_task("Audit Quick Settings slider".to_owned(), now_ms);
            let _ = data.add_task(
                "Verify File Drop metadata rows".to_owned(),
                now_ms.saturating_sub(30_000),
            );
            let _ = data.add_task(
                "Review tr-TR flyout headers".to_owned(),
                now_ms.saturating_sub(60_000),
            );
            let _ = data.add_file_reference(r"C:\Preview\dashboard-ui.png".to_owned(), now_ms, 10);
            let _ = data.add_file_reference(
                r"C:\Preview\release-notes.pdf".to_owned(),
                now_ms.saturating_sub(15_000),
                10,
            );
            let _ = data.add_file_reference(
                r"C:\Preview\icons-bundle.zip".to_owned(),
                now_ms.saturating_sub(30_000),
                10,
            );
            if let Ok(link_id) = data.add_clipboard_entry(
                opentaskbar_core::local_widget_data::ClipboardEntryContent::Text(
                    "https://github.com/alztrk/opentaskbar".to_owned(),
                ),
                Some("Browser".to_owned()),
                now_ms,
                10,
            ) {
                let _ = data.set_clipboard_entry_pinned(link_id, true);
            }
            let _ = data.add_clipboard_entry(
                opentaskbar_core::local_widget_data::ClipboardEntryContent::Text(
                    "#18181C".to_owned(),
                ),
                Some("Design Studio".to_owned()),
                now_ms.saturating_sub(25_000),
                10,
            );
            let _ = data.add_clipboard_entry(
                opentaskbar_core::local_widget_data::ClipboardEntryContent::Text(
                    "cargo xtask gate source".to_owned(),
                ),
                Some("Terminal".to_owned()),
                now_ms.saturating_sub(50_000),
                10,
            );
            let _ = data.add_clipboard_entry(
                opentaskbar_core::local_widget_data::ClipboardEntryContent::Text(
                    "Ship V8 flyout polish before release".to_owned(),
                ),
                Some("Notes".to_owned()),
                now_ms.saturating_sub(75_000),
                10,
            );
            let _ = data.add_clipboard_entry(
                opentaskbar_core::local_widget_data::ClipboardEntryContent::PngBase64(
                    PREVIEW_CLIPBOARD_PNG_B64.to_owned(),
                ),
                Some("Snipping Tool".to_owned()),
                now_ms.saturating_sub(90_000),
                10,
            );
            Ok(())
        });
    }

    // Weather
    if let Ok(mut weather) = runtime.weather.lock() {
        *weather = sample_weather_cache_at(settings, clock);
    }

    // Prayer
    if let Ok(mut prayer) = runtime.prayer.lock() {
        prayer.cache = Some(sample_prayer_cache_at(settings, clock));
    }

    // Media (uses the bundled deterministic preview artwork)
    if let Ok(mut media) = runtime.media_session.lock() {
        "Midnight Drive".clone_into(&mut media.title);
        "Neon Harbor".clone_into(&mut media.artist);
        media.playing = true;
        media.position_secs = 84;
        media.duration_secs = 222;
        media.position_secs_f64 = 84.0;
        media.duration_secs_f64 = 222.0;
        media.can_seek = true;
        media.timeline_status = TimelineStatus::Ready;
        media.cover_pixels = Some(sample_preview_artwork());
        media.artwork_revision = 1;
        media.fetched_at = Some(now);
    }

    // Keep Awake (in-memory session only: never calls SetThreadExecutionState)
    let awake_session = Arc::new(Mutex::new(awake::AwakeSession::default()));
    if let Ok(mut session) = awake_session.lock() {
        session.start(SAMPLE_AWAKE_MINUTES, now);
    }
    runtime.awake = awake::AwakeController::in_memory(awake_session);

    // Focus, Stopwatch, Countdown, Audio
    runtime.focus.with_mut(|focus| {
        focus.running = true;
        focus.remaining_secs = SAMPLE_FOCUS_REMAINING_SECS;
        focus.sessions_completed = 1;
    });
    runtime.focus_running = true;
    runtime.focus_remaining_secs = SAMPLE_FOCUS_REMAINING_SECS;
    runtime.focus_completed = 1;

    runtime.stopwatch_running = true;
    runtime.stopwatch_secs = SAMPLE_STOPWATCH_SECS;
    runtime.stopwatch_cs = SAMPLE_STOPWATCH_CS;
    runtime.stopwatch_laps = vec![
        (48, 20),
        (102, 40),
        (SAMPLE_STOPWATCH_SECS, SAMPLE_STOPWATCH_CS),
    ];

    runtime.countdown_running = true;
    runtime.countdown_total_secs = SAMPLE_COUNTDOWN_TOTAL_SECS;
    runtime.countdown_remaining_secs = SAMPLE_COUNTDOWN_REMAINING_SECS;

    runtime.audio_vol = 64;
    runtime.audio_muted = false;
    runtime.radio_loading = false;
    runtime.wifi_on = true;
    runtime.bluetooth_on = true;
    runtime.night_light_on = false;

    // Finance snapshots (deterministic, zero network/credential access; values match fill_quote_sample)
    let retrieved_unix = u64::try_from(clock.utc_unix_secs).unwrap_or(0);
    let retrieved_ms = retrieved_unix.saturating_mul(1_000);
    let currency_base = settings.currency_base();
    let currency_quote = settings.currency_quote();
    if let Ok(mut currency) = runtime.currency.lock() {
        let history_vals = [
            1.2010_f64, 1.2085, 1.2040, 1.2120, 1.2105, 1.2090, 1.2160, 1.2225, 1.2190, 1.2275,
            1.2250, 1.2345,
        ];
        currency.base.clone_from(&currency_base);
        currency.quote.clone_from(&currency_quote);
        currency.status = CurrencyStatus::Available;
        currency.loading = false;
        currency.snapshot = Some(CurrencyQuoteSnapshot {
            base: currency_base,
            quote: currency_quote,
            published_on: "2026-12-26".to_owned(),
            latest_reference_date: "2026-12-26".to_owned(),
            retrieved_at_unix_ms: retrieved_ms,
            rate: 1.2345,
            change_percent: Some(1.24),
            history: history_vals
                .iter()
                .enumerate()
                .map(|(idx, &value)| CurrencyRatePoint {
                    date: format!("2026-12-{:02}", 15 + idx),
                    value: Some(value),
                })
                .collect(),
            eur_to_quote: Some(1.3412),
            gbp_to_quote: Some(1.5680),
        });
    }
    let crypto_watchlist = settings.crypto_watchlist();
    let crypto_quote = settings.crypto_quote();
    let crypto_period_hours = settings.crypto_period_hours();
    if let Ok(mut crypto) = runtime.crypto.lock() {
        let assets = crypto_watchlist
            .iter()
            .enumerate()
            .map(|(idx, symbol)| {
                let (close, high, low, change_pct) = match symbol.as_str() {
                    "BTC" => (2_480.50_f64, 2_512.00_f64, 2_418.00_f64, 1.24_f64),
                    "ETH" => (1_620.25_f64, 1_648.00_f64, 1_592.50_f64, -0.85_f64),
                    _ => {
                        let base = 100.0 + (idx as f64) * 35.0;
                        (base, base * 1.02, base * 0.98, 0.42)
                    }
                };
                let step = (high - low) / 11.0;
                let history = (0..12).map(|i| low + step * f64::from(i)).collect();
                CryptoAssetSnapshot {
                    symbol: symbol.clone(),
                    pair: format!("{symbol}/{crypto_quote}"),
                    status: CryptoAssetStatus::Available,
                    close_price: Some(close),
                    high_price: Some(high),
                    low_price: Some(low),
                    change_percent: Some(change_pct),
                    day_change_percent: Some(change_pct),
                    history,
                    last_closed_at_unix: Some(retrieved_unix),
                }
            })
            .collect();
        crypto.watchlist.clone_from(&crypto_watchlist);
        crypto.quote.clone_from(&crypto_quote);
        crypto.period_hours = crypto_period_hours;
        crypto.status = CryptoStatus::Available;
        crypto.loading = false;
        crypto.snapshot = Some(CryptoMarketSnapshot {
            watchlist: crypto_watchlist,
            quote: crypto_quote,
            period_hours: crypto_period_hours,
            retrieved_at_unix_ms: retrieved_ms,
            assets,
        });
    }
    let stock_symbol = settings.stock_market_symbol();
    let stock_exchange = settings.stock_market_exchange();
    let stock_period = settings.stock_market_period();
    if let Ok(mut stock) = runtime.stock_market.lock() {
        let smart_mid = 138.60_f64;
        let previous_close = 136.90_f64;
        let change_pct = ((smart_mid - previous_close) / previous_close) * 100.0;
        let candle_closes = [
            136.90_f64, 137.15, 137.02, 137.45, 137.80, 137.60, 138.05, 138.20, 138.10, 138.45,
            138.30, 138.60,
        ];
        let candles = candle_closes
            .iter()
            .enumerate()
            .map(|(idx, &close)| {
                let open = if idx == 0 {
                    previous_close
                } else {
                    candle_closes[idx - 1]
                };
                StockCandle {
                    timestamp_unix: retrieved_unix.saturating_sub(((11 - idx) as u64) * 1_800),
                    open,
                    high: open.max(close) + 0.25,
                    low: open.min(close) - 0.20,
                    close,
                }
            })
            .collect();
        stock.symbol.clone_from(&stock_symbol);
        stock.exchange = stock_exchange;
        stock.period = stock_period;
        stock.status = StockMarketStatus::Available;
        stock.loading = false;
        stock.snapshot = Some(StockMarketSnapshot {
            symbol: stock_symbol.clone(),
            currency: Some("USD".to_owned()),
            smart_mid,
            list: vec![StockListQuote {
                symbol: stock_symbol,
                price: smart_mid,
                change_percent: Some(change_pct),
            }],
            smart_mid_change_percent: Some(change_pct),
            previous_close: Some(previous_close),
            smart_mid_updated_unix: retrieved_unix,
            last_trade: Some(smart_mid),
            last_trade_updated_unix: Some(retrieved_unix),
            candles,
            retrieved_at_unix: retrieved_unix,
        });
    }

    // Wireless battery
    if let Ok(mut bt) = runtime.bt_battery.lock() {
        bt.devices = vec![
            BluetoothBatteryDevice {
                id: "preview-mouse".to_owned(),
                name: loc::t("WirelessBatterySampleMouse").to_owned(),
                percent: 84,
                kind: BluetoothDeviceKind::Mouse,
                source_label: "HID++".to_owned(),
                charging: false,
                stale: false,
                connected: true,
                sampled_at: Some(now),
                secondary_level: None,
            },
            BluetoothBatteryDevice {
                id: "preview-bt".to_owned(),
                name: loc::t("WirelessBatterySampleEarbuds").to_owned(),
                percent: 76,
                kind: BluetoothDeviceKind::Headphones,
                source_label: "BLE GATT".to_owned(),
                charging: true,
                stale: false,
                connected: true,
                sampled_at: Some(now),
                secondary_level: None,
            },
            BluetoothBatteryDevice {
                id: "preview-keyboard".to_owned(),
                name: loc::t("WirelessBatterySampleKeyboard").to_owned(),
                percent: 16,
                kind: BluetoothDeviceKind::Keyboard,
                source_label: "BLE GATT".to_owned(),
                charging: false,
                stale: false,
                connected: true,
                sampled_at: Some(now),
                secondary_level: None,
            },
        ];
        bt.last_fetch = Some(now);
        bt.revision = 1;
    }

    // Twitch & Kick live streams
    if let Ok(mut twitch) = runtime.twitch.lock() {
        twitch.channels = vec![
            TwitchChannelStatus {
                login: "denizplays".to_owned(),
                display_name: "DenizPlays".to_owned(),
                is_live: true,
                title: "Gece Yayını".to_owned(),
                game_name: "Rust".to_owned(),
                viewers: 2_418,
                viewers_unknown: false,
                followers: Some(48_240),
                started_at_unix: Some(clock.utc_unix_secs - 5_050),
                avatar_url: None,
            },
            TwitchChannelStatus {
                login: "atolye".to_owned(),
                display_name: "Atölye".to_owned(),
                is_live: false,
                title: String::new(),
                game_name: String::new(),
                viewers: 0,
                viewers_unknown: false,
                followers: Some(12_100),
                started_at_unix: None,
                avatar_url: None,
            },
        ];
        twitch.last_fetch = Some(now);
    }
    if let Ok(mut kick) = runtime.kick.lock() {
        kick.channels = vec![KickChannelStatus {
            slug: "eceatolye".to_owned(),
            display_name: "EceAtölye".to_owned(),
            is_live: true,
            title: "Canlı Tasarım".to_owned(),
            category_name: "Just Chatting".to_owned(),
            viewers: 384,
            viewers_unknown: false,
            followers: Some(12_680),
            started_at_unix: Some(clock.utc_unix_secs - 2_640),
            avatar_url: None,
        }];
        kick.last_fetch = Some(now);
    }

    // Developer analytics (Plausible, DataFast, Dub)
    if let Ok(mut analytics) = runtime.analytics.lock() {
        let make_daily = |values: &[u64]| -> Vec<AnalyticsDailyPoint> {
            values
                .iter()
                .enumerate()
                .map(|(idx, &count)| AnalyticsDailyPoint {
                    date: format!("2026-12-{:02}", 20 + idx),
                    count,
                })
                .collect()
        };
        let (plausible_count, plausible_trend, _) =
            crate::analytics_sample_metrics("dev_plausible");
        analytics.providers.insert(
            "dev_plausible",
            AnalyticsSnapshot {
                primary_count: Some(plausible_count),
                secondary_count: Some(14_620),
                trend_pct: Some(plausible_trend),
                secondary_trend_pct: Some(11.2),
                daily: make_daily(&[980, 1_120, 1_040, 1_260, 1_180, 1_310, 1_350]),
                sources: vec![
                    ("GitHub".to_owned(), 3_420),
                    ("Direct".to_owned(), 2_890),
                    ("X".to_owned(), 1_120),
                ],
                last_fetched: Some(now),
                ..Default::default()
            },
        );
        let (datafast_count, datafast_trend, datafast_daily) =
            crate::analytics_sample_metrics("dev_datafast");
        analytics.providers.insert(
            "dev_datafast",
            AnalyticsSnapshot {
                primary_count: Some(datafast_count),
                secondary_count: Some(192),
                trend_pct: Some(datafast_trend),
                secondary_trend_pct: Some(18.5),
                daily: make_daily(datafast_daily),
                sources: vec![
                    ("Google".to_owned(), 1_840),
                    ("GitHub".to_owned(), 1_210),
                    ("Direct".to_owned(), 640),
                ],
                last_fetched: Some(now),
                ..Default::default()
            },
        );
        let (dub_count, dub_trend, dub_daily) = crate::analytics_sample_metrics("dev_dub");
        analytics.providers.insert(
            "dev_dub",
            AnalyticsSnapshot {
                primary_count: Some(dub_count),
                secondary_count: Some(84),
                trend_pct: Some(dub_trend),
                secondary_trend_pct: Some(4.0),
                daily: make_daily(dub_daily),
                sources: vec![
                    ("otb.dev/dl".to_owned(), 1_960),
                    ("otb.dev/docs".to_owned(), 1_120),
                    ("otb.dev/gh".to_owned(), 840),
                ],
                last_fetched: Some(now),
                ..Default::default()
            },
        );
    }

    // Social follower widgets (private per-runtime cache; zero network/auth access)
    if let Ok(mut social) = runtime.social.lock() {
        social.youtube.data = Some(telemetry::YouTubeStats {
            title: "OpenTaskbar Studio".to_owned(),
            subscriber_count: 48_200,
            view_count: 1_245_000,
            video_count: 87,
            hidden_subscriber_count: false,
            avatar_url: None,
        });
        let make_follower =
            |handle: &str, name: &str, followers: u64, following: u64, delta: i64| {
                telemetry::SocialFollowerStats {
                    handle: handle.to_owned(),
                    display_name: name.to_owned(),
                    followers,
                    following: Some(following),
                    delta_24h: Some(delta),
                    avatar_url: None,
                }
            };
        social.twitch.data = Some(make_follower("denizplays", "DenizPlays", 48_240, 128, 312));
        social.kick.data = Some(make_follower("eceatolye", "EceAtölye", 12_680, 94, 148));
        social.x.data = Some(make_follower("opentaskbar", "OpenTaskbar", 18_450, 210, 96));
        social.instagram.data = Some(make_follower(
            "opentaskbar",
            "OpenTaskbar",
            24_900,
            180,
            215,
        ));
    }

    // AI Usage providers (9 synthetic snapshots; zero credentials or network probes)
    if let Ok(mut ai) = runtime.ai_usage.lock() {
        let win = |label: &str, used: f32, reset: &str| telemetry::AiWindowData {
            label: label.to_owned(),
            used,
            reset_text: reset.to_owned(),
            reset_unix_ms: None,
        };
        let quota = |plan: &str, w1: telemetry::AiWindowData, w2: telemetry::AiWindowData| {
            telemetry::AiUsageSnapshot {
                has_cred: true,
                plan: Some(plan.to_owned()),
                windows: vec![w1, w2],
                last_fetch: Some(now),
                data_at: Some(now),
                ..Default::default()
            }
        };
        let balance = |text: &str, ratio: f32| telemetry::AiUsageSnapshot {
            has_cred: true,
            balance_text: Some(text.to_owned()),
            credit_ratio: Some(ratio),
            last_fetch: Some(now),
            data_at: Some(now),
            ..Default::default()
        };
        ai.providers.insert(
            "aiusage_claude".to_owned(),
            quota("Pro", win("5h", 0.34, "2h 14m"), win("7d", 0.58, "4d")),
        );
        ai.providers.insert(
            "aiusage_codex".to_owned(),
            quota("Plus", win("5h", 0.42, "1h 45m"), win("7d", 0.61, "3d")),
        );
        ai.providers.insert(
            "aiusage_opencode".to_owned(),
            quota("Go", win("5h", 0.28, "3h 08m"), win("7d", 0.46, "5d")),
        );
        ai.providers.insert(
            "aiusage_copilot".to_owned(),
            quota("Pro", win("30d", 0.37, "12d"), win("7d", 0.19, "4d")),
        );
        ai.providers
            .insert("aiusage_deepseek".to_owned(), balance("$12.40", 0.62));
        ai.providers
            .insert("aiusage_ollama".to_owned(), balance("$8.75", 0.44));
        ai.providers
            .insert("aiusage_kimi".to_owned(), balance("$6.20", 0.31));
        ai.providers
            .insert("aiusage_openrouter".to_owned(), balance("$19.80", 0.79));
        ai.providers.insert(
            "aiusage_cursor".to_owned(),
            quota("Pro", win("30d", 0.52, "11d"), win("7d", 0.24, "3d")),
        );
    }

    // Git Status, GitHub Repository, and Email (per-runtime synthetic caches; zero disk/auth)
    if let Ok(mut git) = runtime.git_status.lock() {
        git.state = telemetry::GitStatusState::Available;
        r"C:\Preview\opentaskbar".clone_into(&mut git.repo_path);
        git.snapshot = Some(telemetry::GitStatusSnapshot {
            repository_name: "opentaskbar".to_owned(),
            branch: Some("master".to_owned()),
            ahead: Some(2),
            behind: Some(0),
            changed_files: 4,
            last_commit: Some(telemetry::GitCommitSummary {
                short_sha: "57e40b5".to_owned(),
                subject: "Polish preview surface layout".to_owned(),
                committed_at_unix: retrieved_unix.saturating_sub(3_600),
            }),
            retrieved_at_unix: retrieved_unix,
        });
    }
    if let Ok(mut gh) = runtime.github_activity.lock() {
        gh.state = telemetry::GitHubActivityState::Available;
        gh.repositories = vec!["alztrk/opentaskbar".to_owned()];
        let gh_item = |number: u32, title: &str| telemetry::GitHubItemSummary {
            number,
            title: title.to_owned(),
            html_url: String::new(),
        };
        gh.snapshot = Some(telemetry::GitHubActivitySnapshot {
            repository: "alztrk/opentaskbar".to_owned(),
            account_login: "preview".to_owned(),
            open_pull_requests: 2,
            open_issues: 3,
            reviews_requested: 1,
            pull_requests: vec![
                gh_item(712, "Compact Quick Settings slider"),
                gh_item(715, "Adaptive 2-column preview grid"),
            ],
            issues: vec![
                gh_item(698, "Verify tr-TR flyout headers"),
                gh_item(701, "Tighten File Drop metadata"),
            ],
            reviews: vec![gh_item(710, "Audit contrast tokens")],
            latest_workflow: Some(telemetry::GitHubWorkflowSummary {
                title: "CI".to_owned(),
                status_key: "GitHubActivityWorkflowPassed",
            }),
            retrieved_at_unix: retrieved_unix,
        });
    }
    if let Ok(mut email) = runtime.email_activity.lock() {
        email.state = telemetry::EmailActivityState::Available;
        email.snapshot = Some(telemetry::EmailActivitySnapshot {
            accounts: Arc::from([
                telemetry::EmailAccountSnapshot {
                    address: "studio@example.invalid".to_owned(),
                    provider: telemetry::EmailProvider::Gmail,
                    unread_count: Some(3),
                    state: telemetry::EmailAccountState::Available,
                    stale: false,
                },
                telemetry::EmailAccountSnapshot {
                    address: "work@example.invalid".to_owned(),
                    provider: telemetry::EmailProvider::Outlook,
                    unread_count: Some(2),
                    state: telemetry::EmailAccountState::Available,
                    stale: false,
                },
            ]),
            retrieved_at_unix: retrieved_unix,
        });
    }

    // Developer widgets (per-runtime preview map; never mutates global FEEDS)
    let mut dev_map = std::collections::HashMap::new();
    for (id, data) in preview_developer_items() {
        if let Some(widget) = telemetry::DeveloperWidget::from_id(id) {
            dev_map.insert(widget, data);
        }
    }
    runtime.preview_dev_data = Some(dev_map);
}

fn preview_developer_items() -> Vec<(&'static str, telemetry::DeveloperData)> {
    use telemetry::DeveloperData as Data;

    let stars = vec![401, 419, 424, 451, 478, 500, 513];
    let make_gh_item = |number, title: &str| telemetry::GitHubItem {
        number,
        title: title.to_owned(),
        repo: "alztrk/opentaskbar".to_owned(),
        url: String::new(),
        updated_at: "2026-12-26T12:00:00Z".to_owned(),
    };
    let dev_cells: Vec<u8> = (0..140).map(|i| ((i * 5 + i / 7) % 5) as u8).collect();
    vec![
        (
            "dev_resend",
            Data::Resend {
                sent: 1_520,
                delivered: 1_488,
                statuses: [("delivered".to_owned(), 1_488), ("bounced".to_owned(), 32)].into(),
                domains: Some(3),
            },
        ),
        (
            "dev_supabase",
            Data::Supabase {
                name: "Preview Project".to_owned(),
                status: "ACTIVE_HEALTHY".to_owned(),
                project_ref: "preview".to_owned(),
                region: Some("eu-central-1".to_owned()),
                requests: Some(41_800),
            },
        ),
        (
            "dev_linear",
            Data::Linear {
                name: "Design".to_owned(),
                assigned: 4,
                started: 2,
                high_priority: 1,
                issues: serde_json::from_value(serde_json::json!([
                    {
                        "identifier": "UI-42",
                        "title": "Polish Quick Settings controls",
                        "priority": 2,
                        "state": { "name": "In Progress", "type": "started" }
                    },
                    {
                        "identifier": "UI-48",
                        "title": "Verify Dynamic Island scaling",
                        "priority": 3,
                        "state": { "name": "Todo", "type": "unstarted" }
                    }
                ]))
                .unwrap_or_default(),
            },
        ),
        (
            "dev_github_notifications",
            Data::GitHubNotifications {
                login: "preview".to_owned(),
                open_prs: 2,
                open_issues: 1,
                prs: vec![
                    make_gh_item(712, "Compact Quick Settings slider"),
                    make_gh_item(715, "Adaptive 2-column preview grid"),
                ],
                issues: vec![make_gh_item(698, "Verify tr-TR flyout headers")],
            },
        ),
        (
            "dev_github_activity",
            Data::GitHubActivity {
                login: "preview".to_owned(),
                today: 6,
                week: 34,
                month: 128,
                year: 1_240,
                streak: 14,
                dock_cells: [2; telemetry::HEATMAP_DOCK_DAYS],
                flyout_cells: dev_cells.clone(),
                flyout_total: 412,
                island_cells: dev_cells,
                island_start_day: 20_600,
            },
        ),
        (
            "dev_github_overview",
            Data::GitHubOverview {
                login: "preview".to_owned(),
                stars: 513,
                day_growth: 13,
                week_growth: 35,
                month_growth: 62,
                year_growth: 112,
                day_series: vec![500, 502, 504, 506, 508, 511, 513],
                week_series: vec![478, 483, 490, 495, 502, 507, 513],
                month_series: vec![451, 459, 470, 477, 490, 501, 513],
                year_series: stars,
                top_repos: vec![telemetry::StarredRepo {
                    name: "alztrk/opentaskbar".to_owned(),
                    url: String::new(),
                    stars: 513,
                    recent_growth: 13,
                }],
            },
        ),
        (
            "dev_leetcode",
            Data::LeetCode {
                username: "preview".to_owned(),
                solved: 230,
                easy: 90,
                medium: 100,
                hard: 40,
                streak: 18,
                active: 92,
                ranking: Some(8_210),
                dock_cells: [1; telemetry::HEATMAP_DOCK_DAYS],
                flyout_cells: (0..140).map(|i| ((i * 7 + i / 7) % 5) as u8).collect(),
            },
        ),
    ]
}

/// Builds deterministic, isolated preview flyouts for every remaining built-in
/// widget that exposes a real `FlyoutSpec` builder. Never reads host disk,
/// clipboard, git repositories, global `FEEDS`, email credentials, or network.
#[must_use]
pub fn preview_studio_extra_flyouts(
    runtime: &WidgetRuntime,
    settings: &DockSettings,
    is_dark: bool,
) -> Vec<(&'static str, String, opentaskbar_ui::flyout::FlyoutSpec)> {
    use opentaskbar_core::local_widget_data::{ClipboardEntryContent, LocalWidgetData};
    use telemetry::{
        DeveloperData as Data, EmailAccountSnapshot, EmailAccountState, EmailProvider,
    };

    let mut out = Vec::new();
    let clock = runtime
        .preview_clock
        .unwrap_or_else(PreviewClock::default_fixed);
    let now_ms = u64::try_from(clock.utc_unix_secs)
        .unwrap_or(0)
        .saturating_mul(1_000);

    // Finance flyouts (backed by private seeded runtime caches)
    out.push((
        "currency",
        loc::t(loc::Key::WidgetCurrency).to_owned(),
        WidgetRuntime::currency_spec_with_converter(
            &runtime.currency_widget_display("currency", settings),
            is_dark,
            "100",
        ),
    ));
    out.push((
        "crypto",
        loc::t(loc::Key::WidgetCrypto).to_owned(),
        WidgetRuntime::crypto_spec(
            &crate::crypto::crypto_display_for_symbol_from_shared(
                &runtime.crypto,
                None,
                settings,
                true,
            ),
            is_dark,
        ),
    ));
    out.push((
        "stockmarket",
        loc::t(loc::Key::WidgetStockMarket).to_owned(),
        WidgetRuntime::stock_market_spec(
            &runtime.stock_market_widget_display("stockmarket", settings, true),
            is_dark,
        ),
    ));

    // Keyboard layout flyout (pure synthetic layout list)
    out.push((
        "keyboard",
        loc::t(loc::Key::WidgetKeyboardLayout).to_owned(),
        runtime.keyboard_flyout_spec(
            &[
                (1, "TR".to_owned(), "Türkçe Q".to_owned()),
                (2, "EN".to_owned(), "English (US)".to_owned()),
            ],
            is_dark,
        ),
    ));

    // Local productivity widgets (strictly throwaway in-memory store; never touches disk/clipboard)
    let mut local_data = LocalWidgetData::default();
    let _ = local_data.add_note(
        "Design Review".to_owned(),
        "Check contrast, spacing, and DPI scaling.".to_owned(),
        now_ms,
    );
    let _ = local_data.add_note(
        "Release Notes".to_owned(),
        "Summarize verified layout and fixture fixes.".to_owned(),
        now_ms.saturating_sub(60_000),
    );
    let _ = local_data.add_task("Audit Quick Settings slider".to_owned(), now_ms);
    let _ = local_data.add_task(
        "Verify File Drop metadata rows".to_owned(),
        now_ms.saturating_sub(30_000),
    );
    let _ = local_data.add_task(
        "Review tr-TR flyout headers".to_owned(),
        now_ms.saturating_sub(60_000),
    );
    let _ = local_data.add_file_reference(r"C:\Preview\dashboard-ui.png".to_owned(), now_ms, 10);
    let _ = local_data.add_file_reference(
        r"C:\Preview\release-notes.pdf".to_owned(),
        now_ms.saturating_sub(15_000),
        10,
    );
    let _ = local_data.add_file_reference(
        r"C:\Preview\icons-bundle.zip".to_owned(),
        now_ms.saturating_sub(30_000),
        10,
    );
    if let Ok(link_id) = local_data.add_clipboard_entry(
        ClipboardEntryContent::Text("https://github.com/alztrk/opentaskbar".to_owned()),
        Some("Browser".to_owned()),
        now_ms,
        10,
    ) {
        let _ = local_data.set_clipboard_entry_pinned(link_id, true);
    }
    let _ = local_data.add_clipboard_entry(
        ClipboardEntryContent::Text("#18181C".to_owned()),
        Some("Design Studio".to_owned()),
        now_ms.saturating_sub(25_000),
        10,
    );
    let _ = local_data.add_clipboard_entry(
        ClipboardEntryContent::Text("cargo xtask gate source".to_owned()),
        Some("Terminal".to_owned()),
        now_ms.saturating_sub(50_000),
        10,
    );
    let _ = local_data.add_clipboard_entry(
        ClipboardEntryContent::Text("Ship V8 flyout polish before release".to_owned()),
        Some("Notes".to_owned()),
        now_ms.saturating_sub(75_000),
        10,
    );
    let _ = local_data.add_clipboard_entry(
        ClipboardEntryContent::PngBase64(PREVIEW_CLIPBOARD_PNG_B64.to_owned()),
        Some("Snipping Tool".to_owned()),
        now_ms.saturating_sub(90_000),
        10,
    );
    let mem_store = crate::local_widgets::LocalWidgetStore::in_memory(local_data);
    out.push((
        "quicknotes",
        loc::t(loc::Key::WidgetQuickNotes).to_owned(),
        crate::local_widgets::quick_notes_spec(
            &mem_store,
            &crate::local_widgets::QuickNotesView::default(),
            is_dark,
        ),
    ));
    out.push((
        "todo",
        loc::t(loc::Key::WidgetTodo).to_owned(),
        crate::local_widgets::todo_spec(
            &mem_store,
            &crate::local_widgets::TodoView::default(),
            is_dark,
        ),
    ));
    out.push((
        "filedrop",
        loc::t(loc::Key::WidgetFileDrop).to_owned(),
        crate::local_widgets::file_drop_spec_with_sizes(
            &mem_store,
            &crate::local_widgets::FileDropView::default(),
            &[
                ("dashboard-ui.png", "PNG · 2.4 MB"),
                ("release-notes.pdf", "PDF · 840 KB"),
                ("icons-bundle.zip", "ZIP · 18.6 MB"),
            ],
            is_dark,
        ),
    ));
    out.push((
        "clipboardhistory",
        loc::t(loc::Key::WidgetClipboard).to_owned(),
        crate::local_widgets::clipboard_history_spec(
            &mem_store,
            &crate::local_widgets::ClipboardHistoryView::default(),
            true,
            is_dark,
        ),
    ));

    let mut book = crate::sticky_notes::NoteBook::default();
    if let Ok(note_id) = book.add("Checklist") {
        let _ = book.set_item(note_id, 0, "Verify Dark & Light contrast");
    }
    out.push((
        "stickynotes",
        loc::t(loc::Key::WidgetStickyNotes).to_owned(),
        crate::sticky_notes::NotesPanel::default().spec(&book, is_dark),
    ));

    // Git Status, GitHub Repository, and Email (pure synthetic displays; zero disk/auth/network)
    let git_display = crate::GitStatusDisplay {
        repository_name: Some("opentaskbar".to_owned()),
        branch: Some("master".to_owned()),
        ahead: Some(2),
        behind: Some(0),
        changed_files: Some(4),
        last_commit_sha: Some("57e40b5".to_owned()),
        last_commit_subject: Some("Polish preview surface layout".to_owned()),
        state_key: "GitStatusAvailable",
        stale: false,
    };
    out.push((
        "gitstatus",
        loc::t(loc::Key::WidgetGitStatus).to_owned(),
        runtime.git_status_spec(&git_display, settings, is_dark),
    ));

    let gh_repo_display = crate::GitHubActivityDisplay {
        repository: Some("alztrk/opentaskbar".to_owned()),
        account_login: Some("preview".to_owned()),
        open_pull_requests: Some(2),
        open_issues: Some(3),
        reviews_requested: Some(1),
        pull_requests: vec![
            telemetry::GitHubItemSummary {
                number: 712,
                title: "Compact Quick Settings slider".to_owned(),
                html_url: String::new(),
            },
            telemetry::GitHubItemSummary {
                number: 715,
                title: "Adaptive 2-column preview grid".to_owned(),
                html_url: String::new(),
            },
        ],
        issues: vec![telemetry::GitHubItemSummary {
            number: 698,
            title: "Verify tr-TR flyout headers".to_owned(),
            html_url: String::new(),
        }],
        reviews: vec![telemetry::GitHubItemSummary {
            number: 710,
            title: "File Drop metadata badge".to_owned(),
            html_url: String::new(),
        }],
        latest_workflow: Some(telemetry::GitHubWorkflowSummary {
            title: "CI".to_owned(),
            status_key: "GitHubActivityWorkflowPassed",
        }),
        state_key: "GitHubActivityAvailable",
        stale: false,
    };
    out.push((
        "githubactivity",
        loc::t(loc::Key::WidgetGitHubActivity).to_owned(),
        runtime.github_activity_spec(&gh_repo_display, settings, is_dark),
    ));

    let email_display = crate::EmailActivityDisplay {
        total_unread: Some(5),
        accounts: Arc::from([
            EmailAccountSnapshot {
                address: "studio@example.invalid".to_owned(),
                provider: EmailProvider::Gmail,
                unread_count: Some(3),
                state: EmailAccountState::Available,
                stale: false,
            },
            EmailAccountSnapshot {
                address: "work@example.invalid".to_owned(),
                provider: EmailProvider::Outlook,
                unread_count: Some(2),
                state: EmailAccountState::Available,
                stale: false,
            },
        ]),
        state_key: "EmailActivityAvailable",
        stale: false,
    };
    out.push((
        "email",
        loc::t(loc::Key::WidgetEmail).to_owned(),
        runtime.email_activity_spec_with_expanded("email", &email_display, settings, is_dark, None),
    ));

    // Social follower flyouts (backed by private seeded runtime.social)
    out.push((
        "social_youtube",
        loc::t(loc::Key::WidgetSocialYouTube).to_owned(),
        runtime.youtube_panel(settings, true),
    ));
    for (id, platform, handle, key) in [
        (
            "social_twitch",
            telemetry::SocialFollowerPlatform::Twitch,
            "denizplays",
            loc::Key::WidgetSocialTwitch,
        ),
        (
            "social_kick",
            telemetry::SocialFollowerPlatform::Kick,
            "eceatolye",
            loc::Key::WidgetSocialKick,
        ),
        (
            "social_x",
            telemetry::SocialFollowerPlatform::X,
            "opentaskbar",
            loc::Key::WidgetSocialX,
        ),
        (
            "social_instagram",
            telemetry::SocialFollowerPlatform::Instagram,
            "opentaskbar",
            loc::Key::WidgetSocialInstagram,
        ),
    ] {
        out.push((
            id,
            loc::t(key).to_owned(),
            runtime.follower_panel(platform, handle, true),
        ));
    }

    // Developer flyouts (pure synthetic data; never reads global FEEDS or credentials)
    let dev_state = crate::developer::DeveloperFlyoutState::default();
    for (id, data) in preview_developer_items() {
        out.push((
            id,
            crate::widget_name(id),
            crate::developer::preview_flyout_spec(id, &data, dev_state, is_dark),
        ));
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_prayer_cache_builds_two_valid_days() {
        let settings = preview_studio_settings(&DockSettings::default());
        let cache = sample_prayer_cache(&settings);
        assert!(cache.is_valid());
        assert!(cache.days[0].is_valid());
        assert!(cache.days[1].is_valid());
        assert_eq!(cache.cc, "TR");
        assert_eq!(cache.city, "Ankara");

        let mut istanbul_settings = settings;
        "İstanbul".clone_into(&mut istanbul_settings.prayer_city);
        let mut runtime = WidgetRuntime::for_preview(&istanbul_settings);
        seed_preview_studio_runtime(&mut runtime, &istanbul_settings);
        assert!(
            runtime.prayer_cache(&istanbul_settings).is_some(),
            "prayer_cache fingerprint mismatch for İstanbul"
        );
        assert!(
            runtime.prayer_moment(&istanbul_settings).is_some(),
            "prayer_moment failed for İstanbul"
        );
    }

    #[test]
    fn seed_preview_studio_runtime_populates_atmosphere_and_live_widgets() {
        let settings = preview_studio_settings(&DockSettings::default());
        let mut runtime = WidgetRuntime::for_preview(&settings);
        seed_preview_studio_runtime(&mut runtime, &settings);

        assert_eq!(runtime.cpu_pct, 24);
        assert_eq!(runtime.ram_pct, 50);
        assert_eq!(runtime.gpu_pct, 37);
        assert!(
            runtime
                .weather
                .lock()
                .expect("weather")
                .temp_c_val
                .is_some()
        );
        assert!(runtime.prayer.lock().expect("prayer").cache.is_some());
        assert!(
            runtime
                .media_session
                .lock()
                .expect("media")
                .cover_pixels
                .is_some()
        );
        assert_ne!(
            runtime
                .awake
                .snapshot(&settings, runtime.now_instant())
                .mood,
            awake::CaffeineMood::Off
        );
        assert!(runtime.twitch.lock().expect("twitch").live_count() > 0);
        assert!(runtime.kick.lock().expect("kick").live_count() > 0);
        let analytics = runtime.analytics.lock().expect("analytics");
        assert!(analytics.providers.contains_key("dev_plausible"));
        assert!(analytics.providers.contains_key("dev_datafast"));
        assert!(analytics.providers.contains_key("dev_dub"));
        drop(analytics);
        assert_eq!(runtime.bt_battery.lock().expect("bt").devices.len(), 3);
        assert!(runtime.wifi_on);
        assert!(runtime.bluetooth_on);
        assert!(!runtime.night_light_on);

        let cur = runtime.currency_widget_display("currency", &settings);
        assert_eq!(cur.rate.as_deref(), Some("1.2345"));
        assert!(!cur.stale);
        assert_eq!(cur.status_key, "CurrencyAvailable");

        let cry = crate::crypto::crypto_display_from_shared(&runtime.crypto, &settings);
        assert!(!cry.stale);
        assert_eq!(cry.status_key, "CryptoAvailable");
        assert!(cry.price.is_some());
        let cry_guard = runtime.crypto.lock().expect("crypto");
        for asset in &cry_guard.snapshot.as_ref().expect("snapshot").assets {
            let close = asset.close_price.expect("close");
            assert!(asset.high_price.expect("high") >= close);
            assert!(asset.low_price.expect("low") <= close);
        }
        drop(cry_guard);

        let stk = runtime.stock_market_widget_display("stockmarket", &settings, true);
        assert!(!stk.stale);
        assert_eq!(stk.status_key, "CryptoAvailable");
        assert_eq!(stk.price.as_deref(), Some("$138.60"));
        assert!((stk.change_percent.expect("change") - 1.24178).abs() < 0.01);
        assert_eq!(stk.candles.len(), 12);
    }

    #[test]
    fn preview_studio_settings_strips_personal_user_fields() {
        let mut user = DockSettings::default();
        "SecretCity".clone_into(&mut user.weather_city);
        "ZZ".clone_into(&mut user.prayer_country);
        "SecretPrayerCity".clone_into(&mut user.prayer_city);
        user.prayer_method = Some(99);
        user.extra.insert(
            "ClipboardHistoryEnabled".to_owned(),
            serde_json::json!(true),
        );
        user.extra.insert(
            "GitStatusRepoPath".to_owned(),
            serde_json::json!("C:\\Users\\sentinel\\private-repo"),
        );
        user.extra.insert(
            "SocialTwitterUsername".to_owned(),
            serde_json::json!("sentinel_handle"),
        );
        user.extra.insert(
            "TwitchChannels".to_owned(),
            serde_json::json!(["sentinel_channel"]),
        );
        user.extra.insert(
            "AiLocalCredentialConsent".to_owned(),
            serde_json::json!(true),
        );
        "tr-TR".clone_into(&mut user.language);
        user.theme = opentaskbar_core::settings::AppTheme::Light;

        let isolated = preview_studio_settings(&user);
        assert_eq!(isolated.language, "tr-TR");
        assert_eq!(isolated.theme, opentaskbar_core::settings::AppTheme::Light);
        assert_eq!(isolated.weather_city, "Ankara");
        assert_eq!(isolated.prayer_country, "TR");
        assert_eq!(isolated.prayer_city, "Ankara");
        assert_eq!(isolated.prayer_method, Some(13));
        assert!(isolated.extra.contains_key("ClipboardHistoryEnabled"));
        assert!(!isolated.extra.contains_key("GitStatusRepoPath"));
        assert!(!isolated.extra.contains_key("SocialTwitterUsername"));
        assert_eq!(
            isolated.extra.get("TwitchChannels"),
            Some(&serde_json::json!(["denizplays", "atolye"]))
        );
        assert_eq!(
            isolated.extra.get("KickChannels"),
            Some(&serde_json::json!(["eceatolye"]))
        );
        assert!(!isolated.extra.contains_key("AiLocalCredentialConsent"));
    }

    #[test]
    fn preview_runtime_is_fail_closed_and_isolated_from_production() {
        let config = PreviewRenderConfig {
            is_dark: false,
            locale: "en-US".to_owned(),
            dpi_scale: 1.5,
            ..Default::default()
        };
        let settings = config.isolated_settings();
        let mut bare = WidgetRuntime::for_preview_with_clock(&settings, config.clock);

        assert!(bare.is_preview());
        assert_eq!(bare.mode, crate::RuntimeMode::Preview);
        assert!(bare.preview_clock.is_some());
        assert!(!Arc::ptr_eq(
            &bare.screen_time,
            &crate::screen_time::shared_screen_time()
        ));
        // Bare unseeded preview runtime stays strictly fail-closed.
        {
            let mut pm = bare.power_mode.lock().expect("power_mode");
            let snap = pm.ensure_snapshot();
            assert!(!snap.available);
            assert_eq!(snap.plans.len(), 0);
            let res = pm.set_power_mode(
                opentaskbar_platform::power_mode::PowerSource::PluggedIn,
                opentaskbar_platform::power_mode::PowerMode::BestPerformance,
            );
            drop(pm);
            assert!(res.is_err());
        }
        assert!(!bare.cached_ai_provider_detected("aiusage_claude"));
        assert_eq!(bare.cached_audio_detail(), (None, None));
        assert_eq!(bare.cached_keyboard_layouts().len(), 0);
        assert_eq!(bare.current_keyboard_code(), "–");
        assert!(!bare.battery_info().has_battery);
        assert_eq!(bare.brightness.snapshot().monitors.len(), 0);

        // Seeded runtime keeps every store pathless and ephemeral while populating fixtures.
        let (settings, mut runtime) = config.build_runtime();

        // Local widget store has no disk path and allows safe ephemeral in-memory edits.
        let initial_tasks = runtime
            .local_widget_store
            .lock()
            .expect("store")
            .data()
            .map_or(0, |d| d.tasks().len());
        {
            let mut store = runtime.local_widget_store.lock().expect("store");
            assert!(store.path().is_none());
            assert!(!store.needs_load());
            assert!(store.prepare_load().is_none());
            store
                .transact(|data| {
                    let _ = data.add_task(
                        "ephemeral preview task".to_owned(),
                        config.clock.utc_unix_secs_u64() * 1_000,
                    );
                    Ok(())
                })
                .expect("ephemeral in-memory edit must succeed");
            assert_eq!(
                store.data().map_or(0, |d| d.tasks().len()),
                initial_tasks + 1
            );
            drop(store);
        }
        for id in ["quicknotes", "todo", "filedrop", "clipboardhistory"] {
            runtime.ensure_local_store_for(id);
        }
        assert!(
            runtime
                .local_widget_store
                .lock()
                .expect("store")
                .data()
                .is_some_and(|d| !d.notes().is_empty()
                    && d.tasks().len() == initial_tasks + 1
                    && !d.file_drop_entries().is_empty()
                    && !d.clipboard_history_entries().is_empty())
        );

        // Reminders and sticky notes are backed by pathless in-memory JsonFile
        // instances that keep safe edits strictly ephemeral with zero disk I/O.
        let initial_notes = runtime.sticky_notes.loaded().map_or(0, |b| b.notes().len());
        let now_moment = crate::reminders::LocalMoment {
            date: (2026, 12, 26),
            minute: 15 * 60,
        };
        let due_moment = crate::reminders::LocalMoment {
            date: (2026, 12, 26),
            minute: 16 * 60,
        };
        let rem_res = runtime
            .reminders
            .add(due_moment, "sentinel reminder", now_moment)
            .expect("valid reminder");
        assert!(rem_res.is_ok());
        assert_eq!(runtime.reminders.book().on_day((2026, 12, 26)).count(), 1);
        assert!(runtime.sticky_notes.add("ephemeral note"));
        assert_eq!(
            runtime.sticky_notes.loaded().map_or(0, |b| b.notes().len()),
            initial_notes + 1
        );

        // Media session is private (never aliases process-wide shared_media_session).
        assert!(!Arc::ptr_eq(
            &runtime.media_session,
            &crate::model::shared_media_session()
        ));

        // Seeded power mode controller is ephemeral in-memory with 3 synthetic plans.
        {
            let mut pm = runtime.power_mode.lock().expect("power_mode");
            let snap = pm.ensure_snapshot();
            assert!(snap.available);
            assert_eq!(snap.plans.len(), 3);
            let res = pm.set_power_mode(
                opentaskbar_platform::power_mode::PowerSource::PluggedIn,
                opentaskbar_platform::power_mode::PowerMode::BestPerformance,
            );
            drop(pm);
            assert!(res.is_ok());
        }

        // Seeded preview fixtures populate Twitch, Kick, Net Speed, Display Brightness,
        // AI usage, developer feeds, Git, Email, Keyboard, and Screen Time without I/O.
        assert_eq!(runtime.brightness.snapshot().monitors.len(), 2);
        assert!(runtime.net.rx_bps.is_some() && runtime.net.tx_bps.is_some());
        assert!(!runtime.net_down_history.is_empty() && !runtime.net_up_history.is_empty());
        assert_eq!(runtime.twitch_flyout_with_logins(&settings).1.len(), 2);
        assert_eq!(runtime.kick_flyout_with_logins(&settings, true).1.len(), 1);
        assert_eq!(runtime.cached_keyboard_layouts().len(), 2);
        assert_eq!(runtime.current_keyboard_code(), "TR");
        assert!(runtime.screen_time.lock().expect("st").is_some());
        assert!(
            runtime
                .preview_dev_data
                .as_ref()
                .is_some_and(|m| m.len() == 7)
        );
        assert_eq!(runtime.ai_usage.lock().expect("ai").providers.len(), 9);
        assert!(!runtime.battery_info().has_battery);

        // Fail-closed action allowlists: OS/network/process/flyout actions denied,
        // while safe in-memory audio/timer/awake edits work locally.
        assert!(!runtime.handle_island_detail_action("weather", "refresh", &settings));
        assert!(!runtime.handle_island_detail_action("stats", "taskmgr", &settings));
        assert!(!runtime.handle_island_detail_action("audio", "sound_settings", &settings));
        assert!(!runtime.handle_middle_click("screenshot", &settings));
        let prev_muted = runtime.audio_muted;
        assert!(runtime.handle_island_detail_action("audio", "mute", &settings));
        assert_eq!(runtime.audio_muted, !prev_muted);
        assert!(runtime.handle_middle_click("audio", &settings));
        assert_eq!(runtime.audio_muted, prev_muted);
        assert_eq!(runtime.adjust_volume_wheel(120, 5), 69);
        assert_eq!(runtime.audio_vol, 69);

        // `tick` is a no-op and `open_widget_flyout_on_edge` fails closed in preview.
        let mut settings_mut = settings.clone();
        runtime.tick(&settings);
        assert!(!runtime.open_widget_flyout_on_edge(
            "weather",
            0,
            true,
            0,
            0,
            opentaskbar_ui::flyout::FlyoutEdge::Bottom,
            &mut settings_mut,
        ));

        // Analytics island detail uses seeded state without DPAPI probes.
        let analytics_meta = telemetry::analytics_provider_meta("dev_plausible").expect("meta");
        let analytics_detail = runtime.build_analytics_island_detail(analytics_meta, &settings);
        assert_ne!(analytics_detail.headline, "–");

        // Stats flyout uses synthetic RAM/core values (never host RAM/parallelism).
        let stats_spec = runtime.build_stats_spec(&settings, true);
        let stats_dbg = format!("{stats_spec:?}");
        assert!(stats_dbg.contains('8') && stats_dbg.contains("16"));

        // Live probes are bypassed in preview mode.
        assert!(!runtime.cached_ai_provider_detected("aiusage_claude"));
        assert_eq!(runtime.cached_audio_detail(), (None, None));
        assert!(!runtime.battery_info().has_battery);

        // Audio mixer flyout uses in-memory volume (69 after wheel step above).
        let audio_spec = runtime.build_audio_mixer_spec(config.is_dark);
        assert!(format!("{audio_spec:?}").contains("69"));

        // Clock, period progress, and prayer are deterministic across runs for the fixed clock.
        let (_, mut runtime_b) = config.build_runtime();
        assert_eq!(
            runtime.local_clock_info().time_hm,
            runtime_b.local_clock_info().time_hm
        );
        for pid in [
            "clock",
            "dayprogress",
            "weekprogress",
            "monthprogress",
            "yearprogress",
        ] {
            assert_eq!(
                runtime.island_detail_spec(pid, &settings).headline,
                runtime_b.island_detail_spec(pid, &settings).headline,
                "non-deterministic headline for {pid}"
            );
        }
        assert_eq!(
            runtime.prayer_moment(&settings),
            runtime_b.prayer_moment(&settings)
        );
    }

    #[test]
    fn sentinel_files_on_disk_stay_untouched_during_preview_edits() -> std::io::Result<()> {
        use sha2::{Digest, Sha256};

        let dir = std::env::temp_dir().join(format!(
            "opentaskbar-preview-sentinel-{}",
            std::process::id()
        ));
        if dir.exists() {
            std::fs::remove_dir_all(&dir)?;
        }
        std::fs::create_dir_all(&dir)?;

        let sentinels = [
            ("settings.json", r#"{"WeatherCity":"SENTINEL_CITY"}"#),
            (
                "widget-data.json",
                r#"{"notes":[{"id":1,"title":"SENTINEL_NOTE","body":"SECRET","updated_at_unix_ms":1}],"tasks":[],"file_drop_entries":[],"clipboard_history_entries":[]}"#,
            ),
            (
                "reminders.json",
                r#"{"items":[{"id":1,"text":"SENTINEL_REMINDER"}]}"#,
            ),
            (
                "sticky-notes.json",
                r#"{"notes":[{"id":1,"title":"SENTINEL_STICKY","items":[]}]}"#,
            ),
            ("power-mode-settings.json", r#"{"pins":[],"uses":{}}"#),
        ];
        let hash_file = |path: &std::path::Path| -> std::io::Result<Vec<u8>> {
            let bytes = std::fs::read(path)?;
            Ok(Sha256::digest(bytes).to_vec())
        };
        let mut before = Vec::with_capacity(sentinels.len());
        for (name, body) in sentinels {
            let path = dir.join(name);
            std::fs::write(&path, body)?;
            before.push((path.clone(), hash_file(&path)?));
        }

        let mut runtime = WidgetRuntime::for_preview(&DockSettings::default());
        let settings = preview_studio_settings(&DockSettings::default());
        seed_preview_studio_runtime(&mut runtime, &settings);

        // Perform safe ephemeral edits and attempt denied OS/persistence actions.
        for id in ["quicknotes", "todo", "filedrop", "clipboardhistory"] {
            runtime.ensure_local_store_for(id);
        }
        if let Ok(mut store) = runtime.local_widget_store.lock() {
            store.transact(|data| {
                let _ = data.add_task("ephemeral".to_owned(), 1_798_284_900_000);
                data.clear_file_references();
                Ok(())
            })?;
        }
        let now_moment = crate::reminders::LocalMoment {
            date: (2026, 12, 26),
            minute: 15 * 60,
        };
        let due_moment = crate::reminders::LocalMoment {
            date: (2026, 12, 26),
            minute: 16 * 60,
        };
        let rem = runtime
            .reminders
            .add(due_moment, "ephemeral", now_moment)
            .map_err(|err| std::io::Error::other(format!("{err:?}")))?;
        rem?;
        assert!(runtime.sticky_notes.add("ephemeral"));
        assert!(runtime.handle_island_detail_action("todo", "toggle:1", &settings));
        assert!(runtime.handle_island_detail_action("filedrop", "clear", &settings));
        assert!(runtime.handle_island_detail_action("audio", "mute", &settings));
        assert!(!runtime.handle_island_detail_action("stats", "taskmgr", &settings));
        assert!(!runtime.handle_middle_click("screenshot", &settings));

        for (path, expected_hash) in &before {
            assert_eq!(
                &hash_file(path)?,
                expected_hash,
                "sentinel file mutated: {}",
                path.display()
            );
        }
        assert_eq!(
            std::fs::read_dir(&dir)?.count(),
            sentinels.len(),
            "unexpected file created or deleted inside sentinel dir"
        );
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }

    #[test]
    fn production_runtime_preserves_production_mode_and_disk_backing() {
        let settings = DockSettings::default();
        let prod = WidgetRuntime::with_settings(&settings);
        assert!(!prod.is_preview());
        assert_eq!(prod.mode, crate::RuntimeMode::Production);
        assert!(prod.preview_clock.is_none());
        assert!(
            prod.local_widget_store
                .lock()
                .expect("store")
                .path()
                .is_some()
        );
    }
}
