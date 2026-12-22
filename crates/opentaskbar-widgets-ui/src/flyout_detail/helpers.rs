#![allow(clippy::duration_suboptimal_units)]
use crate::*;

/// Whether a finished full-detail fetch may still be written to the cache:
/// its captured generation must be current (no disable/invalidate happened
/// mid-flight) and the credential the payload was fetched with must still be
/// the stored one (no token rotation mid-flight). An empty payload
/// credential (pure-parser payloads) relies on the generation alone.
fn ai_full_completion_is_current(
    captured_generation: u64,
    current_generation: u64,
    detail_credential_id: &str,
    current_credential_id: &str,
) -> bool {
    captured_generation == current_generation
        && (detail_credential_id.is_empty() || detail_credential_id == current_credential_id)
}

/// Releases the full-detail single-flight claim when the worker exits —
/// including panic unwind — but only for its own generation, so a stale
/// worker can never drop a newer fetch's claim.
struct AiFullFlightGuard {
    state: Arc<Mutex<AiFullFlightState>>,
    id: String,
    generation: u64,
}

impl Drop for AiFullFlightGuard {
    fn drop(&mut self) {
        if let Ok(mut state) = self.state.lock() {
            state.release_claim(&self.id, self.generation);
        }
    }
}

impl WidgetRuntime {
    /// Rebuilds a flyout spec from the *current* widget state. Called by the live flyout WM_TIMER
    /// update path (`LiveEvent::Update`) so Clock / Stats / Focus / Countdown / Stopwatch /
    /// NetSpeed show live data instead of a frozen snapshot.
    pub fn live_spec(&mut self, id: &str, settings: &DockSettings, is_dark: bool) -> FlyoutSpec {
        if let Some(widget) = telemetry::DeveloperWidget::from_id(id) {
            return crate::developer::flyout_with_state(
                widget,
                settings,
                developer::DeveloperFlyoutState::default(),
                is_dark,
            );
        }
        if let Some(spec) = custom_widgets::flyout(id) {
            return spec;
        }
        match canonical_widget_id(id) {
            "clock" => {
                self.tick_timers(settings);
                let info = telemetry::local_clock_info();
                Self::build_calendar_spec(
                    info.year,
                    info.month,
                    Some((info.year, info.month, info.day)),
                    flyout::CalendarView::Days,
                    self.reminders.book(),
                    None,
                    settings,
                )
            }
            "stats" => {
                self.sample_stats(settings, Instant::now());
                // Keep the cached top-process list: live ticks used to reset it every second.
                self.build_stats_spec(settings, is_dark)
            }
            "stopwatch" => {
                self.tick_timers(settings);
                self.build_stopwatch_spec(is_dark)
            }
            "countdown" => {
                self.tick_timers(settings);
                self.build_countdown_spec(is_dark)
            }
            _ => FlyoutSpec {
                atmosphere: None,
                title: std::borrow::Cow::Borrowed(""),
                subtitle: None,
                width_dips: 280.0,
                blocks: vec![FlyoutBlock::Note(std::borrow::Cow::Borrowed(""))],
            },
        }
    }

    /// Applies 5-sample enter / 2-sample exit hysteresis to the GPU temperature badge so a single
    /// driver spike cannot flip the colour band.
    pub fn update_gpu_thermal(&mut self, temp_c: Option<u32>) -> u8 {
        let target = temp_c.map_or(0, thermal_band);
        if target == self.gpu_thermal_state {
            self.gpu_thermal_enter = 0;
            self.gpu_thermal_exit = 0;
            return self.gpu_thermal_state;
        }
        if target > self.gpu_thermal_state {
            self.gpu_thermal_exit = 0;
            self.gpu_thermal_enter = self.gpu_thermal_enter.saturating_add(1);
            if self.gpu_thermal_enter >= 5 {
                self.gpu_thermal_state = target;
                self.gpu_thermal_enter = 0;
            }
        } else {
            self.gpu_thermal_enter = 0;
            self.gpu_thermal_exit = self.gpu_thermal_exit.saturating_add(1);
            if self.gpu_thermal_exit >= 2 {
                self.gpu_thermal_state = target;
                self.gpu_thermal_exit = 0;
            }
        }
        self.gpu_thermal_state
    }

