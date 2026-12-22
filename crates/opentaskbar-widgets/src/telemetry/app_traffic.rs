//! Per-application network rates and last-hour totals, derived from the
//! cumulative per-process byte counters the elevated network monitor publishes.
//! Processes of one executable (a browser's helpers, for example) count as one
//! application, like the System Stats top-process list.

use std::collections::{HashMap, VecDeque};
use std::time::Instant;

/// Minutes of history behind [`TrafficWindow::LastHour`].
const HOUR_MINUTES: u64 = 60;

/// The application a process belongs to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppIdentity {
    pub name: String,
    pub exe_path: Option<String>,
}

/// What the flyout lists.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TrafficWindow {
    /// Bytes per second over the latest sample.
    #[default]
    Now,
    /// Bytes over the last 60 minutes.
    LastHour,
}

/// One application's traffic in the requested window: bytes per second for
/// [`TrafficWindow::Now`], bytes for [`TrafficWindow::LastHour`].
#[derive(Clone, Debug, PartialEq)]
pub struct AppTrafficRow {
    pub name: String,
    pub exe_path: Option<String>,
    pub received: f64,
    pub sent: f64,
}

struct ProcessCounters {
    app: String,
    received: u64,
    sent: u64,
    exe_path: Option<String>,
}

struct AppTraffic {
    identity: AppIdentity,
    /// Bytes per second over the latest sample.
    rate: (f64, f64),
    /// `(minute, received, sent)` for minutes with traffic, oldest first.
    minutes: VecDeque<(u64, u64, u64)>,
}

impl AppTraffic {
    fn hour_total(&self) -> (u64, u64) {
        self.minutes
            .iter()
            .fold((0, 0), |(rx, tx), &(_, r, s)| (rx + r, tx + s))
    }
}

/// Accumulates per-process samples into per-application traffic.
#[derive(Default)]
pub struct AppTrafficTracker {
    started: Option<Instant>,
    last: Option<Instant>,
    processes: HashMap<u32, ProcessCounters>,
    apps: HashMap<String, AppTraffic>,
}

impl AppTrafficTracker {
    /// Adds one sample of cumulative `(pid, received, sent)` counters taken at
    /// `now`. `identify` names a process the tracker has not seen before. The
    /// first sample only sets the baseline, so traffic from before the dock
    /// started reading is never shown as current.
    pub fn update(
        &mut self,
        now: Instant,
        samples: &[(u32, u64, u64)],
        mut identify: impl FnMut(u32) -> AppIdentity,
    ) {
        let identities: Vec<AppIdentity> =
            samples.iter().map(|&(pid, _, _)| identify(pid)).collect();
        self.update_with_identities(now, samples, &identities);
    }

