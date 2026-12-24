//! Disk health and throughput of the storage flyout.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use opentaskbar_core::i18n as loc;
use opentaskbar_core::settings::{DockSettings, WidgetInsight};
use opentaskbar_ui::flyout::{FlyoutBlock, LiveUpdateHandle};
use opentaskbar_widgets::insights::storage::{
    DiskHealth, DriveThroughput, HEALTH_CACHE_TTL, MAX_TRACKED_DRIVES,
    THROUGHPUT_POLL_MIN_INTERVAL, ThroughputBaseline, compute_throughput, sample_drives_counters,
    sample_drives_health,
};
use opentaskbar_widgets::telemetry;

use crate::WidgetRuntime;

#[derive(Default)]
struct InnerState {
    live_handle: Option<LiveUpdateHandle>,
    in_flight: bool,
    generation: u64,
    last_throughput_poll: Option<Instant>,
    baselines: HashMap<char, ThroughputBaseline>,
    throughput: HashMap<char, DriveThroughput>,
    health_checked_at: Option<Instant>,
    health: HashMap<char, DiskHealth>,
}

#[derive(Default)]
pub struct State {
    inner: Mutex<InnerState>,
}

/// Clears `in_flight` even if the background sampling job unwinds.
struct FlightGuard {
    insights: Arc<crate::insights::InsightState>,
}

impl Drop for FlightGuard {
    fn drop(&mut self) {
        let mut guard = self
            .insights
            .storage
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.in_flight = false;
    }
}

fn fixed_drive_letters(rt: &WidgetRuntime) -> Vec<char> {
    let snapshot = rt.poll_snapshot();
    snapshot
        .fixed_drives()
        .iter()
        .map(|d| d.letter.to_ascii_uppercase())
        .take(MAX_TRACKED_DRIVES)
        .collect()
}

pub(super) fn poll_open(rt: &mut WidgetRuntime, settings: &DockSettings, now: Instant) {
    if !rt.insights.live {
        return;
    }
    let throughput_on = settings.insight_enabled(WidgetInsight::StorageThroughput);
    let health_on = settings.insight_enabled(WidgetInsight::StorageHealth);
    if !throughput_on && !health_on {
        return;
    }

    let drives = fixed_drive_letters(rt);
    if drives.is_empty() {
        return;
    }

    let (handle, generation, need_throughput, need_health) = {
        let mut guard = rt
            .insights
            .storage
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(handle) = guard
            .live_handle
            .as_ref()
            .filter(|h| !h.is_closed())
            .cloned()
        else {
            return;
        };
        if guard.in_flight {
            return;
        }
        let need_throughput = throughput_on
            && guard
                .last_throughput_poll
                .is_none_or(|at| now.saturating_duration_since(at) >= THROUGHPUT_POLL_MIN_INTERVAL);
        let need_health = health_on
            && (guard
                .health_checked_at
                .is_none_or(|at| now.saturating_duration_since(at) >= HEALTH_CACHE_TTL)
                || drives.iter().any(|d| !guard.health.contains_key(d)));
        if !need_throughput && !need_health {
            return;
        }
        guard.in_flight = true;
        if need_throughput {
            guard.last_throughput_poll = Some(now);
        }
        (handle, guard.generation, need_throughput, need_health)
    };

    let insights = Arc::clone(&rt.insights);
    let worker_insights = Arc::clone(&insights);
    let spawned = telemetry::spawn_named(
        "opentaskbar-storage-insights".to_owned(),
        Box::new(move || {
            let _flight = FlightGuard {
                insights: Arc::clone(&worker_insights),
            };
            let counters = need_throughput.then(|| sample_drives_counters(&drives));
            let health = need_health.then(|| sample_drives_health(&drives));
            let sampled_at = Instant::now();

            {
                let mut guard = worker_insights
                    .storage
                    .inner
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if let Some(health_rows) = health {
                    guard.health.clear();
                    for (letter, status) in health_rows {
                        guard.health.insert(letter, status);
                    }
                    guard.health_checked_at = Some(sampled_at);
                }
                if let Some(counter_rows) = counters
                    && guard.generation == generation
                {
                    let mut next_baselines = HashMap::with_capacity(counter_rows.len());
                    let mut next_throughput = HashMap::with_capacity(counter_rows.len());
                    for (letter, reading) in counter_rows {
                        let prev = guard.baselines.get(&letter).copied();
                        let (next_base, state) = compute_throughput(prev, reading, sampled_at);
                        if let Some(base) = next_base {
                            next_baselines.insert(letter, base);
                        }
                        next_throughput.insert(letter, state);
                    }
                    guard.baselines = next_baselines;
                    guard.throughput = next_throughput;
                }
            }

            if !handle.is_closed() {
                handle.notify();
            }
        }),
    );

    if spawned.is_err() {
        let mut guard = insights
            .storage
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.in_flight = false;
    }
}

