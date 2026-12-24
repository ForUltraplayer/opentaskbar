//! Quota forecast and provider comparison rows of the AI detail card.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use opentaskbar_core::i18n as loc;
use opentaskbar_core::settings::{DockSettings, WidgetInsight};
use opentaskbar_widgets::insights::ai::{QuotaForecast, WindowHistory};

use crate::insights::{PollContext, duration_text};
use crate::{IslandDetailRow, WidgetRuntime, telemetry};

#[derive(Default)]
struct ProviderHistory {
    last_data_at: Option<Instant>,
    windows: HashMap<String, WindowHistory>,
}

#[derive(Default)]
struct ForecastStore {
    providers: HashMap<String, ProviderHistory>,
}

#[derive(Default)]
pub struct State {
    store: Mutex<ForecastStore>,
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn reset_unix_secs(reset_unix_ms: Option<i64>) -> Option<u64> {
    reset_unix_ms.and_then(|ms| u64::try_from(ms.div_euclid(1000)).ok())
}

/// Provider id, time of its data and each window's label, used share and reset time.
type ProviderWindows = (String, Instant, Vec<(String, f32, Option<u64>)>);

pub(super) fn poll(rt: &mut WidgetRuntime, settings: &DockSettings, _context: PollContext) {
    if !settings.insight_enabled(WidgetInsight::AiForecast) {
        if let Ok(mut store) = rt.insights.ai.store.lock()
            && !store.providers.is_empty()
        {
            store.providers.clear();
        }
        return;
    }

    let snapshots: Vec<ProviderWindows> = {
        let Ok(cache) = rt.ai_usage.lock() else {
            return;
        };
        cache
            .providers
            .iter()
            .filter_map(|(id, snap)| {
                let data_at = snap.data_at?;
                if snap.windows.is_empty() {
                    return None;
                }
                let windows = snap
                    .windows
                    .iter()
                    .map(|w| (w.label.clone(), w.used, reset_unix_secs(w.reset_unix_ms)))
                    .collect();
                Some((id.clone(), data_at, windows))
            })
            .collect()
    };

    let now_unix = unix_now_secs();
    let Ok(mut store) = rt.insights.ai.store.lock() else {
        return;
    };
    store
        .providers
        .retain(|id, _| snapshots.iter().any(|(snap_id, _, _)| snap_id == id));

    for (provider_id, data_at, windows) in snapshots {
        let entry = store.providers.entry(provider_id).or_default();
        if entry.last_data_at == Some(data_at) {
            continue;
        }
        entry.last_data_at = Some(data_at);
        entry
            .windows
            .retain(|label, _| windows.iter().any(|(w_label, _, _)| w_label == label));
        for (label, used, reset_secs) in windows {
            entry
                .windows
                .entry(label)
                .or_default()
                .record(now_unix, used, reset_secs);
        }
    }
}

/// Extra rows of the expanded AI card; empty while both extras are off.
pub(crate) fn detail_rows(
    rt: &WidgetRuntime,
    provider_id: &str,
    settings: &DockSettings,
) -> Vec<IslandDetailRow> {
    let forecast_on = settings.insight_enabled(WidgetInsight::AiForecast);
    let comparison_on = settings.insight_enabled(WidgetInsight::AiComparison);
    if !forecast_on && !comparison_on {
        return Vec::new();
    }

    let mut rows = Vec::with_capacity(3);

    if forecast_on {
        let tightest_window = rt.ai_usage.lock().ok().and_then(|cache| {
            cache.providers.get(provider_id).and_then(|snap| {
                snap.windows
                    .iter()
                    .max_by(|a, b| a.used.total_cmp(&b.used))
                    .cloned()
            })
        });

        if let Some(window) = tightest_window {
            let now_unix = unix_now_secs();
            let reset_secs = reset_unix_secs(window.reset_unix_ms);
            let forecast = rt
                .insights
                .ai
                .store
                .lock()
                .ok()
                .and_then(|store| {
                    store
                        .providers
                        .get(provider_id)
                        .and_then(|provider| provider.windows.get(&window.label))
                        .map(|history| history.forecast(now_unix, window.used, reset_secs))
                })
                .unwrap_or_else(|| {
                    if window.used.is_finite() && window.used >= 1.0 {
                        QuotaForecast::Exhausted
                    } else {
                        QuotaForecast::Collecting
                    }
                });

            let value = match forecast {
                QuotaForecast::Exhausted => {
                    Cow::Borrowed(loc::t(loc::Key::AiUsageForecastExhausted))
                }
                QuotaForecast::RunsOutIn { minutes } => Cow::Owned(loc::t(
                    loc::Key::AiUsageForecastRunsOut.arg(&duration_text(minutes)),
                )),
                QuotaForecast::LastsUntilReset => {
                    Cow::Borrowed(loc::t(loc::Key::AiUsageForecastLasts))
                }
                QuotaForecast::Collecting => {
                    Cow::Borrowed(loc::t(loc::Key::AiUsageForecastCollecting))
                }
            };

            rows.push(IslandDetailRow {
                label: Cow::Borrowed(loc::t(loc::Key::AiUsageForecast)),
                value,
                progress: None,
            });
        }
    }

    if comparison_on {
        let mut any_other_enabled = false;
        let mut peers: Vec<(&'static str, f32)> = Vec::new();

        if let Ok(cache) = rt.ai_usage.lock() {
            for meta in telemetry::AI_PROVIDERS {
                if meta.id.eq_ignore_ascii_case(provider_id) {
                    continue;
                }
                if !settings.is_widget_enabled(meta.id) {
                    continue;
                }
                any_other_enabled = true;
                if let Some(snap) = cache.providers.get(meta.id)
                    && let Some(min_remaining) = snap
                        .windows
                        .iter()
                        .map(|w| opentaskbar_design::remaining_quota_ratio(w.used))
                        .min_by(f32::total_cmp)
                {
                    peers.push((meta.short, min_remaining));
                }
            }
        }

        if !any_other_enabled {
            rows.push(IslandDetailRow {
                label: Cow::Borrowed(loc::t(loc::Key::AiUsageComparison)),
                value: Cow::Borrowed(loc::t(loc::Key::AiUsageComparisonEmpty)),
                progress: None,
            });
        } else {
            peers.sort_by(|a, b| a.1.total_cmp(&b.1));
            for (short, remaining) in peers.into_iter().take(2) {
                rows.push(IslandDetailRow {
                    label: Cow::Borrowed(short),
                    value: Cow::Owned(crate::format::format_percent(
                        (remaining * 100.0).round() as u32
                    )),
                    progress: Some(remaining),
                });
            }
        }
    }

    rows.truncate(3);
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detail_rows_empty_when_both_insights_off() {
        let rt = WidgetRuntime::default();
        let settings = DockSettings::default();
        assert_eq!(
            detail_rows(&rt, "aiusage_claude", &settings),
            Vec::<IslandDetailRow>::new()
        );
    }

    #[test]
    fn comparison_shows_empty_when_no_other_ai_widget_enabled() {
        let rt = WidgetRuntime::default();
        let mut settings = DockSettings::default();
        settings.set_insight_enabled(WidgetInsight::AiComparison, true);
        let rows = detail_rows(&rt, "aiusage_claude", &settings);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].value, loc::t(loc::Key::AiUsageComparisonEmpty));
    }

