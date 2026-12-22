//! Time-bounded memo shared by every consumer of one expensive sample.
//!
//! Chip spec construction runs several times per dock refresh (overflow pass, measured-width
//! pass, paint pass), so a sample taken directly inside it (`GetSystemPowerStatus`,
//! `GetLocalTime` + `GetSystemTime`, COM audio reads) ran once per build. A `TtlMemo` keeps the
//! last reading for a short TTL so all of those builds share one OS query, while a reading older
//! than the TTL is never served.

use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// Caches one sampled value for `ttl`.
///
/// The memo holds a single value and does not know what it depends on: callers whose value
/// depends on an input must key their cache by that input (see `find_cover_art`) instead of
/// reusing this across inputs.
pub struct TtlMemo<T> {
    ttl: Duration,
    value: Mutex<Option<(Instant, T)>>,
}

impl<T: Clone> TtlMemo<T> {
    #[must_use]
    pub const fn new(ttl: Duration) -> Self {
        Self {
            ttl,
            value: Mutex::new(None),
        }
    }

    /// Returns the memoized value while it is younger than the TTL, else samples a new one.
    pub fn get_or_sample(&self, sample: impl FnOnce() -> T) -> T {
        self.get_or_sample_at(Instant::now(), sample)
    }

    /// Clock-injected form so tests can exercise expiry without sleeping.
    ///
    /// The sample runs without holding the lock: a sampling path may itself invalidate this
    /// memo (the audio read drops a dead endpoint). Two racing threads may then sample twice;
    /// each samples the same OS state, so the later store is still correct.
    pub fn get_or_sample_at(&self, now: Instant, sample: impl FnOnce() -> T) -> T {
        {
            let slot = self.value.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some((sampled_at, value)) = slot.as_ref()
                && now.saturating_duration_since(*sampled_at) < self.ttl
            {
                return value.clone();
            }
        }
        let value = sample();
        *self.value.lock().unwrap_or_else(PoisonError::into_inner) = Some((now, value.clone()));
        value
    }

    /// Drops the memo so the next read samples again (write paths call this).
    pub fn invalidate(&self) {
        *self.value.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

#[cfg(test)]
#[path = "../../tests/unit/ttl_memo_tests.rs"]
mod tests;