    /// [`Self::update`] with the process identities already resolved:
    /// `identities[i]` belongs to `samples[i]`. Lets a caller do the expensive
    /// identity lookup off the thread that owns the tracker.
    pub fn update_with_identities(
        &mut self,
        now: Instant,
        samples: &[(u32, u64, u64)],
        identities: &[AppIdentity],
    ) {
        debug_assert_eq!(samples.len(), identities.len());
        let started = *self.started.get_or_insert(now);
        let baseline_only = self.last.is_none();
        let elapsed = self.last.map_or(0.0, |last| {
            now.saturating_duration_since(last).as_secs_f64()
        });
        self.last = Some(now);
        let minute = now.saturating_duration_since(started).as_secs() / 60;

        let mut deltas: HashMap<String, (u64, u64)> = HashMap::new();
        let mut live: HashMap<u32, ProcessCounters> = HashMap::with_capacity(samples.len());
        for (&(pid, received, sent), curr_id) in samples.iter().zip(identities) {
            let (app, delta) = if let Some(previous) = self.processes.remove(&pid) {
                // A counter that went down belongs to a restarted monitor: all of it is new.
                // Also check if the exe_path changed for this PID — if so, treat it as a
                // new application so traffic does not persist toward the old binary.
                let exe_changed = previous
                    .exe_path
                    .is_some_and(|prev_exe| curr_id.exe_path.as_deref() != Some(prev_exe.as_str()));
                let delta = (
                    received.checked_sub(previous.received).unwrap_or(received),
                    sent.checked_sub(previous.sent).unwrap_or(sent),
                );
                let app = if exe_changed {
                    // Remove stale entry from self.apps so the new identity gets a fresh slot.
                    self.apps.remove(&previous.app);
                    // Insert a fresh AppTraffic for the new binary so its traffic
                    // is tracked from this sample onward.
                    self.apps
                        .entry(curr_id.name.to_lowercase())
                        .or_insert_with(|| AppTraffic {
                            identity: curr_id.clone(),
                            rate: (0.0, 0.0),
                            minutes: VecDeque::new(),
                        });
                    // Use the new app name so deltas and the post-loop rate update
                    // apply to the fresh entry rather than the stale one.
                    curr_id.name.to_lowercase()
                } else {
                    previous.app.clone()
                };
                (app, delta)
            } else {
                let app = curr_id.name.to_lowercase();
                self.apps.entry(app.clone()).or_insert_with(|| AppTraffic {
                    identity: curr_id.clone(),
                    rate: (0.0, 0.0),
                    minutes: VecDeque::new(),
                });
                let delta = if baseline_only {
                    (0, 0)
                } else {
                    (received, sent)
                };
                (app, delta)
            };
            let total = deltas.entry(app.clone()).or_default();
            total.0 = total.0.saturating_add(delta.0);
            total.1 = total.1.saturating_add(delta.1);
            live.insert(
                pid,
                ProcessCounters {
                    app: app.clone(),
                    received,
                    sent,
                    exe_path: curr_id.exe_path.clone(),
                },
            );
        }
        self.processes = live;

        let oldest = (minute + 1).saturating_sub(HOUR_MINUTES);
        for (key, app) in &mut self.apps {
            let (received, sent) = deltas.get(key).copied().unwrap_or_default();
            app.rate = if elapsed > 0.0 {
                (received as f64 / elapsed, sent as f64 / elapsed)
            } else {
                (0.0, 0.0)
            };
            if received > 0 || sent > 0 {
                match app.minutes.back_mut() {
                    Some(last) if last.0 == minute => {
                        last.1 = last.1.saturating_add(received);
                        last.2 = last.2.saturating_add(sent);
                    }
                    _ => app.minutes.push_back((minute, received, sent)),
                }
            }
            while app.minutes.front().is_some_and(|&(m, _, _)| m < oldest) {
                app.minutes.pop_front();
            }
        }
        // Forget applications with no running process and no traffic left in the window.
        let running: std::collections::HashSet<&str> =
            self.processes.values().map(|p| p.app.as_str()).collect();
        self.apps
            .retain(|key, app| running.contains(key.as_str()) || !app.minutes.is_empty());
    }

    /// The `limit` busiest applications in `window`, busiest first; idle ones
    /// are left out.
    pub fn rows(&self, window: TrafficWindow, limit: usize) -> Vec<AppTrafficRow> {
        let mut rows: Vec<AppTrafficRow> = self
            .apps
            .values()
            .filter_map(|app| {
                let (received, sent) = match window {
                    TrafficWindow::Now => app.rate,
                    TrafficWindow::LastHour => {
                        let (rx, tx) = app.hour_total();
                        (rx as f64, tx as f64)
                    }
                };
                (received + sent > 0.0).then(|| AppTrafficRow {
                    name: app.identity.name.clone(),
                    exe_path: app.identity.exe_path.clone(),
                    received,
                    sent,
                })
            })
            .collect();
        rows.sort_by(|a, b| {
            (b.received + b.sent)
                .total_cmp(&(a.received + a.sent))
                .then_with(|| a.name.cmp(&b.name))
        });
        rows.truncate(limit);
        rows
    }

    /// Applications with traffic in the latest sample.
    pub fn active_count(&self) -> usize {
        self.apps
            .values()
            .filter(|app| app.rate.0 + app.rate.1 > 0.0)
            .count()
    }
}
