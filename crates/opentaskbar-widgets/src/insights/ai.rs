//! Quota exhaustion forecast from locally measured readings.

use std::collections::VecDeque;

/// Maximum retained samples per provider quota window.
pub const MAX_SAMPLES_PER_WINDOW: usize = 48;
/// Minimum samples required before extrapolating a burn rate.
pub const MIN_FORECAST_SAMPLES: usize = 3;
/// Minimum elapsed span (seconds) required before extrapolating a burn rate.
pub const MIN_FORECAST_SPAN_SECS: u64 = 10 * 60;

/// Reset times derived from "resets in N seconds" move by a little on every fetch;
/// only a larger move is a new window.
const RESET_JITTER_SECS: u64 = 10 * 60;

/// One locally recorded quota observation (`used` is a fraction in `0.0..=1.0`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QuotaSample {
    pub unix_secs: u64,
    pub used: f32,
}

/// Estimated quota outcome for a single provider window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuotaForecast {
    Exhausted,
    RunsOutIn { minutes: u64 },
    LastsUntilReset,
    Collecting,
}

/// Bounded in-memory sample history for one quota window.
#[derive(Clone, Debug, Default)]
pub struct WindowHistory {
    reset_unix_secs: Option<u64>,
    samples: VecDeque<QuotaSample>,
}

impl WindowHistory {
    /// Records one observation, dropping prior samples when the window resets
    /// (usage falls, reset timestamp changes, or clock moves backwards).
    pub fn record(&mut self, unix_secs: u64, used: f32, reset_unix_secs: Option<u64>) {
        if !used.is_finite() {
            return;
        }
        let used = used.clamp(0.0, 1.0);
        let reset_changed = matches!(
            (self.reset_unix_secs, reset_unix_secs),
            (Some(old), Some(new)) if old.abs_diff(new) > RESET_JITTER_SECS
        );
        let usage_dropped = self.samples.back().is_some_and(|last| used < last.used);
        let clock_regressed = self
            .samples
            .back()
            .is_some_and(|last| unix_secs < last.unix_secs);
        if reset_changed || usage_dropped || clock_regressed {
            self.samples.clear();
        }
        self.reset_unix_secs = reset_unix_secs.or(self.reset_unix_secs);

        if let Some(last) = self.samples.back_mut()
            && last.unix_secs == unix_secs
        {
            last.used = used;
            return;
        }

        while self.samples.len() >= MAX_SAMPLES_PER_WINDOW {
            self.samples.pop_front();
        }
        self.samples.push_back(QuotaSample { unix_secs, used });
    }

    #[must_use]
    pub fn samples(&self) -> &VecDeque<QuotaSample> {
        &self.samples
    }

    #[must_use]
    pub const fn reset_unix_secs(&self) -> Option<u64> {
        self.reset_unix_secs
    }

    /// Estimates the forecast from this window's recorded history and current usage.
    #[must_use]
    pub fn forecast(
        &self,
        now_unix_secs: u64,
        current_used: f32,
        reset_unix_secs: Option<u64>,
    ) -> QuotaForecast {
        if current_used.is_finite() && current_used >= 1.0 {
            return QuotaForecast::Exhausted;
        }
        let slice: Vec<QuotaSample> = self.samples.iter().copied().collect();
        estimate_quota_forecast(
            &slice,
            now_unix_secs,
            reset_unix_secs.or(self.reset_unix_secs),
        )
    }
}

