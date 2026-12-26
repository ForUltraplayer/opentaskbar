//! Look data of the web analytics widgets, read from the snapshot of their original chip.

use super::*;
use crate::chips::analytics_status;
use std::time::{Duration, Instant};
use telemetry::{AnalyticsProviderMeta, AnalyticsSnapshot};

/// Age at which a count is marked as old, even when no request has failed since.
const STALE_AFTER: Duration = Duration::from_mins(30);

impl WidgetRuntime {
    pub(super) fn traffic_look_data(
        &self,
        id: &str,
        settings: &DockSettings,
    ) -> Option<ChipLookData> {
        let provider = telemetry::analytics_provider_meta(canonical_widget_id(id))?;
        let snap = self
            .analytics
            .lock()
            .ok()
            .map(|cache| cache.snapshot(provider.id))
            .unwrap_or_default();
        Some(
            traffic_look(provider, &snap, Instant::now()).unwrap_or_else(|| {
                ChipLookData::Waiting {
                    icon: icon(provider),
                    placeholder: developer::placeholder(snap.loading),
                    status: analytics_status(provider, &snap, settings).to_owned(),
                }
            }),
        )
    }
}

fn icon(provider: &AnalyticsProviderMeta) -> IslandDevIcon {
    match provider.id {
        "dev_plausible" => IslandDevIcon::Plausible,
        "dev_datafast" => IslandDevIcon::DataFast,
        _ => IslandDevIcon::Dub,
    }
}

/// Look of a reported count; `None` while there is none.
fn traffic_look(
    provider: &AnalyticsProviderMeta,
    snap: &AnalyticsSnapshot,
    now: Instant,
) -> Option<ChipLookData> {
    let count = snap.primary_count?;
    let change = snap.trend_pct.and_then(telemetry::format_trend_pct);
    let movement = match telemetry::trend_is_positive(snap.trend_pct) {
        Some(true) => QuoteMove::Up,
        Some(false) => QuoteMove::Down,
        None if change.is_some() => QuoteMove::Flat,
        None => QuoteMove::Unknown,
    };
    let aged = snap
        .last_fetched
        .is_some_and(|at| now.saturating_duration_since(at) >= STALE_AFTER);
    Some(ChipLookData::Traffic {
        icon: icon(provider),
        name: provider.short.to_owned(),
        period: loc::t(provider.period_key).to_owned(),
        count: crate::format::compact_count(count),
        change,
        movement,
        trend: trend_points(snap.daily.iter().map(|day| day.count as f64)),
        periods: snap.trend_pct.and_then(period_shares),
        active: telemetry::analytics_snapshot_is_active(snap),
        stale: aged || snap.error.is_some(),
    })
}

/// This period and the one before it as shares of the larger one, from the reported change.
fn period_shares(change: f64) -> Option<(u16, u16)> {
    let growth = 1.0 + change / 100.0;
    (growth.is_finite() && growth >= 0.0).then(|| {
        let share = |ratio: f64| permille(ratio as f32);
        if growth > 1.0 {
            (1000, share(growth.recip()))
        } else {
            (share(growth), 1000)
        }
    })
}

/// Shared deterministic sample metrics `(primary_count, trend_pct, daily_counts)` for
/// web analytics previews across original pills, styled looks, and Preview Studio.
#[must_use]
pub fn sample_metrics(id: &str) -> (u64, f64, &'static [u64]) {
    const DATAFAST_DAILY: [u64; 7] = [420, 510, 490, 610, 622, 660, 700];
    const DUB_DAILY: [u64; 7] = [480, 520, 540, 580, 560, 610, 620];
    match canonical_widget_id(id) {
        // Plausible's aggregate query reports no daily values in chip looks.
        "dev_plausible" => (8_240, 16.0, &[]),
        "dev_datafast" => (4_012, 32.0, &DATAFAST_DAILY),
        _ => (3_910, 9.0, &DUB_DAILY),
    }
}

