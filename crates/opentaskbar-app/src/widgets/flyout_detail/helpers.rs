// Legacy lint debt in this module; new code must satisfy the workspace lints.
#![allow(clippy::duration_suboptimal_units)]
use crate::widgets::*;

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
    /// update path (WS-7 `LiveEvent::Update`) so Clock / Stats / Focus / Countdown / Stopwatch /
    /// NetSpeed show live data instead of a frozen snapshot.
    pub fn live_spec(&mut self, id: &str, settings: &DockSettings, is_dark: bool) -> FlyoutSpec {
        if id.eq_ignore_ascii_case("calendar") {
            return crate::widgets::calendar::flyout(settings, is_dark);
        }
        if let Some(widget) = telemetry::DeveloperWidget::from_id(id) {
            return crate::widgets::developer::flyout(widget, settings);
        }
        if let Some(spec) = custom_widgets::flyout(id) {
            return spec;
        }
        if let Some(analytics) = telemetry::analytics_provider_meta(id) {
            return self.build_analytics_spec(analytics.id, settings, is_dark);
        }
        match canonical_widget_id(id) {
            "worldclock" => self.build_worldclock_spec(settings, is_dark),
            "prayer" => self.prayer_flyout(settings),
            "twitch" => self.twitch_flyout(settings),
            "social_youtube" => self.social_youtube_flyout(settings),
            "social_twitch" => {
                self.social_follower_flyout(telemetry::SocialFollowerPlatform::Twitch, settings)
            }
            "social_kick" => {
                self.social_follower_flyout(telemetry::SocialFollowerPlatform::Kick, settings)
            }
            "social_instagram" => {
                self.social_follower_flyout(telemetry::SocialFollowerPlatform::Instagram, settings)
            }
            "social_x" => {
                self.social_follower_flyout(telemetry::SocialFollowerPlatform::X, settings)
            }
            "markets" => {
                let snap = self.markets_snapshot();
                let sym = self.market_symbol_for_widget(id, settings);
                Self::markets_spec(&snap, &sym, is_dark)
            }
            "crypto" => {
                let display =
                    crypto_display_for_widget_from_shared(&self.crypto, id, settings, true);
                Self::crypto_spec(&display, is_dark)
            }
            "stockmarket" => {
                let display = self.stock_market_widget_display(id, settings, true);
                Self::stock_market_spec(&display, is_dark)
            }
            "currency" => {
                let display = self.currency_widget_display(id, settings);
                Self::currency_spec(&display, is_dark)
            }
            "kick" => self.kick_flyout(settings, is_dark),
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
                )
            }
            "stats" => {
                self.sample_stats(settings, Instant::now());
                // Keep the cached top-process list: live ticks used to reset it every second.
                self.build_stats_spec(settings, is_dark)
            }
            "focus" => {
                self.tick_timers(settings);
                focus_break::build_focus_flyout(&self.focus.snapshot(), is_dark)
            }
            "awake" => {
                self.tick_timers(settings);
                awake::build_awake_flyout(&self.awake.snapshot(settings, Instant::now()), is_dark)
            }
            "stopwatch" => {
                self.tick_timers(settings);
                self.build_stopwatch_spec()
            }
            "countdown" => {
                self.tick_timers(settings);
                self.build_countdown_spec()
            }
            "netspeed" => self.netspeed_flyout(settings, is_dark),
            "filedrop" => self.local_widget_store.lock().map_or_else(
                |_| FlyoutSpec {
                    atmosphere: None,
                    title: loc::t("WidgetFileDrop"),
                    subtitle: None,
                    width_dips: 320.0,
                    blocks: vec![FlyoutBlock::Note(loc::t("LocalWidgetDataError"))],
                },
                |store| {
                    local_widgets::file_drop_spec(
                        &store,
                        &local_widgets::FileDropView::default(),
                        is_dark,
                    )
                },
            ),
            "clipboardhistory" => self.local_widget_store.lock().map_or_else(
                |_| FlyoutSpec {
                    atmosphere: None,
                    title: loc::t("WidgetClipboard"),
                    subtitle: None,
                    width_dips: 440.0,
                    blocks: vec![FlyoutBlock::Note(loc::t("LocalWidgetDataError"))],
                },
                |store| {
                    local_widgets::clipboard_history_spec(
                        &store,
                        &local_widgets::ClipboardHistoryView::default(),
                        settings.clipboard_history_enabled(),
                        is_dark,
                    )
                },
            ),
            _ => FlyoutSpec {
                atmosphere: None,
                title: String::new(),
                subtitle: None,
                width_dips: 280.0,
                blocks: vec![FlyoutBlock::Note(String::new())],
            },
        }
    }

    /// Applies 5-sample enter / 2-sample exit hysteresis to the GPU temperature badge so a single
    /// driver spike cannot flip the colour band.
    pub(crate) fn update_gpu_thermal(&mut self, temp_c: Option<u32>) -> u8 {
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
        let detail = self.ai_full.lock().ok()?.get(id).and_then(|(at, detail)| {
            (at.elapsed() < Duration::from_secs(600)).then(|| detail.clone())
        })?;
        if !detail.credential_id.is_empty()
            && chip_credential_id.as_deref().is_some_and(|credential| {
                !credential.is_empty() && credential != detail.credential_id
            })
        {
            return None;
        }
        Some(detail)
    }

    /// Whether the automatic poll may fetch full detail again after an earlier failure.
    pub(crate) fn ai_full_retry_due(&self, id: &str) -> bool {
        self.ai_full_retry_at
            .lock()
            .is_ok_and(|retry_at| retry_at.get(id).is_none_or(|at| Instant::now() >= *at))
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

    /// Builds flyout detail from the cache, falling back to a severity-only snapshot while the
    /// first full fetch is still in flight.
    #[cfg(test)]
    pub(crate) fn ai_flyout_detail(
        &self,
        id: &str,
        snap: &telemetry::AiUsageSnapshot,
    ) -> ai_flyout::AiFullDetail {
        if let Some(full) = self.ai_full_detail(id) {
            return ai_flyout::from_telemetry(&full);
        }
        let peak = snap.windows.iter().map(|w| w.used).fold(0.0f32, f32::max);
        // Route through the same adapter as a fetched payload so severity and formatting
        // have a single source of truth.
        ai_flyout::from_telemetry(&telemetry::AiFullDetail {
            provider_id: id.to_owned(),
            used: peak,
            ..Default::default()
        })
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
