//! Dynamic Island cards and compact pills for the System & Controls widgets:
//! wireless battery, storage, system stats, network speed, audio, quick settings,
//! focus, stopwatch, countdown and day progress.
//!
//! The laptop `battery` widget keeps its dedicated island component and is not
//! handled here.

use opentaskbar_core::settings::PeriodProgressChipMode;

use crate::*;

/// Segoe Fluent glyphs shared by the expanded cards and the compact pills.
pub mod glyph {
    pub const STORAGE: &str = "\u{EDA2}";
    pub const SPEAKER: &str = "\u{E995}";
    pub const SPEAKER_LOW: &str = "\u{E993}";
    pub const SPEAKER_MUTED: &str = "\u{E74F}";
    pub const WIFI: &str = "\u{E701}";
    pub const BLUETOOTH: &str = "\u{E702}";
    pub const NIGHT_LIGHT: &str = "\u{E793}";
    pub const DO_NOT_DISTURB: &str = "\u{E708}";
    pub const BRIGHTNESS: &str = "\u{E706}";
    pub const OPACITY: &str = "\u{E790}";
    pub const FOCUS: &str = "\u{E7C8}";
    pub const STOPWATCH: &str = "\u{E916}";
    pub const COUNTDOWN: &str = "\u{E823}";
    pub const CHEVRON_DOWN: &str = "\u{E70D}";
    pub const CHEVRON_RIGHT: &str = "\u{E76C}";
}

/// Lowest Dynamic Island opacity the island opacity sliders can set.
pub const MIN_ISLAND_OPACITY: f64 = 0.2;

/// Draggable value bars of the System & Controls island surfaces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemSlider {
    Volume,
    Brightness,
    Opacity,
}