    /// Last successfully fetched full AI detail. The flyout never substitutes an empty default
    /// when a cached payload exists.
    pub fn ai_full_detail(&self, id: &str) -> Option<telemetry::AiFullDetail> {
        self.with_ai_full_detail(id, Clone::clone)
    }

    pub(crate) fn has_ai_full_detail(&self, id: &str) -> bool {
        self.with_ai_full_detail(id, |_| ()).is_some()
    }

    fn with_ai_full_detail<T>(
        &self,
        id: &str,
        read: impl FnOnce(&telemetry::AiFullDetail) -> T,
    ) -> Option<T> {
        // Rotation guard for already-cached payloads: the chip snapshot's
        // credential identity is the same fingerprint the full detail was
        // fetched with, so a mismatch means the cached spend/breakdown
        // belongs to the previous account and must not be shown.
        let chip_credential_id = self.ai_usage.lock().ok().and_then(|cache| {
            cache
                .providers
                .get(id)
                .map(|snapshot| snapshot.credential_id.clone())
        });
        self.ai_full.lock().ok()?.get(id).and_then(|(at, detail)| {
            let rotated = !detail.credential_id.is_empty()
                && chip_credential_id.as_deref().is_some_and(|credential| {
                    !credential.is_empty() && credential != detail.credential_id
                });
            (at.elapsed() < Duration::from_secs(600) && !rotated).then(|| read(detail))
        })
    }

    /// Whether the automatic poll may fetch full detail again after an earlier failure.
    pub fn ai_full_retry_due(&self, id: &str) -> bool {
        self.ai_full_retry_at
            .lock()
            .is_ok_and(|retry_at| retry_at.get(id).is_none_or(|at| Instant::now() >= *at))
    }

    /// How long after the AI detail card was last built its full payload still counts as
    /// watched. The island rebuilds the card every tick while expanded, so an older
    /// timestamp means the card is closed.
    const AI_DETAIL_WATCH_WINDOW: Duration = Duration::from_secs(10);

    /// Marks the AI detail card for `id` as shown, keeping its full payload warm.
    pub(crate) fn note_ai_detail_seen(&mut self, id: &str) {
        self.ai_detail_seen = Some((id.to_owned(), Instant::now()));
    }

    /// Whether the AI detail card for `id` was shown recently enough to justify
    /// fetching or refreshing its full payload.
    pub fn ai_full_detail_watched(&self, id: &str, now: Instant) -> bool {
        self.ai_detail_seen.as_ref().is_some_and(|(seen_id, at)| {
            seen_id == id && now.saturating_duration_since(*at) < Self::AI_DETAIL_WATCH_WINDOW
        })
    }

    /// Whether the background tick should fetch full detail for `id`: only while its
    /// detail card is watched, no valid payload is cached and no retry backoff is pending.
    pub(crate) fn ai_full_refresh_wanted(&self, id: &str, now: Instant) -> bool {
        self.ai_full_detail_watched(id, now)
            && !self.has_ai_full_detail(id)
            && self.ai_full_retry_due(id)
    }

