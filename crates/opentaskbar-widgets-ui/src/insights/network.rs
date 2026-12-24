//! Daily usage and latency rows of the network flyout.

use std::borrow::Cow;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use opentaskbar_core::i18n as loc;
use opentaskbar_core::settings::{DockSettings, WidgetInsight};
use opentaskbar_ui::flyout::FlyoutBlock;
use opentaskbar_widgets::insights::network::{
    DailyUsageLog, LatencyStatus, LatencyTarget, LatencyTracker, LocalDay, SessionDeltaTracker,
    USAGE_WINDOW_DAYS, run_latency_probe,
};

use crate::WidgetRuntime;
use crate::format_percent;
use crate::insights::{PollContext, heading};
use crate::local_store::{JsonDocument, JsonFile, data_path};
use crate::telemetry;

const USAGE_FILE_NAME: &str = "network-usage.json";
const USAGE_SAVE_INTERVAL: Duration = Duration::from_secs(60);

#[derive(Default)]
struct UsageDoc(DailyUsageLog);

impl JsonDocument for UsageDoc {
    fn to_json(&self) -> String {
        self.0.to_json()
    }

    fn from_json(text: &str) -> Option<Self> {
        DailyUsageLog::from_json(text).map(Self)
    }
}

#[derive(Default)]
struct UsageState {
    file: Option<JsonFile<UsageDoc>>,
    tracker: SessionDeltaTracker,
    dirty: bool,
    last_day: Option<LocalDay>,
    last_save: Option<Instant>,
}

/// Shared network insight state across all dock runtimes.
#[derive(Default)]
pub struct State {
    usage: Mutex<UsageState>,
    latency: Arc<Mutex<LatencyTracker>>,
}

/// Releases the single-flight latency claim if the background worker unwinds.
struct LatencyFlightGuard {
    tracker: Arc<Mutex<LatencyTracker>>,
    finished: bool,
}

impl Drop for LatencyFlightGuard {
    fn drop(&mut self) {
        if !self.finished {
            let mut guard = self.tracker.lock().unwrap_or_else(PoisonError::into_inner);
            guard.abort_probe();
        }
    }
}

pub(super) fn poll(rt: &mut WidgetRuntime, settings: &DockSettings, context: PollContext) {
    if !rt.insights.live {
        return;
    }
    if !WidgetRuntime::insight_active(settings, WidgetInsight::NetDailyUsage, "netspeed") {
        // Traffic while the setting is off must not be added when it returns.
        rt.insights
            .network
            .usage
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .tracker = SessionDeltaTracker::default();
        return;
    }

    let today = LocalDay::today();
    let sample_generation = rt.net.sample_generation;
    let session_rx = rt.net.session_rx;
    let session_tx = rt.net.session_tx;

    let mut guard = rt
        .insights
        .network
        .usage
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let state = &mut *guard;
    let day_changed = state.last_day.is_some_and(|prev| prev != today);
    state.last_day = Some(today);

    let (drx, dtx) = state
        .tracker
        .update(sample_generation, session_rx, session_tx);

    let file = state
        .file
        .get_or_insert_with(|| JsonFile::new(data_path(USAGE_FILE_NAME)));
    if file.get().0.record_delta(today, drx, dtx) {
        state.dirty = true;
    }

    let save_due = state.dirty
        && (day_changed
            || state
                .last_save
                .is_none_or(|at| context.now.saturating_duration_since(at) >= USAGE_SAVE_INTERVAL));
    if save_due {
        file.save_background();
        state.dirty = false;
        state.last_save = Some(context.now);
    }
    drop(guard);
}

pub(super) fn poll_open(rt: &mut WidgetRuntime, settings: &DockSettings, now: Instant) {
    if !rt.insights.live
        || !WidgetRuntime::insight_active(settings, WidgetInsight::NetLatency, "netspeed")
    {
        return;
    }

    let target = LatencyTarget::from_setting(settings.latency_target());
    let latency = Arc::clone(&rt.insights.network.latency);
    let job = {
        let mut guard = latency.lock().unwrap_or_else(PoisonError::into_inner);
        guard.set_target(target);
        guard.begin_probe(now)
    };
    let Some((generation, target)) = job else {
        return;
    };

    let worker_latency = Arc::clone(&latency);
    let submitted = telemetry::spawn_named(
        "otb-net-latency".to_owned(),
        Box::new(move || {
            let mut flight = LatencyFlightGuard {
                tracker: Arc::clone(&worker_latency),
                finished: false,
            };
            let outcome = run_latency_probe(&target);
            let mut guard = worker_latency
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            guard.finish_probe(generation, outcome);
            drop(guard);
            flight.finished = true;
        }),
    );
    if submitted.is_err() {
        let mut guard = latency.lock().unwrap_or_else(PoisonError::into_inner);
        guard.abort_probe();
    }
}

fn format_usage_pair(rx_bytes: u64, tx_bytes: u64) -> String {
    format!(
        "↓ {} · ↑ {}",
        telemetry::format_bytes(rx_bytes),
        telemetry::format_bytes(tx_bytes)
    )
}