/// One device row of the wireless battery card and pill.
#[derive(Clone, Debug, PartialEq)]
pub struct WirelessRow {
    pub glyph: &'static str,
    pub name: String,
    pub percent: u32,
    pub charging: bool,
    pub state: opentaskbar_ui::chip_spec::WirelessChipState,
    pub appearance: opentaskbar_core::settings::WirelessBatteryAppearance,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DriveRow {
    pub label: String,
    pub capacity: String,
    pub used_ratio: f32,
}

/// A CPU or GPU tile: usage, optional temperature pill and its usage history (`0..=1`).
#[derive(Clone, Debug, PartialEq)]
pub struct StatsMetric {
    pub label: String,
    pub value: String,
    pub temperature: Option<String>,
    pub history: Vec<f32>,
}

#[derive(Clone, PartialEq)]
pub struct ProcessRow {
    pub name: String,
    pub icon: Option<FlyoutIcon>,
    pub value: String,
}

// Render cache keys use `Debug`; icon pixels are summarized, not dumped.
impl std::fmt::Debug for ProcessRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProcessRow")
            .field("name", &self.name)
            .field("icon", &self.icon.as_ref().map(|i| (i.width, i.height)))
            .field("value", &self.value)
            .finish()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ProcessList {
    Ready(Vec<ProcessRow>),
    Status(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct StatsCard {
    pub metrics: Vec<StatsMetric>,
    pub app_label: String,
    pub cpu_label: String,
    pub processes: ProcessList,
}

/// Download/upload readings sharing one unit, plus their histories on one scale.
#[derive(Clone, Debug, PartialEq)]
pub struct NetCard {
    pub down_label: String,
    pub up_label: String,
    pub down: String,
    pub up: String,
    pub unit: String,
    pub down_history: Vec<f32>,
    pub up_history: Vec<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AudioCard {
    pub device_label: String,
    pub device: String,
    pub volume_label: String,
    pub volume: u32,
    pub muted: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct QuickTile {
    pub glyph: &'static str,
    pub label: &'static str,
    pub on: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct QuickCard {
    pub wifi: QuickTile,
    pub bluetooth: QuickTile,
    pub night_light: QuickTile,
    pub do_not_disturb: QuickTile,
    pub brightness_label: &'static str,
    /// `None` when no monitor accepts brightness changes.
    pub brightness: Option<u8>,
    pub opacity_label: &'static str,
    pub opacity: u8,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SystemCard {
    Wireless {
        devices: Vec<WirelessRow>,
        empty: String,
    },
    Storage {
        drives: Vec<DriveRow>,
        empty: String,
    },
    Stats(StatsCard),
    Net(NetCard),
    Audio(AudioCard),
    Quick(QuickCard),
    Timer {
        clock: String,
        /// Status, progress and presets; only the countdown has them.
        countdown: Option<CountdownCard>,
    },
    Day {
        percent: String,
        hours: f32,
        /// Number of timeline segments (24 hours, 7 days, days in month, or 12 months).
        segments: u32,
        /// Start label beneath the timeline (e.g. `"00:00"` or `"1/7"`).
        start_label: String,
        /// End label beneath the timeline (e.g. `"24:00"` or `"7/7"`).
        end_label: String,
        /// Remaining time shown beside the title.
        remaining: String,
        /// Secondary progress metrics as `(value, label)`.
        metrics: [(String, String); 2],
    },
}

/// Countdown durations offered on the card, in minutes (the flyout's set).
pub const COUNTDOWN_PRESETS: [u32; 4] = [5, 10, 15, 30];

#[derive(Clone, Debug, PartialEq)]
pub struct CountdownCard {
    pub running: bool,
    pub status: String,
    /// The configured duration.
    pub total: String,
    /// Share of the duration still left.
    pub ratio: f32,
    /// Index into [`COUNTDOWN_PRESETS`] of the configured duration.
    pub selected: Option<usize>,
}

impl SystemCard {
    /// Expanded island height that fits the card's content.
    pub fn expanded_height(&self) -> f32 {
        match self {
            Self::Wireless { devices, .. } => 104.0 + 30.0 * devices.len().clamp(1, 4) as f32,
            Self::Storage { drives, .. } => 104.0 + 40.0 * drives.len().clamp(1, 4) as f32,
            Self::Stats(card) => {
                let rows = match &card.processes {
                    ProcessList::Ready(rows) => rows.len().max(1),
                    ProcessList::Status(_) => 1,
                };
                let extra_metric_rows = card.metrics.len().div_ceil(2).saturating_sub(1);
                232.0 + 112.0 * extra_metric_rows as f32 + 26.0 * rows as f32
            }
            Self::Net(_) => 200.0,
            Self::Audio(_) => 214.0,
            Self::Quick(card) => {
                if card.brightness.is_some() {
                    330.0
                } else {
                    262.0
                }
            }
            Self::Timer { .. } => 192.0,
            Self::Day { .. } => 196.0,
        }
    }
}

/// Compact capsule content of the System & Controls widgets.
#[derive(Clone, Debug, PartialEq)]
pub enum SystemPill {
    Wireless(Option<WirelessRow>),
    Storage {
        label: String,
        capacity: String,
        used_ratio: f32,
    },
    Stats {
        cpu_label: String,
        cpu: String,
        history: Vec<f32>,
        memory: Option<(String, String)>,
        gpu: Option<(String, String)>,
        temperature: Option<String>,
    },
    Net {
        down: String,
        up: String,
        unit: String,
        history: Vec<f32>,
    },
    Audio {
        volume: u32,
        muted: bool,
    },
    Quick {
        wifi: bool,
        bluetooth: bool,
        night_light: bool,
        opacity: u8,
    },
    Timer {
        glyph: &'static str,
        text: String,
        focus: bool,
    },
    Day {
        label: String,
        percent: String,
        ratio: f32,
        mode: PeriodProgressChipMode,
    },
}

/// Canonical widget ids with a System & Controls island card.
pub fn is_system_widget(canonical_id: &str) -> bool {
    matches!(
        canonical_id,
        "bluetoothbattery"
            | "storage"
            | "stats"
            | "netspeed"
            | "audio"
            | "quicksettings"
            | "focus"
            | "stopwatch"
            | "countdown"
            | "dayprogress"
            | "weekprogress"
            | "monthprogress"
            | "yearprogress"
    )
}

/// Speaker glyph for a volume level.
pub fn speaker_glyph(volume: u32, muted: bool) -> &'static str {
    if muted || volume == 0 {
        glyph::SPEAKER_MUTED
    } else if volume < 50 {
        glyph::SPEAKER_LOW
    } else {
        glyph::SPEAKER
    }
}

/// Formats two rates sharing one unit label: `(down, up, unit)`. The island
/// shows a single unit next to both readings, so both are scaled by the larger
/// one. `unit` and `decimals` come from the user's net-speed settings and mirror
/// the dock chip's tiers in `telemetry::format_speed_with`, so the island card
/// and pill no longer disagree with the chip about bytes vs bits or decimals.
pub fn speed_pair(
    down_bps: u64,
    up_bps: u64,
    unit: opentaskbar_core::settings::NetSpeedUnit,
    decimals: bool,
) -> (String, String, &'static str) {
    let bits = unit.resolved() == opentaskbar_core::settings::NetSpeedUnit::Bits;
    let scaled = |bps: u64| if bits { bps.saturating_mul(8) } else { bps };
    let peak = scaled(down_bps).max(scaled(up_bps));
    // Pick the shared unit from the larger reading, matching the dock tiers.
    let (divisor, unit_label, top) = if bits {
        if peak >= 1_000_000 {
            (1_000_000.0, "Mbps", true)
        } else if peak >= 1_000 {
            (1_000.0, "Kbps", false)
        } else {
            (1.0, "bps", false)
        }
    } else if peak >= 1_048_576 {
        (1_048_576.0, "MB/s", true)
    } else if peak >= 1024 {
        (1024.0, "KB/s", false)
    } else {
        (1.0, "B/s", false)
    };
    let text = |bps: u64| {
        let value = scaled(bps) as f64 / divisor;
        if top {
            if decimals {
                format!("{value:.1}")
            } else {
                format!("{}", value.round() as u64)
            }
        } else {
            format!("{}", value as u64)
        }
    };
    (text(down_bps), text(up_bps), unit_label)
}

/// Maps a percentage onto the island opacity range and back.
pub fn opacity_from_percent(percent: u8) -> f64 {
    (f64::from(percent.min(100)) / 100.0).clamp(MIN_ISLAND_OPACITY, 1.0)
}

pub fn opacity_percent(opacity: f64) -> u8 {
    if opacity.is_finite() {
        (opacity.clamp(MIN_ISLAND_OPACITY, 1.0) * 100.0).round() as u8
    } else {
        100
    }
}

/// Elapsed hours of the local day (`0..24`) for the day progress timeline.
fn day_hours(ratio: f32) -> f32 {
    (ratio.clamp(0.0, 1.0) * 24.0).clamp(0.0, 24.0)
}

fn history(values: &[f32]) -> Vec<f32> {
    values
        .iter()
        .map(|value| {
            if value.is_finite() {
                value.clamp(0.0, 1.0)
            } else {
                0.0
            }
        })
        .collect()
}

fn net_histories(down: &VecDeque<u64>, up: &VecDeque<u64>) -> (Vec<f32>, Vec<f32>) {
    let peak = down
        .iter()
        .chain(up)
        .copied()
        .max()
        .unwrap_or(0)
        .max(64 * 1024) as f32;
    let scale = |values: &VecDeque<u64>| {
        values
            .iter()
            .map(|&v| (v as f32 / peak).clamp(0.0, 1.0))
            .collect()
    };
    (scale(down), scale(up))
}

impl WidgetRuntime {
    fn wireless_rows(&self, settings: &DockSettings) -> Vec<WirelessRow> {
        let appearance = settings.wireless_battery_appearance.resolved();
        self.bluetooth_chip_devices(settings)
            .into_iter()
            .take(4)
            .map(|d| WirelessRow {
                glyph: d.kind.fluent_glyph(),
                name: d.name,
                percent: d.percent.min(100),
                charging: d.state == opentaskbar_ui::chip_spec::WirelessChipState::Charging,
                state: d.state,
                appearance,
            })
            .collect()
    }

    fn stats_metrics(&self, settings: &DockSettings) -> Vec<StatsMetric> {
        // Mirror the dock chip: a meter appears only when its bit in
        // `stats_meters` is set, so a disabled CPU meter no longer forces a
        // CPU tile into the island card and pill.
        let mut metrics = Vec::new();
        if settings.stats_meters & 1 != 0 {
            metrics.push(StatsMetric {
                label: loc::t(loc::Key::StatsCpuShort).to_owned(),
                value: format_percent(self.cpu_pct),
                temperature: None,
                history: self.stats.cpu_history.with_samples(history),
            });
        }
        if settings.stats_meters & 2 != 0 {
            metrics.push(StatsMetric {
                label: loc::t(loc::Key::StatsRamShort).to_owned(),
                value: format_percent(self.ram_pct),
                temperature: None,
                history: self.stats.ram_history.with_samples(history),
            });
        }
        if settings.stats_meters & (16 | 32) != 0
            && gpu_metrics_visible(self.gpu_samples, self.gpu_misses)
        {
            metrics.push(StatsMetric {
                label: loc::t(loc::Key::StatsGpuShort).to_owned(),
                value: format_percent(self.gpu_pct),
                temperature: self
                    .gpu_temp_c
                    .filter(|_| settings.stats_meters & 32 != 0)
                    .map(|c| {
                        telemetry::format_temperature(
                            f64::from(c),
                            settings.effective_stats_temperature_unit(),
                        )
                    }),
                history: self.stats.gpu_history.with_samples(history),
            });
        }
        metrics
    }

    fn stats_processes(&self) -> ProcessList {
        let rows = self.stats_top_cpu.lock().map(|rows| {
            rows.iter()
                .take(3)
                .map(|(name, icon, percent)| ProcessRow {
                    name: name.clone(),
                    icon: icon.clone(),
                    value: format_percent(percent.round().clamp(0.0, 100.0) as u32),
                })
                .collect::<Vec<_>>()
        });
        match rows {
            Ok(rows) if !rows.is_empty() => ProcessList::Ready(rows),
            Ok(_) => ProcessList::Status(loc::t(loc::Key::StatsSamplingProcesses).to_owned()),
            Err(_) => ProcessList::Status(loc::t(loc::Key::SystemDataUnavailable).to_owned()),
        }
    }

    fn quick_card(&self, settings: &DockSettings) -> QuickCard {
        let [
            wifi_label,
            bt_label,
            night_label,
            dnd_label,
            brightness_label,
            opacity_label,
        ] = loc::t([
            loc::Key::WiFi,
            loc::Key::Bluetooth,
            loc::Key::NightLight,
            loc::Key::IslandDoNotDisturb,
            loc::Key::QuickBrightness,
            loc::Key::SurfaceOpacityLabel,
        ]);
        let snap = self.brightness.snapshot();
        QuickCard {
            wifi: QuickTile {
                glyph: glyph::WIFI,
                label: wifi_label,
                on: self.wifi_on && !self.radio_loading,
            },
            bluetooth: QuickTile {
                glyph: glyph::BLUETOOTH,
                label: bt_label,
                on: self.bluetooth_on && !self.radio_loading,
            },
            night_light: QuickTile {
                glyph: glyph::NIGHT_LIGHT,
                label: night_label,
                on: self.night_light_on,
            },
            do_not_disturb: QuickTile {
                glyph: glyph::DO_NOT_DISTURB,
                label: dnd_label,
                on: false,
            },
            brightness_label,
            brightness: Self::brightness_primary_percent(&snap),
            opacity_label,
            opacity: opacity_percent(settings.dynamic_island_opacity),
        }
    }

    fn timer_actions(&self, id: &str) -> Vec<IslandDetailAction> {
        let act = Self::island_detail_action;
        let (running, start_key, pause_key, reset_key) = match id {
            "focus" => (
                self.focus.snapshot().running,
                "FocusStart",
                "FocusPause",
                "FocusReset",
            ),
            "stopwatch" => (
                self.stopwatch_running,
                "TimedWidgetStart",
                "TimedWidgetPause",
                "Reset",
            ),
            _ => (
                self.countdown_running,
                "TimedWidgetStart",
                "TimedWidgetPause",
                "Reset",
            ),
        };
        vec![
            act(
                "toggle",
                loc::t(if running { pause_key } else { start_key }),
                true,
            ),
            act("reset", loc::t(reset_key), false),
        ]
    }

    fn countdown_card(&self) -> CountdownCard {
        let total = self.countdown_total_secs;
        let running = self.countdown_running;
        CountdownCard {
            running,
            status: loc::t(if running {
                "WidgetDetailRunning"
            } else {
                "WidgetDetailPaused"
            })
            .to_owned(),
            total: format_mm_secs(total),
            ratio: (self.countdown_remaining_secs as f32 / total.max(1) as f32).clamp(0.0, 1.0),
            selected: COUNTDOWN_PRESETS
                .iter()
                .position(|&minutes| u64::from(minutes) * 60 == total),
        }
    }

    /// Expanded island card and its actions (in button order) for a System &
    /// Controls widget, or `None` for every other widget.
    pub fn island_system_detail(
        &mut self,
        widget_id: &str,
        settings: &DockSettings,
    ) -> Option<(IslandDetailSpec, SystemCard)> {
        let id = canonical_widget_id(widget_id);
        if !is_system_widget(id) {
            return None;
        }
        fn act(
            id: &str,
            label: impl Into<std::borrow::Cow<'static, str>>,
            primary: bool,
        ) -> IslandDetailAction {
            WidgetRuntime::island_detail_action(id, label, primary)
        }
        let (card, actions) = match id {
            "bluetoothbattery" => (
                SystemCard::Wireless {
                    devices: self.wireless_rows(settings),
                    empty: loc::t(loc::Key::WirelessBatteryNoDevices).to_owned(),
                },
                Vec::new(),
            ),
            "storage" => (
                SystemCard::Storage {
                    drives: self
                        .poll_snapshot()
                        .fixed_drives()
                        .iter()
                        .take(4)
                        .map(|d| DriveRow {
                            label: format!("{}:", d.letter),
                            capacity: d.format_capacity_pair(),
                            used_ratio: ((d.total_gb - d.free_gb).max(0.0) / d.total_gb.max(1.0))
                                .clamp(0.0, 1.0) as f32,
                        })
                        .collect(),
                    empty: loc::t(loc::Key::StorageNoFixedDrives).to_owned(),
                },
                Vec::new(),
            ),
            "stats" => {
                self.stats_island_seen = Some(Instant::now());
                (
                    SystemCard::Stats(StatsCard {
                        metrics: self.stats_metrics(settings),
                        app_label: loc::t(loc::Key::Application).to_owned(),
                        cpu_label: loc::t(loc::Key::StatsCpuShort).to_owned(),
                        processes: self.stats_processes(),
                    }),
                    Vec::new(),
                )
            }
            "netspeed" => {
                let (down, up, unit) = match (self.net.rx_bps, self.net.tx_bps) {
                    (Some(rx), Some(tx)) => {
                        let (down, up, unit) = speed_pair(
                            rx,
                            tx,
                            settings.net_speed_unit,
                            settings.net_speed_show_decimals,
                        );
                        (down, up, unit.to_owned())
                    }
                    _ => ("–".to_owned(), "–".to_owned(), String::new()),
                };
                let (down_history, up_history) =
                    net_histories(&self.net_down_history, &self.net_up_history);
                (
                    SystemCard::Net(NetCard {
                        down_label: loc::t(loc::Key::NetworkDownload).to_owned(),
                        up_label: loc::t(loc::Key::NetworkUpload).to_owned(),
                        down,
                        up,
                        unit,
                        down_history,
                        up_history,
                    }),
                    Vec::new(),
                )
            }
            "audio" => {
                let (out_name, _) = self.cached_audio_detail();
                (
                    SystemCard::Audio(AudioCard {
                        device_label: loc::t(loc::Key::AudioOutputDevices).to_owned(),
                        device: out_name.unwrap_or_else(|| loc::t(loc::Key::Speakers).to_owned()),
                        volume_label: loc::t(loc::Key::Volume).to_owned(),
                        volume: self.audio_vol.min(100),
                        muted: self.audio_muted,
                    }),
                    vec![act(
                        "output_device",
                        loc::t(loc::Key::AudioOutputDevices),
                        false,
                    )],
                )
            }
            "quicksettings" => {
                let card = self.quick_card(settings);
                let actions = vec![
                    act("wifi", card.wifi.label, card.wifi.on),
                    act("wifi_more", loc::t(loc::Key::WiFi), false),
                    act("bluetooth", card.bluetooth.label, card.bluetooth.on),
                    act("bluetooth_more", loc::t(loc::Key::Bluetooth), false),
                    act("nightlight", card.night_light.label, card.night_light.on),
                    act("dnd", card.do_not_disturb.label, false),
                ];
                (SystemCard::Quick(card), actions)
            }
            "focus" => {
                self.focus.with_mut(|s| s.sync_from_settings(settings));
                self.sync_focus_mirrors();
                (
                    SystemCard::Timer {
                        clock: format_mm_secs(self.focus.snapshot().remaining_secs),
                        countdown: None,
                    },
                    self.timer_actions(id),
                )
            }
            "stopwatch" => (
                SystemCard::Timer {
                    clock: format_mm_ss_cs(self.stopwatch_secs, self.stopwatch_cs),
                    countdown: None,
                },
                self.timer_actions(id),
            ),
            "countdown" => {
                let card = self.countdown_card();
                let mut actions = self.timer_actions(id);
                actions.extend(COUNTDOWN_PRESETS.iter().enumerate().map(|(i, minutes)| {
                    Self::island_detail_action(
                        format!("preset:{minutes}"),
                        loc::t(loc::Key::CountdownMinutesShort.arg(&minutes.to_string())),
                        card.selected == Some(i),
                    )
                }));
                (
                    SystemCard::Timer {
                        clock: format_mm_secs(self.countdown_remaining_secs),
                        countdown: Some(card),
                    },
                    actions,
                )
            }
            _ => {
                let detail = self.day_progress_detail();
                let metric = |ratio: f32, key: &str| {
                    (day_progress_percent_text(ratio), loc::t(key).to_owned())
                };
                let card = match id {
                    "weekprogress" => SystemCard::Day {
                        percent: day_progress_percent_text(detail.week_ratio),
                        hours: detail.week_ratio.clamp(0.0, 1.0) * 7.0,
                        segments: 7,
                        start_label: "1/7".to_owned(),
                        end_label: "7/7".to_owned(),
                        remaining: loc::t(
                            loc::Key::PeriodProgressRemainingDays
                                .arg(&detail.week_remaining_days().to_string()),
                        ),
                        metrics: [
                            metric(detail.day_ratio, "DayProgressDay"),
                            metric(detail.month_ratio, "DayProgressMonth"),
                        ],
                    },
                    "monthprogress" => SystemCard::Day {
                        percent: day_progress_percent_text(detail.month_ratio),
                        hours: detail.month_ratio.clamp(0.0, 1.0) * detail.days_in_month as f32,
                        segments: detail.days_in_month,
                        start_label: "1".to_owned(),
                        end_label: detail.days_in_month.to_string(),
                        remaining: loc::t(
                            loc::Key::PeriodProgressRemainingDays
                                .arg(&detail.month_remaining_days().to_string()),
                        ),
                        metrics: [
                            metric(detail.week_ratio, "DayProgressWeek"),
                            metric(detail.year_ratio, "DayProgressYear"),
                        ],
                    },
                    "yearprogress" => SystemCard::Day {
                        percent: day_progress_percent_text(detail.year_ratio),
                        hours: detail.year_ratio.clamp(0.0, 1.0) * 12.0,
                        segments: 12,
                        start_label: telemetry::month_name(1),
                        end_label: telemetry::month_name(12),
                        remaining: loc::t(
                            loc::Key::PeriodProgressRemainingDays
                                .arg(&detail.year_remaining_days().to_string()),
                        ),
                        metrics: [
                            metric(detail.day_ratio, "DayProgressDay"),
                            metric(detail.month_ratio, "DayProgressMonth"),
                        ],
                    },
                    _ => SystemCard::Day {
                        percent: day_progress_percent_text(detail.day_ratio),
                        hours: day_hours(detail.day_ratio),
                        segments: 24,
                        start_label: "00:00".to_owned(),
                        end_label: "24:00".to_owned(),
                        remaining: loc::t(
                            loc::Key::DayProgressRemaining.arg(&detail.remaining_hours.to_string()),
                        ),
                        metrics: [
                            metric(detail.week_ratio, "DayProgressWeek"),
                            metric(detail.year_ratio, "DayProgressYear"),
                        ],
                    },
                };
                (card, Vec::new())
            }
        };
        let spec = IslandDetailSpec {
            widget_id: id.to_owned(),
            title: widget_name(id),
            headline: String::new(),
            subtitle: String::new(),
            rows: Vec::new(),
            actions,
            has_full_flyout: false,
            stats: None,
            live: None,
            productivity: None,
            dev: None,
            empty: None,
        };
        Some((spec, card))
    }

    /// Compact island capsule content for a System & Controls widget.
    pub fn island_system_pill(
        &self,
        widget_id: &str,
        settings: &DockSettings,
    ) -> Option<SystemPill> {
        let id = canonical_widget_id(widget_id);
        Some(match id {
            "bluetoothbattery" => {
                SystemPill::Wireless(self.wireless_rows(settings).into_iter().next())
            }
            "storage" => {
                let drive = self.poll_snapshot().fixed_drives().first().cloned()?;
                SystemPill::Storage {
                    label: format!("{}:", drive.letter),
                    capacity: drive.format_capacity_pair(),
                    used_ratio: ((drive.total_gb - drive.free_gb).max(0.0)
                        / drive.total_gb.max(1.0))
                    .clamp(0.0, 1.0) as f32,
                }
            }
            "stats" => {
                // Respect the dock chip's meter flags. The first enabled
                // metric leads with the sparkline; any further enabled
                // metrics follow as label/value pairs. Only the GPU metric
                // carries a temperature.
                let metrics = self.stats_metrics(settings);
                let primary = metrics.first()?;
                SystemPill::Stats {
                    cpu_label: primary.label.clone(),
                    cpu: primary.value.clone(),
                    history: primary.history.clone(),
                    memory: metrics.get(1).map(|m| (m.label.clone(), m.value.clone())),
                    gpu: metrics.get(2).map(|m| (m.label.clone(), m.value.clone())),
                    temperature: metrics.iter().find_map(|m| m.temperature.clone()),
                }
            }
            "netspeed" => {
                let (down, up, unit) = match (self.net.rx_bps, self.net.tx_bps) {
                    (Some(rx), Some(tx)) => speed_pair(
                        rx,
                        tx,
                        settings.net_speed_unit,
                        settings.net_speed_show_decimals,
                    ),
                    _ => ("–".to_owned(), "–".to_owned(), ""),
                };
                let (history, _) = net_histories(&self.net_down_history, &self.net_up_history);
                SystemPill::Net {
                    down,
                    up,
                    unit: unit.to_owned(),
                    history,
                }
            }
            "audio" => SystemPill::Audio {
                volume: self.audio_vol.min(100),
                muted: self.audio_muted,
            },
            "quicksettings" => SystemPill::Quick {
                wifi: self.wifi_on && !self.radio_loading,
                bluetooth: self.bluetooth_on && !self.radio_loading,
                night_light: self.night_light_on,
                opacity: opacity_percent(settings.dynamic_island_opacity),
            },
            "focus" => SystemPill::Timer {
                glyph: glyph::FOCUS,
                text: format_mm_secs(self.focus.snapshot().remaining_secs),
                focus: true,
            },
            "stopwatch" => SystemPill::Timer {
                glyph: glyph::STOPWATCH,
                text: format_mm_ss_cs(self.stopwatch_secs, self.stopwatch_cs),
                focus: false,
            },
            "countdown" => SystemPill::Timer {
                glyph: glyph::COUNTDOWN,
                text: format_mm_secs(self.countdown_remaining_secs),
                focus: false,
            },
            "dayprogress" => {
                let (day, _, _, _) = self.day_progress_metrics();
                SystemPill::Day {
                    label: loc::t(loc::Key::DayProgressDay).to_owned(),
                    percent: day_progress_percent_text(day),
                    ratio: day.clamp(0.0, 1.0),
                    mode: settings.period_progress_chip_mode(id),
                }
            }
            "weekprogress" | "monthprogress" | "yearprogress" => {
                let detail = self.day_progress_detail();
                let (label_key, ratio) = match id {
                    "weekprogress" => ("DayProgressWeek", detail.week_ratio),
                    "monthprogress" => ("DayProgressMonth", detail.month_ratio),
                    _ => ("DayProgressYear", detail.year_ratio),
                };
                SystemPill::Day {
                    label: loc::t(label_key).to_owned(),
                    percent: day_progress_percent_text(ratio),
                    ratio: ratio.clamp(0.0, 1.0),
                    mode: settings.period_progress_chip_mode(id),
                }
            }
            _ => return None,
        })
    }

    /// Forgets the cached default output device name after the device changed.
    pub fn invalidate_audio_detail(&mut self) {
        self.audio_detail_cache = None;
        telemetry::invalidate_audio_cache();
    }

    /// Sets the master volume from an island slider (`0..=100`).
    pub fn set_island_volume(&mut self, percent: u32) {
        telemetry::set_audio_volume_preserving_mute(percent.min(100), true);
        (self.audio_vol, self.audio_muted) = telemetry::audio_snapshot_peek().audio;
        self.tooltip_text = None;
    }

    /// Sets the primary monitor brightness from an island slider (`0..=100`).
    pub fn set_island_brightness(&mut self, percent: u8, settings: &DockSettings) {
        let snap = self.brightness.snapshot();
        let Some(monitor) = snap.monitors.iter().find(|m| m.is_supported()) else {
            return;
        };
        if self
            .brightness
            .set_monitor_brightness(&monitor.id, percent.min(100), settings.brightness_unison())
            .is_some()
        {
            self.tooltip_text = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speed_pair_uses_the_unit_of_the_faster_direction() {
        use opentaskbar_core::settings::NetSpeedUnit;
        let (down, up, unit) = speed_pair(3 * 1_048_576, 512 * 1024, NetSpeedUnit::Bytes, true);
        assert_eq!(unit, "MB/s");
        assert!(down.starts_with('3'));
        assert!(up.starts_with('0'));
        let (down, up, unit) = speed_pair(2048, 0, NetSpeedUnit::Bytes, true);
        assert_eq!((down.as_str(), up.as_str(), unit), ("2", "0", "KB/s"));
        assert_eq!(speed_pair(0, 0, NetSpeedUnit::Bytes, true).2, "B/s");
    }

    #[test]
    fn speed_pair_follows_the_unit_and_decimals_settings() {
        use opentaskbar_core::settings::NetSpeedUnit;
        // Bits unit: 1_500_000 B/s * 8 = 12 Mbit/s, shown as Mbps like the dock.
        let (down, _, unit) = speed_pair(1_500_000, 0, NetSpeedUnit::Bits, true);
        assert_eq!(unit, "Mbps");
        assert_eq!(down, "12.0");
        // Decimals off rounds the top tier to a whole number.
        let (down, _, _) = speed_pair(1_500_000, 0, NetSpeedUnit::Bits, false);
        assert_eq!(down, "12");
        // Bytes keep the binary tiers regardless of the decimals flag.
        let (_, _, unit) = speed_pair(2_000_000, 0, NetSpeedUnit::Bytes, false);
        assert_eq!(unit, "MB/s");
        // A sub-Mbps bits reading stays in whole Kbps.
        let (down, _, unit) = speed_pair(100_000, 0, NetSpeedUnit::Bits, true);
        assert_eq!(unit, "Kbps");
        assert_eq!(down, "800");
    }

    #[test]
    fn opacity_percent_round_trips_inside_the_island_range() {
        assert_eq!(opacity_percent(0.84), 84);
        assert_eq!(opacity_percent(0.05), 20);
        assert_eq!(opacity_percent(f64::NAN), 100);
        assert!((opacity_from_percent(84) - 0.84).abs() < 1e-9);
        assert!((opacity_from_percent(0) - MIN_ISLAND_OPACITY).abs() < 1e-9);
        assert!((opacity_from_percent(200) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn histories_are_clamped_and_share_one_network_scale() {
        assert_eq!(
            history(&[-1.0, 0.5, f32::NAN, 3.0]),
            vec![0.0, 0.5, 0.0, 1.0]
        );
        let down: VecDeque<u64> = [0, 256 * 1024].into_iter().collect();
        let up: VecDeque<u64> = [128 * 1024].into_iter().collect();
        let (d, u) = net_histories(&down, &up);
        assert_eq!(d, vec![0.0, 1.0]);
        assert_eq!(u, vec![0.5]);
    }

    #[test]
    fn day_hours_track_the_day_ratio() {
        assert!((day_hours(0.5) - 12.0).abs() < f32::EPSILON);
        assert!((day_hours(2.0) - 24.0).abs() < f32::EPSILON);
        assert!(day_hours(-1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn system_widgets_exclude_the_laptop_battery_component() {
        assert!(is_system_widget("bluetoothbattery"));
        assert!(is_system_widget("quicksettings"));
        assert!(!is_system_widget("battery"));
        assert!(!is_system_widget("privacy"));
    }

    #[test]
    fn card_heights_grow_with_rows() {
        let one = SystemCard::Storage {
            drives: Vec::new(),
            empty: String::new(),
        };
        let row = DriveRow {
            label: "C:".into(),
            capacity: String::new(),
            used_ratio: 0.5,
        };
        let three = SystemCard::Storage {
            drives: vec![row.clone(), row.clone(), row],
            empty: String::new(),
        };
        assert!(three.expanded_height() > one.expanded_height());
    }
}
