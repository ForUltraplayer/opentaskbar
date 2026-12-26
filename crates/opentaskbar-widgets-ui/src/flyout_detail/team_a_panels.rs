//! Team A flyout redesign: System Indicators (`stats`), Network Traffic (`netspeed`),
//! and Storage / Disk Cleanup (`storage`), built for 1:1 visual and interactive
//! parity with the reference HTML gallery using native Direct2D flyout blocks.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use crate::*;
use opentaskbar_design::Rgb;
use opentaskbar_ui::flyout::{
    FlyoutBlock, FlyoutButton, FlyoutIcon, FlyoutSpec, LiveEvent, LiveOutcome, LiveUpdateHandle,
    MetricTab, ProcessTableRow, ProcessTableSort, TrafficColumn,
};
/// Shared logical width (DIP) matching the 3-column HTML design gallery card width.
pub const TEAM_A_FLYOUT_WIDTH_DIPS: f32 = 380.0;

/// Width (DIP) of the System Indicators flyout. Slightly wider than the shared
/// Team A width so process names and the metric tabs keep readable room.
pub const STATS_FLYOUT_WIDTH_DIPS: f32 = 420.0;

// ---- System Indicators click IDs ----
pub const STATS_ACTION_PAUSE: u32 = 1;
pub const STATS_SORT_CPU: u32 = 10;
pub const STATS_SORT_MEMORY: u32 = 11;
pub const STATS_SORT_NAME: u32 = 12;
pub const STATS_SORT_GPU: u32 = 13;
pub const STATS_TAB_CPU: u32 = 20;
pub const STATS_TAB_GPU: u32 = 21;
pub const STATS_TAB_RAM: u32 = 22;

// ---- Storage / Disk Cleanup click IDs ----
pub const STORAGE_TOGGLE_CLEANUP: u32 = 2;
pub const STORAGE_CYCLE_DRIVE: u32 = 3;
pub const STORAGE_REVIEW_CLEAN: u32 = 4;
pub const STORAGE_CANCEL_CONFIRM: u32 = 5;
pub const STORAGE_CONFIRM_CLEAN: u32 = 6;
pub const STORAGE_DONE: u32 = 7;
pub const STORAGE_DRIVE_BASE: u32 = 100;
pub const STORAGE_CHECK_BASE: u32 = 200;

/// Semantic tones aligned to the gallery CSS variables in dark mode and
/// WCAG-AA palette tokens in light mode.
/// Gallery tones come from the shared palette resolver so theme packs, editor
/// overrides and the Windows accent reach every panel.
pub(crate) use super::spec::{GalleryTones, gallery_tones};

/// Active source tab in the System Indicators flyout.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StatsMetricTab {
    #[default]
    Cpu,
    Gpu,
    Ram,
}

/// Interactive session state for an open System Indicators flyout.
#[derive(Clone, Debug)]
pub struct StatsFlyoutSession {
    pub active_tab: StatsMetricTab,
    pub sort: StatsProcessSort,
    pub sort_ascending: bool,
    pub paused: bool,
    pub frozen_samples: Option<Vec<f32>>,
}

impl Default for StatsFlyoutSession {
    fn default() -> Self {
        Self::new(false, StatsProcessSort::Memory)
    }
}

impl StatsFlyoutSession {
    #[must_use]
    pub fn new(reduced_motion: bool, initial_sort: StatsProcessSort) -> Self {
        Self {
            active_tab: StatsMetricTab::Cpu,
            sort: initial_sort,
            sort_ascending: false,
            paused: reduced_motion,
            frozen_samples: None,
        }
    }

    /// Toggles bidirectional column sorting matching the gallery table rules:
    /// clicking an already-descending column flips to ascending; clicking Name
    /// for the first time starts ascending while CPU, GPU and Memory start descending.
    pub fn toggle_sort(&mut self, next: StatsProcessSort) {
        if self.sort == next {
            self.sort_ascending = !self.sort_ascending;
        } else {
            self.sort = next;
            self.sort_ascending = next == StatsProcessSort::Name;
        }
    }

    /// Switches the chart without changing the selected process sort.
    pub fn select_tab(&mut self, tab: StatsMetricTab) {
        self.active_tab = tab;
        self.frozen_samples = None;
    }
}

/// One process-table percentage cell (`12,4%` / `%12,4` per locale).
fn format_percent_cell(percent: f32) -> String {
    loc::t(loc::Key::Percent.arg(&format_trimmed_decimal(
        f64::from(percent.clamp(0.0, 100.0)),
        1,
    )))
}

/// Formats a decimal number with up to `max_decimals` fractional digits,
/// trimming trailing zeros and using the active culture's decimal separator.
fn format_trimmed_decimal(value: f64, max_decimals: usize) -> String {
    let raw = format!("{value:.max_decimals$}");
    let trimmed = if raw.contains('.') {
        raw.trim_end_matches('0').trim_end_matches('.')
    } else {
        raw.as_str()
    };
    let lang = loc::language().to_ascii_lowercase();
    if lang == "en-us" || lang == "en-gb" {
        trimmed.to_owned()
    } else {
        trimmed.replace('.', ",")
    }
}

/// Formats a storage gigabyte amount cleanly (`331 GB`, `599 GB`, or `1.2 TB`).
pub(crate) fn format_storage_gb(gb: f64) -> String {
    let gb = gb.max(0.0);
    if gb >= 972.8 {
        format!("{} TB", format_trimmed_decimal(gb / 1024.0, 1))
    } else if gb >= 10.0 {
        format!("{} GB", telemetry::culture_number(gb, 0))
    } else {
        format!("{} GB", format_trimmed_decimal(gb, 1))
    }
}

/// Formats reclaimable / cleanup byte amounts (`6.87 GB`, `340 MB`, `12 KB`).
pub(crate) fn format_cleanup_bytes(bytes: u64) -> String {
    const GB: f64 = 1_073_741_824.0;
    const MB: f64 = 1_048_576.0;
    const KB: f64 = 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{} GB", format_trimmed_decimal(b / GB, 2))
    } else if b >= MB {
        format!("{} MB", format_trimmed_decimal(b / MB, 0))
    } else if b >= KB {
        format!("{} KB", format_trimmed_decimal(b / KB, 0))
    } else {
        format!("{bytes} B")
    }
}