pub(super) fn blocks(
    rt: &WidgetRuntime,
    settings: &DockSettings,
    _is_dark: bool,
) -> Vec<FlyoutBlock> {
    let throughput_on = settings.insight_enabled(WidgetInsight::StorageThroughput);
    let health_on = settings.insight_enabled(WidgetInsight::StorageHealth);
    if !throughput_on && !health_on {
        return Vec::new();
    }

    let drives = fixed_drive_letters(rt);
    if drives.is_empty() {
        return Vec::new();
    }

    let (throughput_map, health_map) = {
        let guard = rt
            .insights
            .storage
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (guard.throughput.clone(), guard.health.clone())
    };

    let mut out = Vec::new();
    if throughput_on {
        out.extend(build_throughput_blocks(&drives, &throughput_map));
    }
    if health_on {
        out.extend(build_health_blocks(&drives, &health_map));
    }
    out
}

/// Stores the handle that repaints the storage flyout when a sample is ready.
pub(crate) fn attach_live_handle(rt: &WidgetRuntime, handle: LiveUpdateHandle) {
    let mut guard = rt
        .insights
        .storage
        .inner
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard.live_handle = Some(handle);
    guard.generation = guard.generation.wrapping_add(1);
    guard.last_throughput_poll = None;
    guard.baselines.clear();
    guard.throughput.clear();
}

fn format_throughput_value(state: DriveThroughput) -> String {
    match state {
        DriveThroughput::Measuring => loc::t(loc::Key::StorageThroughputMeasuring).to_owned(),
        DriveThroughput::Unavailable => loc::t(loc::Key::StorageThroughputUnavailable).to_owned(),
        DriveThroughput::Ready {
            read_bps,
            write_bps,
        } => format!(
            "{} {} · {} {}",
            loc::t(loc::Key::StorageReadSpeed),
            telemetry::format_speed(read_bps),
            loc::t(loc::Key::StorageWriteSpeed),
            telemetry::format_speed(write_bps),
        ),
    }
}

fn format_health_value(health: DiskHealth) -> String {
    match health {
        DiskHealth::Good { wear_percent } => {
            let status = loc::t(loc::Key::StorageHealthGood);
            format_health_with_wear(status, wear_percent)
        }
        DiskHealth::Warning { wear_percent } => {
            let status = loc::t(loc::Key::StorageHealthWarning);
            format_health_with_wear(status, wear_percent)
        }
        DiskHealth::Unavailable => loc::t(loc::Key::StorageHealthUnavailable).to_owned(),
    }
}

fn format_health_with_wear(status: &str, wear_percent: Option<u8>) -> String {
    match wear_percent {
        Some(pct) => {
            let pct_text = crate::format_percent(u32::from(pct.min(100)));
            let wear = loc::t(loc::Key::StorageHealthWear.arg(&pct_text));
            format!("{status} · {wear}")
        }
        None => status.to_owned(),
    }
}

fn build_throughput_blocks(
    drives: &[char],
    readings: &HashMap<char, DriveThroughput>,
) -> Vec<FlyoutBlock> {
    let mut blocks = Vec::with_capacity(drives.len() + 1);
    blocks.push(super::heading(loc::Key::StorageLiveThroughput));
    for &letter in drives.iter().take(MAX_TRACKED_DRIVES) {
        let state = readings
            .get(&letter)
            .copied()
            .unwrap_or(DriveThroughput::Measuring);
        blocks.push(FlyoutBlock::StatRow {
            label: Cow::Owned(format!("{letter}:")),
            value: format_throughput_value(state),
        });
    }
    blocks
}