    /// Fetches `ai_fetch_full` off the UI thread and writes the result into the shared cache.
    /// Concurrent refreshes for the same provider are coalesced. The claim
    /// captures the flight generation atomically; completion re-checks both
    /// that generation and the credential fingerprint, so a fetch started
    /// before a disable or token rotation can never resurrect the previous
    /// account's detail (the chip path's `credential_id` guard, mirrored).
    pub fn refresh_ai_full(&self, id: &'static str) {
        let generation = match self.ai_full_in_flight.lock() {
            Ok(mut guard) => guard.claim(id),
            Err(_) => None,
        };
        let Some(generation) = generation else {
            return;
        };
        let cache = Arc::clone(&self.ai_full);
        let retry_at = Arc::clone(&self.ai_full_retry_at);
        let in_flight = Arc::clone(&self.ai_full_in_flight);
        let worker_in_flight = Arc::clone(&in_flight);
        let spawned = std::thread::Builder::new()
            .name(format!("otb-ai-full-{id}"))
            .spawn(move || {
                let _flight = AiFullFlightGuard {
                    state: Arc::clone(&worker_in_flight),
                    id: id.to_owned(),
                    generation,
                };
                let detail = telemetry::ai_fetch_full(id);
                let generation_current = worker_in_flight
                    .lock()
                    .is_ok_and(|state| state.is_current(generation));
                if generation_current {
                    let current_credential_id = telemetry::ai_provider_credential_id(id);
                    let current_generation = worker_in_flight
                        .lock()
                        .map_or(generation, |state| state.generation);
                    if ai_full_completion_is_current(
                        generation,
                        current_generation,
                        &detail.credential_id,
                        &current_credential_id,
                    ) {
                        if let Ok(mut guard) = retry_at.lock() {
                            if detail.error.is_none() && detail.retry_after_secs.is_none() {
                                guard.remove(id);
                            } else {
                                let delay = telemetry::ai_full_retry_delay(detail.retry_after_secs);
                                guard.insert(id.to_owned(), Instant::now() + delay);
                            }
                        }
                        if detail.error.is_none()
                            && let Ok(mut guard) = cache.lock()
                        {
                            guard.insert(id.to_owned(), (Instant::now(), detail));
                        }
                    }
                }
            })
            .is_ok();
        if !spawned {
            if let Ok(mut state) = in_flight.lock() {
                state.release_claim(id, generation);
            }
            if self
                .ai_full_in_flight
                .lock()
                .is_ok_and(|state| state.is_current(generation))
                && let Ok(mut guard) = self.ai_full_retry_at.lock()
            {
                guard.insert(
                    id.to_owned(),
                    Instant::now() + telemetry::ai_full_retry_delay(None),
                );
            }
        }
    }
}

#[cfg(test)]
mod ai_full_guard_tests {
    use super::*;

    #[test]
    fn completion_requires_current_generation_and_credential() {
        // Matching generation + credential commits.
        assert!(ai_full_completion_is_current(3, 3, "fnv1a:a", "fnv1a:a"));
        // Disable/invalidate mid-flight bumped the generation: drop even
        // when the credential still matches.
        assert!(!ai_full_completion_is_current(3, 4, "fnv1a:a", "fnv1a:a"));
        // Token rotated mid-flight: the payload's credential is stale.
        assert!(!ai_full_completion_is_current(
            3,
            3,
            "fnv1a:old",
            "fnv1a:new"
        ));
        // Credential deleted mid-flight (current is empty) is also a
        // rotation away from the fetched account.
        assert!(!ai_full_completion_is_current(3, 3, "fnv1a:a", ""));
        // Payloads without a credential identity (pure parser) rely on the
        // generation alone.
        assert!(ai_full_completion_is_current(3, 3, "", "fnv1a:a"));
    }

    #[test]
    fn claim_invalidate_and_release_are_generation_scoped() {
        let mut state = AiFullFlightState::default();
        assert_eq!(state.claim("aiusage_claude"), Some(0));
        assert_eq!(state.claim("aiusage_claude"), None);

        // Disable: generation bumps, claims clear. A fresh claim captures
        // the new generation, and the stale worker's release (old
        // generation) must not drop the new claim.
        state.invalidate();
        assert_eq!(state.claim("aiusage_claude"), Some(1));
        state.release_claim("aiusage_claude", 0);
        assert_eq!(state.claim("aiusage_claude"), None);
        state.release_claim("aiusage_claude", 1);
        assert_eq!(state.claim("aiusage_claude"), Some(1));
    }
}