/// Pure event dispatcher for the System Indicators flyout.
pub fn handle_stats_flyout_event(
    runtime: &mut WidgetRuntime,
    session: &mut StatsFlyoutSession,
    event: LiveEvent,
    settings: &DockSettings,
    is_dark: bool,
) -> LiveOutcome {
    match event {
        LiveEvent::Click(STATS_ACTION_PAUSE) => {
            session.paused = !session.paused;
            if session.paused {
                session.frozen_samples = Some(runtime.active_stats_samples(session.active_tab));
            } else {
                session.frozen_samples = None;
            }
            LiveOutcome::Update(runtime.build_stats_spec_with_session(session, settings, is_dark))
        }
        LiveEvent::Click(STATS_TAB_CPU) => {
            session.select_tab(StatsMetricTab::Cpu);
            if session.paused {
                session.frozen_samples = Some(runtime.active_stats_samples(session.active_tab));
            }
            LiveOutcome::Update(runtime.build_stats_spec_with_session(session, settings, is_dark))
        }
        LiveEvent::Click(STATS_TAB_GPU) => {
            session.select_tab(StatsMetricTab::Gpu);
            if session.paused {
                session.frozen_samples = Some(runtime.active_stats_samples(session.active_tab));
            }
            LiveOutcome::Update(runtime.build_stats_spec_with_session(session, settings, is_dark))
        }
        LiveEvent::Click(STATS_TAB_RAM) => {
            session.select_tab(StatsMetricTab::Ram);
            if session.paused {
                session.frozen_samples = Some(runtime.active_stats_samples(session.active_tab));
            }
            LiveOutcome::Update(runtime.build_stats_spec_with_session(session, settings, is_dark))
        }
        LiveEvent::Click(STATS_SORT_CPU) => {
            session.toggle_sort(StatsProcessSort::Cpu);
            runtime.stats_process_sort = session.sort;
            LiveOutcome::Update(runtime.build_stats_spec_with_session(session, settings, is_dark))
        }
        LiveEvent::Click(STATS_SORT_MEMORY) => {
            session.toggle_sort(StatsProcessSort::Memory);
            runtime.stats_process_sort = session.sort;
            LiveOutcome::Update(runtime.build_stats_spec_with_session(session, settings, is_dark))
        }
        LiveEvent::Click(STATS_SORT_GPU) => {
            session.toggle_sort(StatsProcessSort::Gpu);
            runtime.stats_process_sort = session.sort;
            LiveOutcome::Update(runtime.build_stats_spec_with_session(session, settings, is_dark))
        }
        LiveEvent::Click(STATS_SORT_NAME) => {
            session.toggle_sort(StatsProcessSort::Name);
            runtime.stats_process_sort = session.sort;
            LiveOutcome::Update(runtime.build_stats_spec_with_session(session, settings, is_dark))
        }
        LiveEvent::Update => {
            if !session.paused {
                runtime.sample_stats(settings, Instant::now());
            }
            LiveOutcome::Update(runtime.build_stats_spec_with_session(session, settings, is_dark))
        }
        _ => LiveOutcome::KeepOpen,
    }
}

impl WidgetRuntime {
    pub(crate) fn active_stats_samples(&self, tab: StatsMetricTab) -> Vec<f32> {
        let history = match tab {
            StatsMetricTab::Cpu => self.stats.cpu_history.as_vec(),
            StatsMetricTab::Gpu => self.stats.gpu_history.as_vec(),
            StatsMetricTab::Ram => self.stats.ram_history.as_vec(),
        };
        if history.is_empty() {
            let current = match tab {
                StatsMetricTab::Cpu => self.cpu_pct,
                StatsMetricTab::Gpu => self.gpu_pct,
                StatsMetricTab::Ram => self.ram_pct,
            };
            vec![current as f32 / 100.0; 2]
        } else {
            history
        }
    }

    /// Builds the redesigned System Indicators (`#stats`) flyout using an explicit
    /// interactive session (active tab, bidirectional sort, pause state).
    pub fn build_stats_spec_with_session(
        &self,
        session: &StatsFlyoutSession,
        settings: &DockSettings,
        is_dark: bool,
    ) -> FlyoutSpec {
        let tones = gallery_tones(is_dark);
        let top = self
            .stats_top
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default();
        let (_, used_gib, total_gib) = if self.is_preview() {
            (self.ram_pct, 8.0, 16.0)
        } else {
            telemetry::sample_ram_info()
        };
        let cores = if self.is_preview() {
            8
        } else {
            std::thread::available_parallelism()
                .map(|n| n.get() as u64)
                .unwrap_or(1)
        };
        let temp_unit = weather_unit(settings);
        let gpu_visible = gpu_metrics_visible(self.gpu_samples, self.gpu_misses);
        let active_tab = if session.active_tab == StatsMetricTab::Gpu && !gpu_visible {
            StatsMetricTab::Cpu
        } else {
            session.active_tab
        };

        let mut tabs = vec![MetricTab {
            id: STATS_TAB_CPU,
            label: loc::t(loc::Key::StatsCpuShort).to_owned(),
            value: format_percent(self.cpu_pct),
            accent: tones.blue,
            selected: active_tab == StatsMetricTab::Cpu,
        }];
        if gpu_visible {
            tabs.push(MetricTab {
                id: STATS_TAB_GPU,
                label: loc::t(loc::Key::StatsGpuShort).to_owned(),
                value: format_percent(self.gpu_pct),
                accent: tones.mint,
                selected: active_tab == StatsMetricTab::Gpu,
            });
        }
        tabs.push(MetricTab {
            id: STATS_TAB_RAM,
            label: loc::t(loc::Key::StatsRamShort).to_owned(),
            value: format_percent(self.ram_pct),
            accent: tones.amber,
            selected: active_tab == StatsMetricTab::Ram,
        });

        let samples = session
            .frozen_samples
            .clone()
            .unwrap_or_else(|| self.active_stats_samples(active_tab));
        let (avg_pct, peak_pct) = if samples.is_empty() {
            (0u32, 0u32)
        } else {
            let sum: f32 = samples.iter().copied().map(|v| v.clamp(0.0, 1.0)).sum();
            let peak = samples
                .iter()
                .copied()
                .map(|v| v.clamp(0.0, 1.0))
                .fold(0.0_f32, f32::max);
            (
                ((sum / samples.len() as f32) * 100.0).round() as u32,
                (peak * 100.0).round() as u32,
            )
        };
        let (series_accent, detail) = match active_tab {
            StatsMetricTab::Cpu => (
                tones.blue,
                loc::t(loc::Key::StatsLogicalCores.arg(&cores.to_string())),
            ),
            StatsMetricTab::Gpu => (
                tones.mint,
                self.gpu_temp_c
                    .map(|temp| telemetry::format_temperature(f64::from(temp), temp_unit))
                    .or_else(|| {
                        (!self.gpu_engine_name.is_empty()).then(|| self.gpu_engine_name.clone())
                    })
                    .unwrap_or_default(),
            ),
            StatsMetricTab::Ram => (
                tones.amber,
                format!(
                    "{} / {} GB",
                    telemetry::culture_number(f64::from(used_gib), 1),
                    telemetry::culture_number(f64::from(total_gib), 1)
                ),
            ),
        };

        let mut blocks = vec![
            FlyoutBlock::PanelHeader {
                glyph: 0xE9D9,
                glyph_color: tones.mint,
                title: Cow::Borrowed(loc::t(loc::Key::WidgetSystemStats)),
                subtitle: None,
                action_id: Some(STATS_ACTION_PAUSE),
                action_glyph: Some(if session.paused { 0xE768 } else { 0xE769 }),
                action_active: session.paused,
            },
            FlyoutBlock::MetricTabs(tabs),
            FlyoutBlock::InteractiveAreaPlot {
                samples,
                sample_step_secs: 1,
                accent: series_accent,
                axis_left: loc::t(loc::Key::StatsAxisSecondsAgo.arg("60")),
                axis_mid: loc::t(loc::Key::StatsAxisSecondsShort.arg("30")),
                axis_right: loc::t(loc::Key::StatsAxisNow).to_owned(),
                latest_label: loc::t(loc::Key::StatsAxisLatest).to_owned(),
                ago_fmt: loc::t(loc::Key::StatsAxisSecondsAgo).to_owned(),
                avg_label: loc::t(loc::Key::StatsAverageLabel).to_owned(),
                avg_value: format_percent(avg_pct),
                peak_label: loc::t(loc::Key::StatsPeakLabel).to_owned(),
                peak_value: format_percent(peak_pct),
                detail,
                paused: session.paused,
            },
        ];

        if top.is_empty() {
            let sampling = self.stats_top_in_flight.load(Ordering::Relaxed)
                || self
                    .last_stats_top
                    .lock()
                    .ok()
                    .and_then(|t| *t)
                    .is_some_and(|t| t.elapsed() < Duration::from_secs(10));
            blocks.push(FlyoutBlock::Note(Cow::Borrowed(loc::t(if sampling {
                "StatsSamplingProcesses"
            } else {
                "StatsTopProcessesEmpty"
            }))));
        } else {
            let mut sorted_top = top;
            let ascending = session.sort_ascending;
            sorted_top.sort_by(|a, b| {
                let ord = match session.sort {
                    StatsProcessSort::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
                    StatsProcessSort::Cpu => a
                        .cpu_percent
                        .unwrap_or(0.0)
                        .total_cmp(&b.cpu_percent.unwrap_or(0.0)),
                    StatsProcessSort::Gpu => a
                        .gpu_percent
                        .unwrap_or(0.0)
                        .total_cmp(&b.gpu_percent.unwrap_or(0.0)),
                    StatsProcessSort::Memory => a.bytes.cmp(&b.bytes),
                };
                let directed = if ascending { ord } else { ord.reverse() };
                directed.then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            });
            let max_bytes = sorted_top
                .iter()
                .map(|row| row.bytes)
                .max()
                .unwrap_or(1)
                .max(1);
            blocks.push(FlyoutBlock::Spacer(16.0));
            blocks.push(FlyoutBlock::ProcessTable {
                name_header_id: STATS_SORT_NAME,
                cpu_header_id: STATS_SORT_CPU,
                gpu_header_id: STATS_SORT_GPU,
                memory_header_id: STATS_SORT_MEMORY,
                name_header: loc::t(loc::Key::StatsProcessColumn).to_owned(),
                cpu_header: loc::t(loc::Key::StatsCpuShort).to_owned(),
                gpu_header: gpu_visible.then(|| loc::t(loc::Key::StatsGpuShort).to_owned()),
                memory_header: loc::t(loc::Key::Memory).to_owned(),
                sorted: match session.sort {
                    StatsProcessSort::Name => ProcessTableSort::Name,
                    StatsProcessSort::Cpu => ProcessTableSort::Cpu,
                    StatsProcessSort::Gpu => ProcessTableSort::Gpu,
                    StatsProcessSort::Memory => ProcessTableSort::Memory,
                },
                ascending,
                accent: Some(tones.accent),
                rows: sorted_top
                    .into_iter()
                    .map(|row| ProcessTableRow {
                        icon: row.icon,
                        label: row.name,
                        cpu: row.cpu_percent.map(format_percent_cell),
                        gpu: row
                            .gpu_percent
                            .filter(|_| gpu_visible)
                            .map(format_percent_cell),
                        memory: format_cleanup_bytes(row.bytes),
                        share: Some((row.bytes as f32 / max_bytes as f32).clamp(0.0, 1.0)),
                        fallback_glyph: Some(0xE943),
                        col1_color: None,
                        col2_color: None,
                    })
                    .collect(),
            });
        }

        FlyoutSpec {
            atmosphere: None,
            title: Cow::Borrowed(""),
            subtitle: None,
            width_dips: STATS_FLYOUT_WIDTH_DIPS,
            blocks,
        }
    }