pub(super) fn blocks(
    rt: &WidgetRuntime,
    settings: &DockSettings,
    _is_dark: bool,
) -> Vec<FlyoutBlock> {
    let show_usage = settings.insight_enabled(WidgetInsight::NetDailyUsage);
    let show_latency = settings.insight_enabled(WidgetInsight::NetLatency);
    if !show_usage && !show_latency {
        return Vec::new();
    }

    let mut out = Vec::new();

    if show_usage {
        let today = LocalDay::today();
        let (today_rx, today_tx, week_rx, week_tx) = {
            let state = rt
                .insights
                .network
                .usage
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if let Some(doc) = state.file.as_ref().and_then(JsonFile::loaded) {
                let (tr, tt) = doc.0.for_day(today);
                let (wr, wt) = doc.0.sum_last_days(today, USAGE_WINDOW_DAYS);
                (tr, tt, wr, wt)
            } else {
                (0, 0, 0, 0)
            }
        };
        out.push(heading(loc::Key::NetSpeedDailyUsage));
        out.push(FlyoutBlock::StatRow {
            label: Cow::Borrowed(loc::t(loc::Key::NetSpeedUsageToday)),
            value: format_usage_pair(today_rx, today_tx),
        });
        out.push(FlyoutBlock::StatRow {
            label: Cow::Owned(loc::t(
                loc::Key::NetSpeedUsageLastDays.arg(&USAGE_WINDOW_DAYS.to_string()),
            )),
            value: format_usage_pair(week_rx, week_tx),
        });
        out.push(FlyoutBlock::Note(Cow::Borrowed(loc::t(
            loc::Key::NetSpeedUsageNote,
        ))));
    }

    if show_latency {
        let (status, loss) = {
            let guard = rt
                .insights
                .network
                .latency
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            (guard.status(), guard.packet_loss_percent())
        };
        let ping_value = match status {
            LatencyStatus::Measuring => loc::t(loc::Key::StorageThroughputMeasuring).to_owned(),
            LatencyStatus::TargetUnavailable => loc::t(loc::Key::SystemDataUnavailable).to_owned(),
            LatencyStatus::NoReply => loc::t(loc::Key::NetSpeedPingUnavailable).to_owned(),
            LatencyStatus::Value { rtt_ms } => {
                loc::t(loc::Key::NetSpeedPingValue.arg(&rtt_ms.to_string()))
            }
        };
        let loss_value = match loss {
            Some(pct) => format_percent(pct),
            None => match status {
                LatencyStatus::Measuring => loc::t(loc::Key::StorageThroughputMeasuring).to_owned(),
                _ => loc::t(loc::Key::SystemDataUnavailable).to_owned(),
            },
        };
        out.push(heading(loc::Key::NetSpeedLatencyCheck));
        out.push(FlyoutBlock::StatRow {
            label: Cow::Borrowed(loc::t(loc::Key::NetSpeedPing)),
            value: ping_value,
        });
        out.push(FlyoutBlock::StatRow {
            label: Cow::Borrowed(loc::t(loc::Key::NetSpeedPacketLoss)),
            value: loss_value,
        });
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_network_insights_emit_no_blocks() {
        let rt = WidgetRuntime::default();
        let settings = DockSettings::default();
        assert_eq!(blocks(&rt, &settings, true), Vec::<FlyoutBlock>::new());
    }

    #[test]
    fn preview_mode_never_starts_latency_probe_or_opens_usage_file() {
        let mut rt = WidgetRuntime::default();
        let mut settings = DockSettings::default();
        settings.set_insight_enabled(WidgetInsight::NetDailyUsage, true);
        settings.set_insight_enabled(WidgetInsight::NetLatency, true);
        let now = Instant::now();
        poll(
            &mut rt,
            &settings,
            PollContext {
                now,
                remote_allowed: true,
            },
        );
        poll_open(&mut rt, &settings, now);
        assert!(rt.insights.network.usage.lock().unwrap().file.is_none());
        assert_eq!(
            rt.insights.network.latency.lock().unwrap().status(),
            LatencyStatus::Measuring
        );
    }

    #[test]
    fn latency_blocks_reflect_measuring_unavailable_no_reply_and_value() {
        let rt = WidgetRuntime::default();
        let mut settings = DockSettings::default();
        settings.set_insight_enabled(WidgetInsight::NetLatency, true);

        let initial = blocks(&rt, &settings, true);
        assert_eq!(initial.len(), 3);
        assert_eq!(
            initial[1],
            FlyoutBlock::StatRow {
                label: Cow::Borrowed(loc::t(loc::Key::NetSpeedPing)),
                value: loc::t(loc::Key::StorageThroughputMeasuring).to_owned(),
            }
        );

        {
            let mut guard = rt.insights.network.latency.lock().unwrap();
            let (g, _) = guard.begin_probe(Instant::now()).unwrap();
            guard.finish_probe(
                g,
                opentaskbar_widgets::insights::network::PingProbeOutcome::NoReply,
            );
        }
        let no_reply = blocks(&rt, &settings, true);
        assert_eq!(
            no_reply[1],
            FlyoutBlock::StatRow {
                label: Cow::Borrowed(loc::t(loc::Key::NetSpeedPing)),
                value: loc::t(loc::Key::NetSpeedPingUnavailable).to_owned(),
            }
        );
        assert_eq!(
            no_reply[2],
            FlyoutBlock::StatRow {
                label: Cow::Borrowed(loc::t(loc::Key::NetSpeedPacketLoss)),
                value: format_percent(100),
            }
        );
    }
}