fn build_health_blocks(drives: &[char], readings: &HashMap<char, DiskHealth>) -> Vec<FlyoutBlock> {
    let mut blocks = Vec::with_capacity(drives.len() + 1);
    blocks.push(super::heading(loc::Key::StorageDiskHealth));
    for &letter in drives.iter().take(MAX_TRACKED_DRIVES) {
        // No entry means the first query has not finished, which says nothing about the disk.
        let value = readings.get(&letter).copied().map_or_else(
            || loc::t(loc::Key::StorageThroughputMeasuring).to_owned(),
            format_health_value,
        );
        blocks.push(FlyoutBlock::StatRow {
            label: Cow::Owned(format!("{letter}:")),
            value,
        });
    }
    blocks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn throughput_blocks_distinguish_measuring_zero_and_unavailable() {
        let mut map = HashMap::new();
        map.insert('C', DriveThroughput::Measuring);
        map.insert(
            'D',
            DriveThroughput::Ready {
                read_bps: 0,
                write_bps: 2_048,
            },
        );
        map.insert('E', DriveThroughput::Unavailable);

        let blocks = build_throughput_blocks(&['C', 'D', 'E'], &map);
        assert_eq!(blocks.len(), 4);
        assert_eq!(
            blocks[0],
            super::super::heading(loc::Key::StorageLiveThroughput)
        );
        assert_eq!(
            blocks[1],
            FlyoutBlock::StatRow {
                label: Cow::Owned("C:".to_owned()),
                value: loc::t(loc::Key::StorageThroughputMeasuring).to_owned(),
            }
        );
        assert_eq!(
            blocks[2],
            FlyoutBlock::StatRow {
                label: Cow::Owned("D:".to_owned()),
                value: format!(
                    "{} 0 B/s · {} 2 KB/s",
                    loc::t(loc::Key::StorageReadSpeed),
                    loc::t(loc::Key::StorageWriteSpeed),
                ),
            }
        );
        assert_eq!(
            blocks[3],
            FlyoutBlock::StatRow {
                label: Cow::Owned("E:".to_owned()),
                value: loc::t(loc::Key::StorageThroughputUnavailable).to_owned(),
            }
        );
    }

    #[test]
    fn health_blocks_render_good_warning_wear_and_unavailable() {
        let mut map = HashMap::new();
        map.insert(
            'C',
            DiskHealth::Good {
                wear_percent: Some(12),
            },
        );
        map.insert('D', DiskHealth::Warning { wear_percent: None });
        map.insert('E', DiskHealth::Unavailable);

        let blocks = build_health_blocks(&['C', 'D', 'E', 'F'], &map);
        assert_eq!(blocks.len(), 5);
        assert_eq!(
            blocks[4],
            FlyoutBlock::StatRow {
                label: Cow::Owned("F:".to_owned()),
                value: loc::t(loc::Key::StorageThroughputMeasuring).to_owned(),
            }
        );
        assert_eq!(
            blocks[0],
            super::super::heading(loc::Key::StorageDiskHealth)
        );
        let expected_wear = loc::t(loc::Key::StorageHealthWear.arg(&crate::format_percent(12)));
        assert_eq!(
            blocks[1],
            FlyoutBlock::StatRow {
                label: Cow::Owned("C:".to_owned()),
                value: format!("{} · {expected_wear}", loc::t(loc::Key::StorageHealthGood)),
            }
        );
        assert_eq!(
            blocks[2],
            FlyoutBlock::StatRow {
                label: Cow::Owned("D:".to_owned()),
                value: loc::t(loc::Key::StorageHealthWarning).to_owned(),
            }
        );
        assert_eq!(
            blocks[3],
            FlyoutBlock::StatRow {
                label: Cow::Owned("E:".to_owned()),
                value: loc::t(loc::Key::StorageHealthUnavailable).to_owned(),
            }
        );
    }

    #[test]
    fn disabled_settings_produce_no_blocks() {
        let rt = WidgetRuntime::default();
        let settings = DockSettings::default();
        assert_eq!(blocks(&rt, &settings, true), Vec::<FlyoutBlock>::new());
    }
}