    /// Builds the redesigned Network Traffic (`#netspeed`) flyout matching the
    /// gallery 1:1: header, 2-column unboxed area-filled download/upload
    /// sparklines with session totals, and the active connection row.
    pub fn build_netspeed_gallery_spec(
        &self,
        settings: &DockSettings,
        is_dark: bool,
    ) -> FlyoutSpec {
        let tones = gallery_tones(is_dark);
        let net = &self.net;
        let down_series = self.net_down_history.iter().map(|&v| v as f32).collect();
        let up_series = self.net_up_history.iter().map(|&v| v as f32).collect();
        let traffic_rate = |rate| {
            network_speed_text_with(
                rate,
                settings.net_speed_unit,
                settings.net_speed_show_decimals,
            )
        };
        let total = |bytes: Option<u64>, rate: Option<u64>, key: loc::Key| {
            bytes.zip(rate).map_or_else(String::new, |(value, _)| {
                loc::t(key.arg(&telemetry::format_bytes(value)))
            })
        };
        let connection = if net.adapter_name.is_empty() {
            "–".to_owned()
        } else {
            net.adapter_name.clone()
        };
        let [title, download_label, upload_label, connection_label] = loc::t([
            loc::Key::NetworkUsageTitle,
            loc::Key::NetworkDownload,
            loc::Key::NetworkUpload,
            loc::Key::NetworkConnection,
        ]);
        FlyoutSpec {
            atmosphere: None,
            title: Cow::Borrowed(""),
            subtitle: None,
            width_dips: TEAM_A_FLYOUT_WIDTH_DIPS,
            blocks: vec![
                FlyoutBlock::PanelHeader {
                    glyph: 0xE968,
                    glyph_color: tones.mint,
                    title: Cow::Borrowed(title),
                    subtitle: None,
                    action_id: None,
                    action_glyph: None,
                    action_active: false,
                },
                FlyoutBlock::TrafficSplit {
                    left: TrafficColumn {
                        label: download_label.to_owned(),
                        speed: traffic_rate(net.rx_bps),
                        total: total(net.session_rx, net.rx_bps, loc::Key::NetworkReceivedTotal),
                        samples: down_series,
                        accent: tones.accent,
                    },
                    right: TrafficColumn {
                        label: upload_label.to_owned(),
                        speed: traffic_rate(net.tx_bps),
                        total: total(net.session_tx, net.tx_bps, loc::Key::NetworkSentTotal),
                        samples: up_series,
                        accent: tones.mint,
                    },
                },
                FlyoutBlock::Spacer(12.0),
                FlyoutBlock::StatRow {
                    label: Cow::Borrowed(connection_label),
                    value: connection,
                },
            ],
        }
    }
}

// =========================================================================
// Storage / Disk Cleanup Flyout State Machine & Spec Builder
// =========================================================================

/// Current phase of the inline Disk Cleanup drawer inside the Storage flyout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StorageCleanupPhase {
    Collapsed,
    Scanning,
    Checklist,
    Confirm,
    Cleaning,
    Done {
        drive: char,
        freed_bytes: u64,
        skipped_files: u64,
    },
}

/// Interactive state for an open Storage / Disk Cleanup flyout.
#[derive(Clone, Debug)]
pub struct StorageFlyoutState {
    pub drives: Vec<telemetry::DriveSpace>,
    pub media_types: HashMap<char, String>,
    pub scans: HashMap<char, Vec<telemetry::CleanupCategory>>,
    pub selected_drive_idx: usize,
    pub checked: HashSet<telemetry::CleanupCategoryKind>,
    pub phase: StorageCleanupPhase,
    reviewed: Option<(char, Vec<telemetry::CleanupCategoryKind>, u64)>,
}

impl StorageFlyoutState {
    #[must_use]
    pub fn new(drives: Vec<telemetry::DriveSpace>) -> Self {
        Self {
            drives,
            media_types: HashMap::new(),
            scans: HashMap::new(),
            selected_drive_idx: 0,
            checked: HashSet::new(),
            phase: StorageCleanupPhase::Collapsed,
            reviewed: None,
        }
    }

    #[must_use]
    pub fn selected_drive(&self) -> Option<&telemetry::DriveSpace> {
        self.drives.get(self.selected_drive_idx)
    }

    #[must_use]
    pub fn selected_drive_letter(&self) -> Option<char> {
        self.selected_drive().map(|d| d.letter.to_ascii_uppercase())
    }

    #[must_use]
    pub fn active_categories(&self) -> &[telemetry::CleanupCategory] {
        self.selected_drive_letter()
            .and_then(|letter| self.scans.get(&letter))
            .map_or(&[], Vec::as_slice)
    }