/// Fills an analytics chip without a count with sample values for a settings preview.
pub(super) fn fill_sample(spec: &mut WidgetChipSpec, id: &str) {
    let WidgetChipSpec::Styled {
        data: data @ ChipLookData::Waiting { .. },
        ..
    } = spec
    else {
        return;
    };
    let Some(provider) = telemetry::analytics_provider_meta(canonical_widget_id(id)) else {
        return;
    };
    let (count, trend, daily) = sample_metrics(provider.id);
    let sample = AnalyticsSnapshot {
        primary_count: Some(count),
        trend_pct: Some(trend),
        daily: daily
            .iter()
            .map(|&count| telemetry::AnalyticsDailyPoint {
                date: String::new(),
                count,
            })
            .collect(),
        ..AnalyticsSnapshot::default()
    };
    if let Some(look) = traffic_look(provider, &sample, Instant::now()) {
        *data = look;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(id: &str, snap: &AnalyticsSnapshot, now: Instant) -> Option<ChipLookData> {
        traffic_look(telemetry::analytics_provider_meta(id).expect(id), snap, now)
    }

    #[test]
    fn counts_keep_their_period_zeros_and_missing_changes() {
        let now = Instant::now();
        assert_eq!(read("dev_dub", &AnalyticsSnapshot::default(), now), None);
        let zero = AnalyticsSnapshot {
            primary_count: Some(0),
            ..AnalyticsSnapshot::default()
        };
        for (id, key) in [
            ("dev_plausible", "AnalyticsPeriod7d"),
            ("dev_datafast", "AnalyticsPeriod14d"),
            ("dev_dub", "AnalyticsPeriod7d"),
        ] {
            match read(id, &zero, now) {
                Some(ChipLookData::Traffic {
                    period,
                    count,
                    change: None,
                    movement: QuoteMove::Unknown,
                    trend,
                    active: false,
                    stale: false,
                    ..
                }) => {
                    assert_eq!((period.as_str(), count.as_str()), (loc::t(key), "0"));
                    assert!(trend.is_empty(), "{id}");
                }
                other => panic!("{id}: {other:?}"),
            }
        }
    }

    #[test]
    fn periods_compare_with_the_larger_one() {
        assert_eq!(period_shares(0.0), Some((1000, 1000)));
        assert_eq!(period_shares(25.0), Some((1000, 800)));
        assert_eq!(period_shares(-40.0), Some((600, 1000)));
        assert_eq!(period_shares(-100.0), Some((0, 1000)));
        assert_eq!(period_shares(f64::NAN), None);
        assert_eq!(period_shares(f64::INFINITY), None);
        assert_eq!(
            period_shares(-140.0),
            None,
            "less than nothing is not a count"
        );
    }

    #[test]
    fn a_failed_or_old_reading_is_stale_and_one_day_is_no_trend() {
        let fetched = Instant::now();
        let mut snap = AnalyticsSnapshot {
            primary_count: Some(40),
            trend_pct: Some(0.2),
            last_fetched: Some(fetched),
            daily: vec![telemetry::AnalyticsDailyPoint {
                date: "12-05".to_owned(),
                count: 40,
            }],
            ..AnalyticsSnapshot::default()
        };
        let state = |snap: &AnalyticsSnapshot, now| match read("dev_datafast", snap, now) {
            Some(ChipLookData::Traffic {
                movement,
                trend,
                stale,
                ..
            }) => (movement, trend.len(), stale),
            other => panic!("{other:?}"),
        };
        assert_eq!(state(&snap, fetched), (QuoteMove::Flat, 0, false));
        assert!(state(&snap, fetched + STALE_AFTER).2);
        snap.daily.push(telemetry::AnalyticsDailyPoint {
            date: "12-06".to_owned(),
            count: 60,
        });
        snap.trend_pct = Some(-6.0);
        snap.error = Some(telemetry::AnalyticsError::Network);
        assert_eq!(state(&snap, fetched), (QuoteMove::Down, 2, true));
    }

    #[test]
    fn every_provider_reads_its_own_snapshot_and_samples_leave_it_alone() {
        let mut settings = DockSettings::default();
        for (id, look) in [
            ("dev_datafast", ChipLook::Trend),
            ("dev_dub", ChipLook::Badge),
        ] {
            settings.set_chip_look(id, look);
        }
        let runtime = WidgetRuntime::with_settings(&settings);
        runtime.analytics.lock().expect("cache").providers.insert(
            "dev_datafast",
            AnalyticsSnapshot {
                primary_count: Some(0),
                ..AnalyticsSnapshot::default()
            },
        );
        let count = |id: &str| {
            let mut spec = runtime.chip_spec(id, &settings, true);
            let waiting = matches!(
                spec,
                WidgetChipSpec::Styled {
                    data: ChipLookData::Waiting { .. },
                    ..
                }
            );
            fill_look_sample(&mut spec, id, &settings);
            match spec {
                WidgetChipSpec::Styled {
                    data: ChipLookData::Traffic { count, .. },
                    ..
                } => (waiting, count),
                other => panic!("{id}: {other:?}"),
            }
        };
        assert_eq!(count("dev_datafast"), (false, "0".to_owned()));
        assert_eq!(count("dev_dub"), (true, "3.9K".to_owned()));
        assert!(matches!(
            runtime.chip_spec("dev_plausible", &settings, true),
            WidgetChipSpec::Analytics { .. }
        ));
    }
}
