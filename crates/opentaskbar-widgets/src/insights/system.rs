//! Mini graph series helpers.

use crate::telemetry::{MetricHistory, SPARKLINE_CAPACITY};

/// Copies at most [`SPARKLINE_CAPACITY`] retained samples from `history`,
/// clamping non-finite values to `0.0` and bounding every point to `0.0..=1.0`.
#[must_use]
pub fn retained_series(history: &MetricHistory) -> Vec<f32> {
    history.with_samples(bounded_series)
}

/// Pure slice helper backing [`retained_series`]: keeps at most the newest
/// [`SPARKLINE_CAPACITY`] samples in `0.0..=1.0`.
#[must_use]
pub fn bounded_series(samples: &[f32]) -> Vec<f32> {
    let start = samples.len().saturating_sub(SPARKLINE_CAPACITY);
    samples[start..]
        .iter()
        .map(|&v| {
            if v.is_finite() {
                v.clamp(0.0, 1.0)
            } else {
                0.0
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_series_keeps_newest_samples_and_sanitizes_values() {
        let mut raw = vec![0.25_f32; SPARKLINE_CAPACITY + 10];
        raw[SPARKLINE_CAPACITY + 7] = f32::NAN;
        raw[SPARKLINE_CAPACITY + 8] = 1.5;
        raw[SPARKLINE_CAPACITY + 9] = -0.2;

        let out = bounded_series(&raw);
        assert_eq!(out.len(), SPARKLINE_CAPACITY);
        assert_eq!(out[SPARKLINE_CAPACITY - 3], 0.0);
        assert_eq!(out[SPARKLINE_CAPACITY - 2], 1.0);
        assert_eq!(out[SPARKLINE_CAPACITY - 1], 0.0);
    }

    #[test]
    fn retained_series_reads_metric_history() {
        let mut history = MetricHistory::default();
        history.push(0.1);
        history.push(0.5);
        assert_eq!(retained_series(&history), vec![0.1, 0.5]);
    }
}