    #[must_use]
    pub fn selected_bytes(&self) -> u64 {
        self.active_categories()
            .iter()
            .filter(|cat| self.checked.contains(&cat.kind))
            .map(|cat| cat.bytes)
            .fold(0u64, u64::saturating_add)
    }

    #[must_use]
    pub fn selected_kinds(&self) -> Vec<telemetry::CleanupCategoryKind> {
        self.active_categories()
            .iter()
            .filter(|cat| self.checked.contains(&cat.kind))
            .map(|cat| cat.kind)
            .collect()
    }

    #[must_use]
    pub fn reclaimable_bytes_for(&self, letter: char) -> u64 {
        self.scans
            .get(&letter.to_ascii_uppercase())
            .map_or(0, |cats| {
                cats.iter().map(|c| c.bytes).fold(0u64, u64::saturating_add)
            })
    }
}

/// Side effect requested by [`apply_storage_click`] so the pure state machine
/// can be tested thoroughly without touching the filesystem or launching shells.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StorageEffect {
    None,
    OpenDrive(char),
    ScanDrive(char),
    CleanDrive(char, Vec<telemetry::CleanupCategoryKind>),
}

/// Applies one click to `state`, returning any requested asynchronous side effect.
pub fn apply_storage_click(state: &mut StorageFlyoutState, id: u32) -> StorageEffect {
    if id >= STORAGE_CHECK_BASE {
        if state.phase == StorageCleanupPhase::Checklist {
            let idx = (id - STORAGE_CHECK_BASE) as usize;
            if let Some(cat) = state.active_categories().get(idx).cloned()
                && !state.checked.remove(&cat.kind)
            {
                state.checked.insert(cat.kind);
            }
        }
        return StorageEffect::None;
    }
    if (STORAGE_DRIVE_BASE..STORAGE_CHECK_BASE).contains(&id) {
        let idx = (id - STORAGE_DRIVE_BASE) as usize;
        if let Some(drive) = state.drives.get(idx) {
            return StorageEffect::OpenDrive(drive.letter);
        }
        return StorageEffect::None;
    }
    match id {
        STORAGE_TOGGLE_CLEANUP => {
            if state.phase == StorageCleanupPhase::Collapsed {
                state.checked.clear();
                let Some(letter) = state.selected_drive_letter() else {
                    state.phase = StorageCleanupPhase::Checklist;
                    return StorageEffect::None;
                };
                if state.scans.contains_key(&letter) {
                    state.phase = StorageCleanupPhase::Checklist;
                    StorageEffect::None
                } else {
                    state.phase = StorageCleanupPhase::Scanning;
                    StorageEffect::ScanDrive(letter)
                }
            } else if state.phase != StorageCleanupPhase::Cleaning {
                state.checked.clear();
                state.reviewed = None;
                state.phase = StorageCleanupPhase::Collapsed;
                StorageEffect::None
            } else {
                StorageEffect::None
            }
        }
        STORAGE_CYCLE_DRIVE => {
            if state.drives.len() > 1
                && matches!(
                    state.phase,
                    StorageCleanupPhase::Checklist | StorageCleanupPhase::Scanning
                )
            {
                state.selected_drive_idx = (state.selected_drive_idx + 1) % state.drives.len();
                state.checked.clear();
                if let Some(letter) = state.selected_drive_letter() {
                    if state.scans.contains_key(&letter) {
                        state.phase = StorageCleanupPhase::Checklist;
                        return StorageEffect::None;
                    }
                    state.phase = StorageCleanupPhase::Scanning;
                    return StorageEffect::ScanDrive(letter);
                }
            }
            StorageEffect::None
        }
        STORAGE_REVIEW_CLEAN => {
            if state.phase == StorageCleanupPhase::Checklist
                && state.selected_bytes() > 0
                && let Some(letter) = state.selected_drive_letter()
            {
                state.reviewed = Some((letter, state.selected_kinds(), state.selected_bytes()));
                state.phase = StorageCleanupPhase::Confirm;
            }
            StorageEffect::None
        }
        STORAGE_CANCEL_CONFIRM => {
            if state.phase == StorageCleanupPhase::Confirm {
                state.reviewed = None;
                state.phase = StorageCleanupPhase::Checklist;
            }
            StorageEffect::None
        }
        STORAGE_CONFIRM_CLEAN => {
            if state.phase == StorageCleanupPhase::Confirm {
                state.phase = StorageCleanupPhase::Checklist;
                if let Some((letter, kinds, bytes)) = state.reviewed.take()
                    && state.selected_drive_letter() == Some(letter)
                    && letter.is_ascii_uppercase()
                    && !kinds.is_empty()
                    && kinds == state.selected_kinds()
                    && bytes == state.selected_bytes()
                {
                    state.phase = StorageCleanupPhase::Cleaning;
                    return StorageEffect::CleanDrive(letter, kinds);
                }
            }
            StorageEffect::None
        }
        STORAGE_DONE if matches!(state.phase, StorageCleanupPhase::Done { .. }) => {
            state.checked.clear();
            state.phase = StorageCleanupPhase::Collapsed;
            StorageEffect::None
        }
        _ => StorageEffect::None,
    }
}

/// Utilization tone for a storage capacity bar, shared by the Storage flyout
/// and the dock storage chip. Thresholds match the established dock policy:
/// 90% and above is critical (`danger`), 75% and above is a warning, otherwise
/// the theme accent. Reclaimable space and genuine success states keep their
/// own semantic tones instead of being folded into this scale.
pub fn storage_used_tone(pal: &opentaskbar_design::Palette, used_ratio: f32) -> Rgb {
    if used_ratio >= 0.90 {
        pal.danger
    } else if used_ratio >= 0.75 {
        pal.warning
    } else {
        pal.accent
    }
}