    #[test]
    fn comparison_sorts_by_least_remaining_and_caps_at_two() {
        let rt = WidgetRuntime::default();
        let mut settings = DockSettings::default();
        settings.set_insight_enabled(WidgetInsight::AiComparison, true);
        settings.set_widget_enabled("aiusage_codex", true);
        settings.set_widget_enabled("aiusage_copilot", true);
        settings.set_widget_enabled("aiusage_cursor", true);

        if let Ok(mut cache) = rt.ai_usage.lock() {
            cache.providers.insert(
                "aiusage_codex".to_owned(),
                telemetry::AiUsageSnapshot {
                    windows: vec![telemetry::AiWindowData {
                        label: "5h".to_owned(),
                        used: 0.20,
                        ..Default::default()
                    }],
                    ..Default::default()
                },
            );
            cache.providers.insert(
                "aiusage_copilot".to_owned(),
                telemetry::AiUsageSnapshot {
                    windows: vec![telemetry::AiWindowData {
                        label: "monthly".to_owned(),
                        used: 0.85,
                        ..Default::default()
                    }],
                    ..Default::default()
                },
            );
            cache.providers.insert(
                "aiusage_cursor".to_owned(),
                telemetry::AiUsageSnapshot {
                    windows: vec![telemetry::AiWindowData {
                        label: "monthly".to_owned(),
                        used: 0.60,
                        ..Default::default()
                    }],
                    ..Default::default()
                },
            );
        }

        let rows = detail_rows(&rt, "aiusage_claude", &settings);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].label, "Copilot");
        assert_eq!(rows[1].label, "Cursor");
        assert!(rows[0].progress.is_some_and(|p| (p - 0.15).abs() < 0.01));
        assert!(rows[1].progress.is_some_and(|p| (p - 0.40).abs() < 0.01));
    }
}
