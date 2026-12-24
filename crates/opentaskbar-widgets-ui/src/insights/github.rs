//! Contribution calendar of the repository activity flyout.

use std::borrow::Cow;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use opentaskbar_core::i18n as loc;
use opentaskbar_core::settings::{DockSettings, WidgetInsight};
use opentaskbar_ui::flyout::FlyoutBlock;
use opentaskbar_widgets::insights::github::{
    CONTRIBUTION_BASE_BACKOFF, CONTRIBUTION_POLL_INTERVAL, ContributionFetchGate,
    ContributionGateInput, build_contribution_grid, evaluate_fetch_gate, next_retry_delay,
};

use crate::insights::{PollContext, heading};
use crate::{WidgetRuntime, telemetry};

#[derive(Default)]
struct ContributionCache {
    in_flight: bool,
    generation: u64,
    next_allowed: Option<Instant>,
    failures: u8,
    data: Option<Arc<telemetry::DeveloperData>>,
    error: Option<telemetry::DeveloperError>,
}

#[derive(Default)]
pub struct State {
    cache: Arc<Mutex<ContributionCache>>,
}

pub(super) fn poll(rt: &mut WidgetRuntime, settings: &DockSettings, context: PollContext) {
    let setting_enabled = settings.insight_enabled(WidgetInsight::GitHubContributions);
    if !setting_enabled {
        if let Ok(mut guard) = rt.insights.github.cache.lock()
            && (guard.data.is_some()
                || guard.error.is_some()
                || guard.in_flight
                || guard.next_allowed.is_some())
        {
            guard.generation = guard.generation.wrapping_add(1);
            guard.in_flight = false;
            guard.next_allowed = None;
            guard.failures = 0;
            guard.data = None;
            guard.error = None;
        }
        return;
    }

    let widget_enabled = settings.is_widget_enabled("githubactivity");
    let activity_widget_enabled = settings.is_widget_enabled("dev_github_activity");

    let (in_flight, next_allowed) = {
        let Ok(guard) = rt.insights.github.cache.lock() else {
            return;
        };
        (guard.in_flight, guard.next_allowed)
    };

    // Fast pre-check before touching the filesystem for credential metadata.
    let pre_gate = evaluate_fetch_gate(ContributionGateInput {
        setting_enabled,
        widget_enabled,
        activity_widget_enabled,
        has_credential: true,
        remote_allowed: context.remote_allowed,
        in_flight,
        now: context.now,
        next_allowed,
    });
    if pre_gate != ContributionFetchGate::Fetch {
        return;
    }

    let has_credential = telemetry::github_saved_secret_stamp().is_some()
        || !telemetry::github_cli_probe_is_fresh_miss();
    let gate = evaluate_fetch_gate(ContributionGateInput {
        setting_enabled,
        widget_enabled,
        activity_widget_enabled,
        has_credential,
        remote_allowed: context.remote_allowed,
        in_flight,
        now: context.now,
        next_allowed,
    });

    if gate == ContributionFetchGate::NoCredential {
        if let Ok(mut guard) = rt.insights.github.cache.lock() {
            guard.data = None;
            guard.error = Some(telemetry::DeveloperError::Unconfigured);
            guard.next_allowed = Some(context.now + CONTRIBUTION_BASE_BACKOFF);
        }
        return;
    }
    if gate != ContributionFetchGate::Fetch {
        return;
    }

    let generation = {
        let Ok(mut guard) = rt.insights.github.cache.lock() else {
            return;
        };
        if guard.in_flight || guard.next_allowed.is_some_and(|next| context.now < next) {
            return;
        }
        guard.in_flight = true;
        guard.generation
    };

    let cache = Arc::clone(&rt.insights.github.cache);
    let spawn_result = telemetry::spawn_named(
        "github-contributions-insight".to_owned(),
        Box::new(move || {
            let active = || {
                cache
                    .lock()
                    .is_ok_and(|guard| guard.generation == generation)
            };
            let mut results = telemetry::fetch_developer_group(
                &[telemetry::DeveloperWidget::GitHubActivity],
                "",
                &[],
                &active,
            );
            let result = results
                .pop()
                .map_or(Err(telemetry::DeveloperError::Unavailable), |(_, res)| res);

            let Ok(mut guard) = cache.lock() else {
                return;
            };
            if guard.generation != generation {
                return;
            }
            guard.in_flight = false;
            let now = Instant::now();
            match result {
                Ok(data) => {
                    guard.data = Some(Arc::new(data));
                    guard.error = None;
                    guard.failures = 0;
                    guard.next_allowed = Some(now + CONTRIBUTION_POLL_INTERVAL);
                }
                Err(error) => {
                    if matches!(
                        error,
                        telemetry::DeveloperError::Unconfigured
                            | telemetry::DeveloperError::Unauthorized
                            | telemetry::DeveloperError::Forbidden
                    ) {
                        guard.data = None;
                    }
                    guard.error = Some(error);
                    guard.failures = guard.failures.saturating_add(1);
                    let rate_limit = match error {
                        telemetry::DeveloperError::RateLimited(delay) => Some(delay),
                        _ => None,
                    };
                    let delay = if matches!(
                        error,
                        telemetry::DeveloperError::Unconfigured
                            | telemetry::DeveloperError::Unauthorized
                    ) {
                        CONTRIBUTION_POLL_INTERVAL
                    } else {
                        next_retry_delay(guard.failures, rate_limit)
                    };
                    guard.next_allowed = Some(now + delay);
                }
            }
        }),
    );

    if spawn_result.is_err()
        && let Ok(mut guard) = rt.insights.github.cache.lock()
        && guard.generation == generation
    {
        guard.in_flight = false;
        guard.error = Some(telemetry::DeveloperError::Unavailable);
        guard.next_allowed = Some(context.now + CONTRIBUTION_BASE_BACKOFF);
    }
}