/// Builds the Storage / Disk Cleanup (`#storage`) `FlyoutSpec` for any phase.
pub fn build_storage_gallery_spec(state: &StorageFlyoutState, is_dark: bool) -> FlyoutSpec {
    let tones = gallery_tones(is_dark);
    let pal = opentaskbar_design::active_palette(is_dark);
    let mut blocks = vec![FlyoutBlock::PanelHeader {
        glyph: 0xE7B8,
        glyph_color: tones.mint,
        title: Cow::Borrowed(loc::t(loc::Key::StoragePanelTitle)),
        subtitle: None,
        action_id: None,
        action_glyph: None,
        action_active: false,
    }];

    if state.drives.is_empty() {
        blocks.push(FlyoutBlock::Note(Cow::Borrowed(loc::t(
            loc::Key::StorageNoFixedDrives,
        ))));
    } else {
        for (idx, d) in state.drives.iter().take(6).enumerate() {
            let letter = d.letter.to_ascii_uppercase();
            let total_gb = d.total_gb.max(0.0);
            let free_gb = d.free_gb.clamp(0.0, total_gb);
            let used_gb = (total_gb - free_gb).max(0.0);
            let reclaim_bytes = state.reclaimable_bytes_for(letter);
            let reclaim_gb = (reclaim_bytes as f64 / 1_073_741_824.0).min(used_gb);
            let denom = total_gb.max(1.0);
            let used_ratio = ((used_gb - reclaim_gb).max(0.0) / denom) as f32;
            let reclaimable_ratio = (reclaim_gb / denom) as f32;
            // Utilization drives the shared tone resolver exactly like the dock
            // chip: reclaimable space is painted as its own segment, not
            // subtracted from how full the drive is.
            let utilization = (used_ratio + reclaimable_ratio).clamp(0.0, 1.0);
            let used_tone = storage_used_tone(&pal, utilization);
            let reclaimable_tone = if used_tone == pal.warning {
                pal.accent
            } else {
                tones.amber
            };
            blocks.push(FlyoutBlock::DriveCapacity {
                id: Some(STORAGE_DRIVE_BASE + idx as u32),
                letter: format!("{letter}:"),
                media_type: state.media_types.get(&letter).cloned(),
                free_text: loc::t(loc::Key::StorageFreeSpace.arg(&format_storage_gb(free_gb))),
                used_ratio,
                reclaimable_ratio,
                used_tone,
                reclaimable_tone,
                used_total_text: format!(
                    "{} / {}",
                    format_storage_gb(used_gb),
                    format_storage_gb(total_gb)
                ),
                reclaimable_text: (reclaim_bytes > 0).then(|| {
                    loc::t(
                        loc::Key::StorageCleanableSpace.arg(&format_cleanup_bytes(reclaim_bytes)),
                    )
                }),
            });
        }
        if state.drives.len() > 6 {
            blocks.push(FlyoutBlock::Note(Cow::Owned(format!(
                "+{}",
                state.drives.len() - 6
            ))));
        }
    }

    if !state.drives.is_empty() {
        blocks.push(FlyoutBlock::Spacer(1.0));
        blocks.push(FlyoutBlock::ButtonBar(vec![
            FlyoutButton::new(
                STORAGE_TOGGLE_CLEANUP,
                loc::t(loc::Key::StorageDiskCleanup),
                false,
            )
            .with_glyph(0xEA99)
            .with_tone(tones.mint)
            .with_full_width(true),
        ]));
    }

    if state.phase != StorageCleanupPhase::Collapsed {
        blocks.push(FlyoutBlock::Spacer(4.0));
        blocks.push(FlyoutBlock::Separator);
        blocks.push(FlyoutBlock::Spacer(8.0));
        let drive_label = state
            .selected_drive_letter()
            .map_or_else(String::new, |ch| format!("{ch}:"));
        match &state.phase {
            StorageCleanupPhase::Collapsed => {}
            StorageCleanupPhase::Scanning => {
                blocks.push(FlyoutBlock::DriveSelectorRow {
                    label: loc::t(loc::Key::StorageFileTypes).to_owned(),
                    selector_id: STORAGE_CYCLE_DRIVE,
                    drive_label,
                    multiple: state.drives.len() > 1,
                });
                blocks.push(FlyoutBlock::Note(Cow::Borrowed(loc::t(
                    loc::Key::StorageScanning,
                ))));
            }
            StorageCleanupPhase::Checklist => {
                blocks.push(FlyoutBlock::DriveSelectorRow {
                    label: loc::t(loc::Key::StorageFileTypes).to_owned(),
                    selector_id: STORAGE_CYCLE_DRIVE,
                    drive_label,
                    multiple: state.drives.len() > 1,
                });
                let categories = state.active_categories();
                if categories.is_empty() {
                    blocks.push(FlyoutBlock::Note(Cow::Borrowed(loc::t(
                        loc::Key::StorageCleanupEmpty,
                    ))));
                } else {
                    for (idx, cat) in categories.iter().enumerate() {
                        blocks.push(FlyoutBlock::CleanupCheckbox {
                            id: STORAGE_CHECK_BASE + idx as u32,
                            label: loc::t(cat.kind.label_key()).to_owned(),
                            size_text: format_cleanup_bytes(cat.bytes),
                            checked: state.checked.contains(&cat.kind),
                            accent: tones.mint,
                        });
                    }
                    let selected_bytes = state.selected_bytes();
                    let label = if selected_bytes > 0 {
                        loc::t(
                            loc::Key::StorageCleanAmount.arg(&format_cleanup_bytes(selected_bytes)),
                        )
                    } else {
                        loc::t(loc::Key::StorageCleanSelected).to_owned()
                    };
                    blocks.push(FlyoutBlock::Spacer(12.0));
                    blocks.push(FlyoutBlock::ButtonBar(vec![
                        FlyoutButton::new(STORAGE_REVIEW_CLEAN, label, true)
                            .with_tone(tones.blue)
                            .with_disabled(selected_bytes == 0)
                            .with_full_width(true),
                    ]));
                }
            }
            StorageCleanupPhase::Confirm => {
                let amount = format_cleanup_bytes(state.selected_bytes());
                let names: Vec<&str> = state
                    .active_categories()
                    .iter()
                    .filter(|cat| state.checked.contains(&cat.kind))
                    .map(|cat| loc::t(cat.kind.label_key()))
                    .collect();
                blocks.push(FlyoutBlock::SectionHeading(Cow::Owned(loc::t(
                    loc::Key::StorageConfirmTitle.args(&[&amount, &drive_label]),
                ))));
                blocks.push(FlyoutBlock::Note(Cow::Owned(names.join(", "))));
                blocks.push(FlyoutBlock::Spacer(4.0));
                blocks.push(FlyoutBlock::ButtonBar(vec![
                    FlyoutButton::new(STORAGE_CANCEL_CONFIRM, loc::t(loc::Key::Cancel), false),
                    FlyoutButton::new(
                        STORAGE_CONFIRM_CLEAN,
                        loc::t(loc::Key::StorageConfirmAction),
                        true,
                    )
                    .with_tone(tones.amber),
                ]));
            }
            StorageCleanupPhase::Cleaning => {
                blocks.push(FlyoutBlock::Note(Cow::Borrowed(loc::t(
                    loc::Key::StorageCleaning,
                ))));
            }
            StorageCleanupPhase::Done {
                drive,
                freed_bytes,
                skipped_files,
            } => {
                let drive_str = format!("{drive}:");
                let freed_str = format_cleanup_bytes(*freed_bytes);
                blocks.push(FlyoutBlock::SectionHeading(Cow::Owned(loc::t(
                    loc::Key::StorageFreedStatus.args(&[&drive_str, &freed_str]),
                ))));
                if *skipped_files > 0 {
                    blocks.push(FlyoutBlock::Note(Cow::Owned(loc::t(
                        loc::Key::StorageSkippedFilesNote.arg(&skipped_files.to_string()),
                    ))));
                }
                blocks.push(FlyoutBlock::Spacer(4.0));
                blocks.push(FlyoutBlock::ButtonBar(vec![
                    FlyoutButton::new(STORAGE_DONE, loc::t(loc::Key::StorageDone), true)
                        .with_tone(tones.blue)
                        .with_full_width(true),
                ]));
            }
        }
    }

    FlyoutSpec {
        atmosphere: None,
        title: Cow::Borrowed(""),
        subtitle: None,
        width_dips: TEAM_A_FLYOUT_WIDTH_DIPS,
        blocks,
    }
}

/// Spawns a non-blocking background worker to detect physical media types (`NVMe SSD`,
/// `SSD`, `HDD`) for fixed drives without touching filesystem entries.
pub fn spawn_drive_media_probe(
    shared: Arc<Mutex<StorageFlyoutState>>,
    letters: Vec<char>,
    notify: LiveUpdateHandle,
) {
    let _ = std::thread::Builder::new()
        .name("otb-drive-media".to_owned())
        .spawn(move || {
            let mut detected = HashMap::new();
            for letter in letters {
                if notify.is_closed() {
                    return;
                }
                if let Some(kind) = telemetry::detect_drive_media_type(letter) {
                    detected.insert(letter.to_ascii_uppercase(), kind.to_owned());
                }
            }
            if !detected.is_empty()
                && let Ok(mut guard) = shared.lock()
            {
                guard.media_types.extend(detected);
                drop(guard);
                notify.notify();
            }
        });
}