/// Estimates when a quota window will be exhausted using linear regression over
/// its recorded samples. Requires at least [`MIN_FORECAST_SAMPLES`] samples
/// spanning at least [`MIN_FORECAST_SPAN_SECS`] seconds.
#[must_use]
pub fn estimate_quota_forecast(
    samples: &[QuotaSample],
    now_unix_secs: u64,
    reset_unix_secs: Option<u64>,
) -> QuotaForecast {
    let Some(last) = samples.last().copied() else {
        return QuotaForecast::Collecting;
    };
    if !last.used.is_finite() {
        return QuotaForecast::Collecting;
    }
    if last.used >= 1.0 {
        return QuotaForecast::Exhausted;
    }
    if samples.len() < MIN_FORECAST_SAMPLES {
        return QuotaForecast::Collecting;
    }
    let first = samples[0];
    if last.unix_secs.saturating_sub(first.unix_secs) < MIN_FORECAST_SPAN_SECS {
        return QuotaForecast::Collecting;
    }

    let n = samples.len() as f64;
    let mut sum_x = 0.0_f64;
    let mut sum_y = 0.0_f64;
    for sample in samples {
        if !sample.used.is_finite() {
            return QuotaForecast::Collecting;
        }
        sum_x += sample.unix_secs.saturating_sub(first.unix_secs) as f64;
        sum_y += f64::from(sample.used.clamp(0.0, 1.0));
    }
    let mean_x = sum_x / n;
    let mean_y = sum_y / n;

    let mut num = 0.0_f64;
    let mut den = 0.0_f64;
    for sample in samples {
        let dx = sample.unix_secs.saturating_sub(first.unix_secs) as f64 - mean_x;
        let dy = f64::from(sample.used.clamp(0.0, 1.0)) - mean_y;
        num += dx * dy;
        den += dx * dx;
    }
    if !num.is_finite() || !den.is_finite() || den <= 0.0 {
        return QuotaForecast::Collecting;
    }
    let slope = num / den;
    if !slope.is_finite() {
        return QuotaForecast::Collecting;
    }
    if slope <= 0.0 {
        // Nothing was used while measuring, so the quota outlasts a known reset.
        return if reset_unix_secs.is_some() {
            QuotaForecast::LastsUntilReset
        } else {
            QuotaForecast::Collecting
        };
    }

    let remaining = (1.0 - f64::from(last.used)).max(0.0);
    let secs_from_last = remaining / slope;
    if !secs_from_last.is_finite() || secs_from_last < 0.0 {
        return QuotaForecast::Collecting;
    }
    let elapsed_since_last = now_unix_secs.saturating_sub(last.unix_secs) as f64;
    let secs_from_now = (secs_from_last - elapsed_since_last).max(0.0);

    if let Some(reset) = reset_unix_secs {
        let secs_to_reset = reset.saturating_sub(now_unix_secs) as f64;
        if secs_from_now >= secs_to_reset {
            return QuotaForecast::LastsUntilReset;
        }
    }

    let minutes = (secs_from_now / 60.0).ceil();
    if !minutes.is_finite() || minutes >= u64::MAX as f64 {
        return QuotaForecast::LastsUntilReset;
    }
    QuotaForecast::RunsOutIn {
        minutes: (minutes as u64).max(1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn too_few_samples_or_short_span_stays_collecting() {
        let two = [
            QuotaSample {
                unix_secs: 1_000,
                used: 0.1,
            },
            QuotaSample {
                unix_secs: 2_000,
                used: 0.2,
            },
        ];
        assert_eq!(
            estimate_quota_forecast(&two, 2_000, Some(10_000)),
            QuotaForecast::Collecting
        );

        let short_span = [
            QuotaSample {
                unix_secs: 1_000,
                used: 0.1,
            },
            QuotaSample {
                unix_secs: 1_200,
                used: 0.2,
            },
            QuotaSample {
                unix_secs: 1_500,
                used: 0.3,
            },
        ];
        assert_eq!(
            estimate_quota_forecast(&short_span, 1_500, Some(10_000)),
            QuotaForecast::Collecting
        );
    }

    #[test]
    fn flat_usage_does_not_extrapolate() {
        let flat = [
            QuotaSample {
                unix_secs: 1_000,
                used: 0.25,
            },
            QuotaSample {
                unix_secs: 1_400,
                used: 0.25,
            },
            QuotaSample {
                unix_secs: 1_800,
                used: 0.25,
            },
        ];
        assert_eq!(
            estimate_quota_forecast(&flat, 1_800, None),
            QuotaForecast::Collecting
        );
        assert_eq!(
            estimate_quota_forecast(&flat, 1_800, Some(10_000)),
            QuotaForecast::LastsUntilReset
        );
    }

    #[test]
    fn runs_out_before_and_after_reset() {
        // 0.10 -> 0.20 -> 0.30 over 20 minutes => 0.10 per 10 min => 0.70 left => 70 min.
        let samples = [
            QuotaSample {
                unix_secs: 0,
                used: 0.10,
            },
            QuotaSample {
                unix_secs: 600,
                used: 0.20,
            },
            QuotaSample {
                unix_secs: 1_200,
                used: 0.30,
            },
        ];
        // Reset is 2 hours away (7200s): runs out in 70 minutes before reset.
        assert_eq!(
            estimate_quota_forecast(&samples, 1_200, Some(1_200 + 7_200)),
            QuotaForecast::RunsOutIn { minutes: 70 }
        );
        // Reset is 30 minutes away (1800s): lasts until reset.
        assert_eq!(
            estimate_quota_forecast(&samples, 1_200, Some(1_200 + 1_800)),
            QuotaForecast::LastsUntilReset
        );
    }

    #[test]
    fn exhausted_quota_reports_exhausted_immediately() {
        let single = [QuotaSample {
            unix_secs: 500,
            used: 1.0,
        }];
        assert_eq!(
            estimate_quota_forecast(&single, 500, Some(5_000)),
            QuotaForecast::Exhausted
        );
    }

    #[test]
    fn window_history_drops_samples_on_reset_and_bounds_length() {
        let mut history = WindowHistory::default();
        history.record(0, 0.20, Some(10_000));
        history.record(600, 0.40, Some(10_000));
        history.record(1_200, 0.60, Some(10_000));
        assert_eq!(history.samples().len(), 3);

        // Usage falls -> window reset clears old samples.
        history.record(1_800, 0.05, Some(10_000));
        assert_eq!(history.samples().len(), 1);
        assert_eq!(
            history.forecast(1_800, 0.05, Some(10_000)),
            QuotaForecast::Collecting
        );

        // Rebuild 3 samples, then reset timestamp changes -> clears old samples.
        history.record(2_400, 0.15, Some(10_000));
        history.record(3_000, 0.25, Some(10_000));
        assert_eq!(history.samples().len(), 3);
        history.record(3_600, 0.30, Some(28_000));
        assert_eq!(history.samples().len(), 1);

        // A reset time that only jitters keeps the samples.
        history.record(3_660, 0.30, Some(28_005));
        assert_eq!(history.samples().len(), 2);

        // Cap at MAX_SAMPLES_PER_WINDOW.
        for i in 1..=(MAX_SAMPLES_PER_WINDOW + 10) {
            let t = 3_600 + (i as u64) * 60;
            let used = (0.30 + (i as f32) * 0.005).min(0.99);
            history.record(t, used, Some(28_000));
        }
        assert_eq!(history.samples().len(), MAX_SAMPLES_PER_WINDOW);
    }
}