pub(super) fn blocks(
    rt: &WidgetRuntime,
    settings: &DockSettings,
    _is_dark: bool,
) -> Vec<FlyoutBlock> {
    if !settings.insight_enabled(WidgetInsight::GitHubContributions) {
        return Vec::new();
    }

    let (data, error, loading) = if settings.is_widget_enabled("dev_github_activity") {
        let (data, error) =
            crate::developer::snapshot(telemetry::DeveloperWidget::GitHubActivity, settings);
        (data, error, crate::developer::github_activity_loading())
    } else {
        match rt.insights.github.cache.lock() {
            Ok(guard) => (guard.data.clone(), guard.error, guard.in_flight),
            Err(_) => (None, Some(telemetry::DeveloperError::Unavailable), false),
        }
    };

    let mut out = vec![heading(loc::Key::GitHubContributionCalendar)];

    if let Some(data) = data
        && let telemetry::DeveloperData::GitHubActivity {
            flyout_cells,
            flyout_total,
            ..
        } = data.as_ref()
        && let Some(grid) = build_contribution_grid(flyout_cells, *flyout_total)
    {
        out.push(FlyoutBlock::HeatmapGrid {
            label: loc::t(loc::Key::DeveloperContributionsTotal.arg(&grid.total.to_string())),
            palette: opentaskbar_design::HeatmapPalette::GitHubGreen,
            rows: grid.rows,
            cols: grid.cols,
            cells: grid.cells,
            less_label: loc::t(loc::Key::DeveloperHeatmapLess).to_owned(),
            more_label: loc::t(loc::Key::DeveloperHeatmapMore).to_owned(),
        });
        return out;
    }

    let note_key = if loading {
        loc::Key::GitHubActivityLoading
    } else if matches!(
        error,
        Some(telemetry::DeveloperError::Unconfigured | telemetry::DeveloperError::Unauthorized)
    ) {
        loc::Key::GitHubContributionCalendarSignIn
    } else {
        loc::Key::GitHubContributionCalendarUnavailable
    };
    out.push(FlyoutBlock::Note(Cow::Borrowed(loc::t(note_key))));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_empty_when_setting_is_off() {
        let rt = WidgetRuntime::default();
        let settings = DockSettings::default();
        assert_eq!(blocks(&rt, &settings, true), Vec::<FlyoutBlock>::new());
    }

    #[test]
    fn renders_all_zero_calendar_and_distinct_error_states() {
        let rt = WidgetRuntime::default();
        let mut settings = DockSettings::default();
        settings.set_insight_enabled(WidgetInsight::GitHubContributions, true);

        // No credential -> SignIn note.
        if let Ok(mut guard) = rt.insights.github.cache.lock() {
            guard.error = Some(telemetry::DeveloperError::Unconfigured);
        }
        let sign_in = blocks(&rt, &settings, true);
        assert_eq!(sign_in.len(), 2);
        assert_eq!(
            sign_in[1],
            FlyoutBlock::Note(Cow::Borrowed(loc::t(
                loc::Key::GitHubContributionCalendarSignIn
            )))
        );

        // Loading -> Loading note.
        if let Ok(mut guard) = rt.insights.github.cache.lock() {
            guard.in_flight = true;
            guard.error = None;
        }
        let loading = blocks(&rt, &settings, true);
        assert_eq!(
            loading[1],
            FlyoutBlock::Note(Cow::Borrowed(loc::t(loc::Key::GitHubActivityLoading)))
        );

        // All-zero calendar is valid data and renders a HeatmapGrid.
        if let Ok(mut guard) = rt.insights.github.cache.lock() {
            guard.in_flight = false;
            guard.data = Some(Arc::new(telemetry::DeveloperData::GitHubActivity {
                login: "user".to_owned(),
                today: 0,
                week: 0,
                month: 0,
                year: 0,
                streak: 0,
                dock_cells: [0; telemetry::HEATMAP_DOCK_DAYS],
                flyout_cells: vec![0; telemetry::HEATMAP_FLYOUT_DAYS],
                flyout_total: 0,
                island_cells: vec![0; telemetry::HEATMAP_ISLAND_DAYS],
                island_start_day: 0,
            }));
        }
        let rendered = blocks(&rt, &settings, true);
        assert_eq!(rendered.len(), 2);
        assert!(matches!(
            rendered[1],
            FlyoutBlock::HeatmapGrid {
                rows: 7,
                cols: 20,
                ..
            }
        ));
    }
}