/// Spawns a non-blocking on-demand scan of safe reclaimable categories for `letter`.
pub fn spawn_drive_cleanup_scan(
    shared: Arc<Mutex<StorageFlyoutState>>,
    letter: char,
    notify: LiveUpdateHandle,
) {
    let _ = std::thread::Builder::new()
        .name("otb-storage-scan".to_owned())
        .spawn(move || {
            let scan = telemetry::scan_drive_cleanup(letter);
            if notify.is_closed() {
                return;
            }
            if let Ok(mut guard) = shared.lock() {
                guard.scans.insert(scan.drive, scan.categories);
                if guard.phase == StorageCleanupPhase::Scanning
                    && guard.selected_drive_letter() == Some(scan.drive)
                {
                    guard.phase = StorageCleanupPhase::Checklist;
                }
                drop(guard);
                notify.notify();
            }
        });
}

/// Reads drives after a cleanup through the shared poll snapshot: the cleanup
/// invalidated the free-space readings, and the snapshot's freshness check
/// decides whether a sample is needed or a concurrent one can be reused.
fn drives_after_cleanup(snapshot: &Arc<Mutex<WidgetPollSnapshot>>) -> Vec<telemetry::DriveSpace> {
    let mut snap = snapshot
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    snap.invalidate();
    snap.refresh_if_stale(true, false);
    snap.fixed_drives().to_vec()
}

/// Spawns a non-blocking confirmed cleanup worker for the selected categories on `letter`.
pub fn spawn_drive_cleanup_execute(
    shared: Arc<Mutex<StorageFlyoutState>>,
    letter: char,
    kinds: Vec<telemetry::CleanupCategoryKind>,
    notify: LiveUpdateHandle,
    snapshot: Arc<Mutex<WidgetPollSnapshot>>,
) {
    let _ = std::thread::Builder::new()
        .name("otb-storage-clean".to_owned())
        .spawn(move || {
            let result = telemetry::clean_drive_categories(letter, &kinds);
            // The cleanup changed free space, so the shared poll snapshot is
            // invalidated and re-read through its own freshness check instead
            // of a private disk scan: dock chips and island see the new values
            // too, and a concurrent sample is reused.
            let fresh_drives = drives_after_cleanup(&snapshot);
            let fresh_scan = telemetry::scan_drive_cleanup(letter);
            if let Ok(mut guard) = shared.lock() {
                if !fresh_drives.is_empty() {
                    guard.drives = fresh_drives;
                }
                guard.scans.insert(fresh_scan.drive, fresh_scan.categories);
                guard.checked.clear();
                guard.phase = StorageCleanupPhase::Done {
                    drive: letter.to_ascii_uppercase(),
                    freed_bytes: result.freed_bytes,
                    skipped_files: result.skipped_files,
                };
                drop(guard);
                notify.notify();
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleanup_drive_read_goes_through_the_shared_snapshot() {
        // WIDGET-12: the flyout used to run its own `sample_drives()` scan. It
        // now invalidates and refreshes the shared snapshot, so the dock chips
        // and the flyout read the same post-cleanup values.
        let snapshot = Arc::new(Mutex::new(WidgetPollSnapshot::with_samples(
            Vec::new(),
            "EN".to_owned(),
            Instant::now(),
        )));
        let before = snapshot.lock().unwrap().sampled_at();
        let drives = drives_after_cleanup(&snapshot);
        let shared = snapshot.lock().unwrap();
        let sampled = shared.sampled_at();
        let expected: Vec<char> = shared.fixed_drives().iter().map(|d| d.letter).collect();
        drop(shared);
        let actual: Vec<char> = drives.iter().map(|d| d.letter).collect();
        assert_ne!(sampled, before, "cleanup forces a re-read");
        assert_eq!(actual, expected);
    }

    #[test]
    fn stats_session_tab_switch_sort_toggle_and_pause_work() {
        let mut runtime = WidgetRuntime {
            cpu_pct: 22,
            gpu_pct: 5,
            ram_pct: 52,
            gpu_samples: 4,
            gpu_misses: 0,
            gpu_temp_c: Some(55),
            ..Default::default()
        };
        for v in [0.19_f32, 0.22, 0.44, 0.68, 0.14] {
            runtime.stats.cpu_history.push(v);
            runtime.stats.gpu_history.push(v * 0.5);
            runtime.stats.ram_history.push(0.52);
        }
        if let Ok(mut top) = runtime.stats_top.lock() {
            top.push(TopProcessRow {
                name: "alpha".to_owned(),
                bytes: 1_000_000_000,
                cpu_percent: Some(1.4),
                gpu_percent: Some(0.0),
                ..TopProcessRow::default()
            });
            top.push(TopProcessRow {
                name: "beta".to_owned(),
                bytes: 5_000_000_000,
                cpu_percent: Some(3.2),
                gpu_percent: Some(12.5),
                ..TopProcessRow::default()
            });
        }
        let settings = DockSettings::default();
        let mut session = StatsFlyoutSession::new(false, StatsProcessSort::Memory);

        // Initial CPU tab shows 3 metric tabs (GPU is visible) and Memory-sorted table.
        let spec = runtime.build_stats_spec_with_session(&session, &settings, true);
        let tab_count = spec.blocks.iter().find_map(|b| match b {
            FlyoutBlock::MetricTabs(tabs) => Some(tabs.len()),
            _ => None,
        });
        assert_eq!(tab_count, Some(3));

        // Switch to GPU tab.
        let _ = handle_stats_flyout_event(
            &mut runtime,
            &mut session,
            LiveEvent::Click(STATS_TAB_GPU),
            &settings,
            true,
        );
        assert_eq!(session.active_tab, StatsMetricTab::Gpu);

        // Bidirectional sort toggle on Name starts ascending, then flips descending.
        let _ = handle_stats_flyout_event(
            &mut runtime,
            &mut session,
            LiveEvent::Click(STATS_SORT_NAME),
            &settings,
            true,
        );
        assert_eq!(session.sort, StatsProcessSort::Name);
        assert!(session.sort_ascending);
        let _ = handle_stats_flyout_event(
            &mut runtime,
            &mut session,
            LiveEvent::Click(STATS_SORT_NAME),
            &settings,
            true,
        );
        assert!(!session.sort_ascending);

        // Pause freezes samples; resume unfreezes.
        let _ = handle_stats_flyout_event(
            &mut runtime,
            &mut session,
            LiveEvent::Click(STATS_ACTION_PAUSE),
            &settings,
            true,
        );
        assert!(session.paused);
        assert!(session.frozen_samples.is_some());
        let _ = handle_stats_flyout_event(
            &mut runtime,
            &mut session,
            LiveEvent::Click(STATS_ACTION_PAUSE),
            &settings,
            true,
        );
        assert!(!session.paused);
        assert!(session.frozen_samples.is_none());
    }

    #[test]
    fn stats_hides_gpu_tab_when_hardware_provider_unavailable() {
        let runtime = WidgetRuntime::default();
        let session = StatsFlyoutSession::default();
        let spec = runtime.build_stats_spec_with_session(&session, &DockSettings::default(), true);
        assert_eq!(spec.width_dips, STATS_FLYOUT_WIDTH_DIPS);
        let tabs = spec.blocks.iter().find_map(|b| match b {
            FlyoutBlock::MetricTabs(tabs) => Some(tabs),
            _ => None,
        });
        assert_eq!(tabs.map(Vec::len), Some(2));
    }

    #[test]
    fn network_totals_distinguish_zero_from_an_unavailable_sample() {
        let mut runtime = WidgetRuntime::default();
        let settings = DockSettings::default();
        runtime.net.tx_bps = Some(0);
        runtime.net.session_rx = Some(100);
        runtime.net.session_tx = Some(0);
        let spec = runtime.build_netspeed_gallery_spec(&settings, false);
        let FlyoutBlock::TrafficSplit { left, right } = &spec.blocks[1] else {
            panic!()
        };
        assert_eq!(left.total, "");
        assert_eq!(
            right.total,
            loc::t(loc::Key::NetworkSentTotal.arg(&telemetry::format_bytes(0)))
        );
        assert!(matches!(runtime.chip_spec("netspeed", &settings, false),
            WidgetChipSpec::NetSpeed { down, up, .. } if down == "–" && up == right.speed));
    }

    #[test]
    fn netspeed_gallery_spec_contains_header_traffic_split_and_connection() {
        let mut runtime = WidgetRuntime::default();
        runtime.net.rx_bps = Some(347);
        runtime.net.tx_bps = Some(146);
        runtime.net.session_rx = Some(545 * 1024);
        runtime.net.session_tx = Some(6_186_598);
        runtime.net.adapter_name = "Ethernet 2".to_owned();
        let settings = DockSettings::default();
        let spec = runtime.build_netspeed_gallery_spec(&settings, true);
        let WidgetChipSpec::NetSpeed { down, up, .. } =
            runtime.chip_spec("netspeed", &settings, true)
        else {
            panic!()
        };
        assert!(
            matches!(&spec.blocks[1], FlyoutBlock::TrafficSplit {left,right} if left.speed == down && right.speed == up && left.samples.is_empty() && right.samples.is_empty())
        );
        assert_eq!(spec.width_dips, TEAM_A_FLYOUT_WIDTH_DIPS);
        assert_eq!(spec.blocks.len(), 4);
        assert!(matches!(spec.blocks[0], FlyoutBlock::PanelHeader { .. }));
        assert!(matches!(spec.blocks[1], FlyoutBlock::TrafficSplit { .. }));
        assert!(matches!(spec.blocks[2], FlyoutBlock::Spacer(_)));
        assert!(matches!(
            &spec.blocks[3],
            FlyoutBlock::StatRow { value, .. } if value == "Ethernet 2"
        ));
    }

    #[test]
    fn storage_cleanup_state_machine_requires_explicit_confirmation() {
        let drives = vec![
            telemetry::DriveSpace {
                letter: 'C',
                free_gb: 331.0,
                total_gb: 930.0,
            },
            telemetry::DriveSpace {
                letter: 'D',
                free_gb: 152.0,
                total_gb: 477.0,
            },
        ];
        let mut state = StorageFlyoutState::new(drives);
        assert_eq!(state.phase, StorageCleanupPhase::Collapsed);

        // Clicking cleanup on unscanned drive starts scan (never auto-scans on open).
        assert_eq!(
            apply_storage_click(&mut state, STORAGE_TOGGLE_CLEANUP),
            StorageEffect::ScanDrive('C')
        );
        assert_eq!(state.phase, StorageCleanupPhase::Scanning);

        // Simulate completed scan without touching real disk.
        state.scans.insert(
            'C',
            vec![
                telemetry::CleanupCategory {
                    kind: telemetry::CleanupCategoryKind::TempFiles,
                    bytes: 3_489_660_928,
                    file_count: 140,
                },
                telemetry::CleanupCategory {
                    kind: telemetry::CleanupCategoryKind::RecycleBin,
                    bytes: 1_567_663_063,
                    file_count: 28,
                },
            ],
        );
        state.phase = StorageCleanupPhase::Checklist;

        // Review clean does nothing while 0 boxes are checked.
        assert_eq!(
            apply_storage_click(&mut state, STORAGE_REVIEW_CLEAN),
            StorageEffect::None
        );
        assert_eq!(state.phase, StorageCleanupPhase::Checklist);

        // Check first category -> Review enters Confirm (no deletion yet!).
        assert_eq!(
            apply_storage_click(&mut state, STORAGE_CHECK_BASE),
            StorageEffect::None
        );
        assert_eq!(
            apply_storage_click(&mut state, STORAGE_REVIEW_CLEAN),
            StorageEffect::None
        );
        assert_eq!(state.phase, StorageCleanupPhase::Confirm);

        // Cancel returns to Checklist preserving selection.
        assert_eq!(
            apply_storage_click(&mut state, STORAGE_CANCEL_CONFIRM),
            StorageEffect::None
        );
        assert_eq!(state.phase, StorageCleanupPhase::Checklist);
        assert!(
            state
                .checked
                .contains(&telemetry::CleanupCategoryKind::TempFiles)
        );

        // Re-enter Confirm and explicitly confirm -> returns CleanDrive effect.
        assert_eq!(
            apply_storage_click(&mut state, STORAGE_CONFIRM_CLEAN),
            StorageEffect::None
        );
        let _ = apply_storage_click(&mut state, STORAGE_REVIEW_CLEAN);
        let mut switched = state.clone();
        switched.selected_drive_idx = 1;
        switched.scans.insert('D', state.scans[&'C'].clone());
        assert_eq!(
            apply_storage_click(&mut switched, STORAGE_CONFIRM_CLEAN),
            StorageEffect::None
        );
        let mut changed = state.clone();
        changed
            .checked
            .insert(telemetry::CleanupCategoryKind::RecycleBin);
        assert_eq!(
            apply_storage_click(&mut changed, STORAGE_CONFIRM_CLEAN),
            StorageEffect::None
        );
        assert_eq!(
            apply_storage_click(&mut state, STORAGE_CONFIRM_CLEAN),
            StorageEffect::CleanDrive('C', vec![telemetry::CleanupCategoryKind::TempFiles])
        );
        assert_eq!(state.phase, StorageCleanupPhase::Cleaning);
        assert_eq!(
            apply_storage_click(&mut state, STORAGE_CONFIRM_CLEAN),
            StorageEffect::None
        );

        // Clicking a drive row emits OpenDrive without modifying cleanup state.
        assert_eq!(
            apply_storage_click(&mut state, STORAGE_DRIVE_BASE + 1),
            StorageEffect::OpenDrive('D')
        );
    }

    /// Native offscreen PNG dump harness for Team A (`stats`, `netspeed`, `storage`)
    /// using Turkish comparable fixtures matching the gallery HTML at equal width (380 DIP).
    /// Performs zero real filesystem deletions.
    #[test]
    #[ignore = "offscreen review PNG dump; mutates global locale: run explicitly with --ignored and OPENTASKBAR_TEAM_A_PNG_DIR"]
    fn dump_team_a_flyout_review_pngs() {
        let Some(out_dir) = std::env::var_os("OPENTASKBAR_TEAM_A_PNG_DIR") else {
            return;
        };
        let out_dir = std::path::PathBuf::from(out_dir);
        let prev_lang = loc::language().to_owned();
        loc::set_language("tr-TR");

        let settings = DockSettings::default();
        let mut runtime = WidgetRuntime {
            cpu_pct: 14,
            gpu_pct: 4,
            ram_pct: 52,
            gpu_samples: 6,
            gpu_misses: 0,
            gpu_temp_c: Some(55),
            gpu_engine_name: "3D".to_owned(),
            ..Default::default()
        };
        let cpu_src = [
            19, 22, 16, 14, 18, 28, 44, 31, 20, 17, 19, 24, 16, 21, 29, 26, 43, 68, 45, 33, 22, 26,
            19, 24, 16, 15, 21, 28, 19, 14, 12,
        ];
        let gpu_src = [
            4, 4, 6, 8, 5, 3, 4, 4, 6, 12, 32, 29, 25, 30, 36, 34, 45, 43, 42, 33, 10, 8, 7, 5, 6,
            4, 3, 4, 5, 4, 3,
        ];
        let ram_src = [
            52, 52, 51, 52, 56, 56, 56, 55, 56, 55, 54, 54, 55, 55, 55, 56, 58, 61, 64, 65, 65, 66,
            66, 65, 64, 64, 63, 63, 62, 63, 63,
        ];
        runtime.cpu_pct = cpu_src[30];
        runtime.gpu_pct = gpu_src[30];
        runtime.ram_pct = ram_src[30];
        for i in 0..cpu_src.len() {
            runtime.stats.cpu_history.push(cpu_src[i] as f32 / 100.0);
            runtime.stats.gpu_history.push(gpu_src[i] as f32 / 100.0);
            runtime.stats.ram_history.push(ram_src[i] as f32 / 100.0);
        }
        mod process_icons {
            include!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/support/process_icons.rs"
            ));
        }
        let mut icons = process_icons::review_icons(7);
        let review_rows = [
            ("Browser", 7_480_000_000u64, 1.4f32, 31.2f32),
            ("Code Editor", 5_160_000_000, 3.2, 4.8),
            ("Analyzer", 4_650_000_000, 2.8, 0.0),
            ("Language Server", 2_190_000_000, 0.6, 0.4),
            ("Game Client", 1_060_000_000, 0.0, 62.7),
            ("Chat App", 946_000_000, 1.1, 2.6),
            ("Music Player", 384_000_000, 0.5, 0.0),
        ];
        if let Ok(mut top) = runtime.stats_top.lock() {
            for (name, bytes, cpu, gpu) in review_rows {
                top.push(TopProcessRow {
                    name: name.to_owned(),
                    icon: icons.next(),
                    bytes,
                    cpu_percent: Some(cpu),
                    gpu_percent: Some(gpu),
                });
            }
        }

        let mut stats_session = StatsFlyoutSession::new(false, StatsProcessSort::Memory);
        let mut stats_cpu = runtime.build_stats_spec_with_session(&stats_session, &settings, true);
        // The review series spans one minute with a reading every two seconds.
        for block in &mut stats_cpu.blocks {
            if let FlyoutBlock::InteractiveAreaPlot {
                sample_step_secs, ..
            } = block
            {
                *sample_step_secs = 2;
            }
        }
        let _ = opentaskbar_ui::flyout::render_spec_to_png_file(
            &stats_cpu,
            true,
            1.0,
            None,
            &out_dir.join("stats-cpu.png"),
        );
        let _ = opentaskbar_ui::flyout::render_spec_to_png_file(
            &stats_cpu,
            true,
            1.0,
            Some((175.0, 200.0)),
            &out_dir.join("stats-hover.png"),
        );
        stats_session.select_tab(StatsMetricTab::Gpu);
        let stats_gpu = runtime.build_stats_spec_with_session(&stats_session, &settings, true);
        let _ = opentaskbar_ui::flyout::render_spec_to_png_file(
            &stats_gpu,
            true,
            1.0,
            None,
            &out_dir.join("stats-gpu.png"),
        );
        stats_session.select_tab(StatsMetricTab::Ram);
        let stats_ram = runtime.build_stats_spec_with_session(&stats_session, &settings, true);
        let _ = opentaskbar_ui::flyout::render_spec_to_png_file(
            &stats_ram,
            true,
            1.0,
            None,
            &out_dir.join("stats-ram.png"),
        );

        // Network traffic fixture.
        runtime.net.rx_bps = Some(347);
        runtime.net.tx_bps = Some(146);
        runtime.net.session_rx = Some(545 * 1024);
        runtime.net.session_tx = Some(6_186_598);
        runtime.net.adapter_name = "Ethernet 2".to_owned();
        runtime.net_down_history = [8, 42, 59, 5, 16, 5, 15, 6, 6, 5].into_iter().collect();
        runtime.net_up_history = [7, 42, 59, 5, 5, 5, 5, 5, 5, 5].into_iter().collect();
        let net_spec = runtime.build_netspeed_gallery_spec(&DockSettings::default(), true);
        let _ = opentaskbar_ui::flyout::render_spec_to_png_file(
            &net_spec,
            true,
            1.0,
            None,
            &out_dir.join("netspeed.png"),
        );

        // Storage fixtures (collapsed, checklist, confirm, done), zero disk writes/deletes.
        let mut storage = StorageFlyoutState::new(vec![
            telemetry::DriveSpace {
                letter: 'C',
                free_gb: 331.0,
                total_gb: 930.0,
            },
            telemetry::DriveSpace {
                letter: 'D',
                free_gb: 152.0,
                total_gb: 477.0,
            },
        ]);
        storage.media_types.insert('C', "NVMe SSD".to_owned());
        storage.media_types.insert('D', "SSD".to_owned());
        storage.scans.insert(
            'C',
            vec![
                telemetry::CleanupCategory {
                    kind: telemetry::CleanupCategoryKind::TempFiles,
                    bytes: 3_489_660_928,
                    file_count: 142,
                },
                telemetry::CleanupCategory {
                    kind: telemetry::CleanupCategoryKind::CrashDumps,
                    bytes: 1_954_210_000,
                    file_count: 12,
                },
                telemetry::CleanupCategory {
                    kind: telemetry::CleanupCategoryKind::ThumbnailCache,
                    bytes: 356_515_840,
                    file_count: 18,
                },
                telemetry::CleanupCategory {
                    kind: telemetry::CleanupCategoryKind::RecycleBin,
                    bytes: 1_567_663_063,
                    file_count: 24,
                },
            ],
        );
        storage.scans.insert(
            'D',
            vec![
                telemetry::CleanupCategory {
                    kind: telemetry::CleanupCategoryKind::TempFiles,
                    bytes: 786_432_000,
                    file_count: 45,
                },
                telemetry::CleanupCategory {
                    kind: telemetry::CleanupCategoryKind::RecycleBin,
                    bytes: 2_254_857_830,
                    file_count: 19,
                },
            ],
        );
        let _ = opentaskbar_ui::flyout::render_spec_to_png_file(
            &build_storage_gallery_spec(&storage, true),
            true,
            1.0,
            None,
            &out_dir.join("storage-collapsed.png"),
        );

        storage.phase = StorageCleanupPhase::Checklist;
        storage
            .checked
            .insert(telemetry::CleanupCategoryKind::TempFiles);
        storage
            .checked
            .insert(telemetry::CleanupCategoryKind::RecycleBin);
        let _ = opentaskbar_ui::flyout::render_spec_to_png_file(
            &build_storage_gallery_spec(&storage, true),
            true,
            1.0,
            None,
            &out_dir.join("storage-cleanup-list.png"),
        );

        storage.phase = StorageCleanupPhase::Confirm;
        let _ = opentaskbar_ui::flyout::render_spec_to_png_file(
            &build_storage_gallery_spec(&storage, true),
            true,
            1.0,
            None,
            &out_dir.join("storage-cleanup-confirm.png"),
        );

        storage.drives[0].free_gb += 4.71;
        if let Some(cats) = storage.scans.get_mut(&'C') {
            cats.retain(|c| {
                !matches!(
                    c.kind,
                    telemetry::CleanupCategoryKind::TempFiles
                        | telemetry::CleanupCategoryKind::RecycleBin
                )
            });
        }
        storage.checked.clear();
        storage.phase = StorageCleanupPhase::Done {
            drive: 'C',
            freed_bytes: 5_057_323_991,
            skipped_files: 0,
        };
        let _ = opentaskbar_ui::flyout::render_spec_to_png_file(
            &build_storage_gallery_spec(&storage, true),
            true,
            1.0,
            None,
            &out_dir.join("storage-cleanup-done.png"),
        );

        loc::set_language(&prev_lang);
    }
}
