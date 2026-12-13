use crate::ui::flyout::FlyoutButton;
use crate::widgets::*;

fn review_request_increased(previous: Option<u32>, current: u32) -> bool {
    previous.is_some_and(|previous| current > previous)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct GitHubActivityDisplay {
    pub repository: Option<String>,
    pub account_login: Option<String>,
    pub open_pull_requests: Option<u32>,
    pub open_issues: Option<u32>,
    pub reviews_requested: Option<u32>,
    pub latest_workflow: Option<telemetry::GitHubWorkflowSummary>,
    pub state_key: &'static str,
    pub stale: bool,
}

pub(crate) fn github_activity_display_from_shared(
    cache: &std::sync::Arc<std::sync::Mutex<telemetry::GitHubActivityCache>>,
) -> GitHubActivityDisplay {
    let guard = match cache.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    let snapshot = guard.snapshot.as_ref();
    GitHubActivityDisplay {
        repository: snapshot.map(|value| value.repository.clone()),
        account_login: snapshot.map(|value| value.account_login.clone()),
        open_pull_requests: snapshot.map(|value| value.open_pull_requests),
        open_issues: snapshot.map(|value| value.open_issues),
        reviews_requested: snapshot.map(|value| value.reviews_requested),
        latest_workflow: snapshot.and_then(|value| value.latest_workflow.clone()),
        state_key: github_activity_state_key(guard.state),
        stale: guard.state != telemetry::GitHubActivityState::Available && snapshot.is_some(),
    }
}

pub(crate) fn github_activity_state_key(state: telemetry::GitHubActivityState) -> &'static str {
    match state {
        telemetry::GitHubActivityState::Idle | telemetry::GitHubActivityState::Loading => {
            "GitHubActivityLoading"
        }
        telemetry::GitHubActivityState::Unconfigured => "GitHubActivityTokenMissing",
        telemetry::GitHubActivityState::Available => "GitHubActivityAvailable",
        telemetry::GitHubActivityState::InvalidToken => "GitHubActivityInvalidToken",
        telemetry::GitHubActivityState::PermissionDenied => "GitHubActivityPermissionDenied",
        telemetry::GitHubActivityState::RepositoryUnavailable => {
            "GitHubActivityRepositoryUnavailable"
        }
        telemetry::GitHubActivityState::RateLimited => "GitHubActivityRateLimited",
        telemetry::GitHubActivityState::Failed => "GitHubActivityFailed",
    }
}

pub(crate) fn github_activity_chip_text(display: &GitHubActivityDisplay) -> (String, String) {
    let repository = display
        .repository
        .as_deref()
        .and_then(|repository| repository.rsplit('/').next())
        .unwrap_or_default();
    let top = if repository.is_empty() {
        loc::t("WidgetGitHubActivity")
    } else {
        repository.to_owned()
    };
    let bottom = if display.stale {
        loc::t(display.state_key)
    } else if let Some(workflow) = &display.latest_workflow {
        loc::t(workflow.status_key)
    } else {
        loc::t(display.state_key)
    };
    (top, bottom)
}

/// Instance index of a GitHub Activity chip id: plain `githubactivity` is 0,
/// `githubactivity:<n>` is n (1-based over the extra usernames).
pub(crate) fn github_activity_instance_index(id: &str) -> Option<usize> {
    let trimmed = id.trim();
    if trimmed.eq_ignore_ascii_case("githubactivity") {
        return Some(0);
    }
    opentaskbar_core::settings::parse_github_activity_instance_id(trimmed)
}

impl WidgetRuntime {
    fn ensure_github_activity_extra_caches(&mut self, count: usize) {
        self.github_activity_extra.resize_with(count, || {
            std::sync::Arc::new(std::sync::Mutex::new(
                telemetry::GitHubActivityCache::default(),
            ))
        });
    }

    /// Cache of one chip; `None` until the extra caches are sized by a poll.
    pub(crate) fn github_activity_cache_for_id(
        &self,
        id: &str,
    ) -> Option<std::sync::Arc<std::sync::Mutex<telemetry::GitHubActivityCache>>> {
        match github_activity_instance_index(id) {
            Some(0) | None => Some(std::sync::Arc::clone(&self.github_activity)),
            Some(index) => self.github_activity_extra.get(index - 1).cloned(),
        }
    }

    pub(crate) fn github_activity_display_for_id(&self, id: &str) -> GitHubActivityDisplay {
        match self.github_activity_cache_for_id(id) {
            Some(cache) => github_activity_display_from_shared(&cache),
            None => GitHubActivityDisplay {
                state_key: "GitHubActivityLoading",
                ..GitHubActivityDisplay::default()
            },
        }
    }

    /// Polls the primary account and each extra username. Every cache keeps
    /// the configured refresh interval, so extras do not raise the per-user
    /// request rate (still at most four users at that cadence).
    pub(crate) fn poll_github_activity(&mut self, settings: &DockSettings, force: bool) {
        let extras = settings.github_activity_extra_usernames();
        self.ensure_github_activity_extra_caches(extras.len());
        telemetry::refresh_github_activity(
            &self.github_activity,
            &settings.github_activity_repositories(),
            settings.github_activity_credential_revision(),
            settings.github_activity_refresh_minutes(),
            force,
        );
        for (cache, username) in self.github_activity_extra.iter().zip(&extras) {
            telemetry::refresh_github_activity_user(
                cache,
                username,
                settings.github_activity_credential_revision(),
                settings.github_activity_refresh_minutes(),
                force,
            );
        }
    }

    /// Refreshes only the clicked chip (middle-click / flyout / island).
    pub(crate) fn refresh_github_activity_instance(
        &mut self,
        id: &str,
        settings: &DockSettings,
        force: bool,
    ) {
        let extras = settings.github_activity_extra_usernames();
        self.ensure_github_activity_extra_caches(extras.len());
        match github_activity_instance_index(id) {
            Some(0) | None => telemetry::refresh_github_activity(
                &self.github_activity,
                &settings.github_activity_repositories(),
                settings.github_activity_credential_revision(),
                settings.github_activity_refresh_minutes(),
                force,
            ),
            Some(index) => {
                if let (Some(username), Some(cache)) = (
                    extras.get(index - 1),
                    self.github_activity_extra.get(index - 1),
                ) {
                    telemetry::refresh_github_activity_user(
                        cache,
                        username,
                        settings.github_activity_credential_revision(),
                        settings.github_activity_refresh_minutes(),
                        force,
                    );
                }
            }
        }
    }

    pub(crate) fn poll_github_activity_review_alerts(&mut self, settings: &DockSettings) {
        let snapshot = self
            .github_activity
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .snapshot
            .clone();
        let Some(snapshot) = snapshot else {
            return;
        };
        let same_account = self.github_activity_alert_repository.as_deref()
            == Some(snapshot.repository.as_str())
            && self.github_activity_alert_account.as_deref()
                == Some(snapshot.account_login.as_str())
            && self.github_activity_alert_credential_revision
                == Some(settings.github_activity_credential_revision());
        if !same_account {
            self.github_activity_alert_repository = Some(snapshot.repository);
            self.github_activity_alert_account = Some(snapshot.account_login);
            self.github_activity_alert_credential_revision =
                Some(settings.github_activity_credential_revision());
            self.github_activity_alert_review_count = Some(snapshot.reviews_requested);
            return;
        }
        let should_notify = settings.github_activity_review_alerts()
            && review_request_increased(
                self.github_activity_alert_review_count,
                snapshot.reviews_requested,
            );
        self.github_activity_alert_review_count = Some(snapshot.reviews_requested);
        if should_notify {
            let message = loc::t_fmt(
                "GitHubActivityReviewAlert",
                &[&snapshot.reviews_requested.to_string()],
            );
            if !crate::platform::toast::show_info_toast(&message) {
                opentaskbar_core::log::warn(
                    "GitHub Activity review alert could not be shown as a Windows toast.",
                );
            }
        }
    }

    pub(crate) fn github_activity_spec(
        &self,
        display: &GitHubActivityDisplay,
        settings: &DockSettings,
        is_dark: bool,
    ) -> FlyoutSpec {
        let mut blocks = vec![FlyoutBlock::HeroHeader {
            glyph: 0xe943,
            glyph_color: design::palette(is_dark).widget_accent,
            title: loc::t("WidgetGitHubActivity"),
            subtitle: Some(
                display
                    .repository
                    .clone()
                    .unwrap_or_else(|| loc::t(display.state_key)),
            ),
            right_value: Some(display.latest_workflow.as_ref().map_or_else(
                || loc::t(display.state_key),
                |workflow| loc::t(workflow.status_key),
            )),
        }];
        if let (Some(pull_requests), Some(issues), Some(reviews)) = (
            display.open_pull_requests,
            display.open_issues,
            display.reviews_requested,
        ) {
            blocks.push(FlyoutBlock::MetricColumns(vec![
                (
                    loc::t("GitHubActivityPullRequests"),
                    pull_requests.to_string(),
                ),
                (loc::t("GitHubActivityIssues"), issues.to_string()),
                (loc::t("GitHubActivityReviews"), reviews.to_string()),
            ]));
        }
        if let Some(workflow) = &display.latest_workflow {
            blocks.push(FlyoutBlock::StatRow {
                label: workflow.title.clone(),
                value: loc::t(workflow.status_key),
            });
        } else if display.open_pull_requests.is_some() {
            blocks.push(FlyoutBlock::Note(loc::t("GitHubActivityNoWorkflow")));
        }
        if let Some(login) = &display.account_login {
            blocks.push(FlyoutBlock::StatRow {
                label: loc::t("GitHubActivityAccount"),
                value: format!("@{login}"),
            });
        }
        if display.open_pull_requests.is_none() || display.stale {
            blocks.push(FlyoutBlock::Note(loc::t(display.state_key)));
        }
        let mut actions = Vec::new();
        if !settings.github_activity_repository().is_empty() || display.repository.is_some() {
            actions.push(
                FlyoutButton::new(1, loc::t("GitHubActivityOpenRepository"), false)
                    .with_glyph(0xE8A7),
            );
        }
        actions.push(FlyoutButton::new(2, loc::t("AiUsageRefresh"), false).with_glyph(0xE72C));
        blocks.push(FlyoutBlock::ButtonBar(actions));
        FlyoutSpec {
            atmosphere: None,
            title: String::new(),
            subtitle: None,
            width_dips: 440.0,
            blocks,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn review_alert_only_triggers_after_a_known_count_increases() {
        assert!(!review_request_increased(None, 2));
        assert!(!review_request_increased(Some(2), 2));
        assert!(!review_request_increased(Some(3), 1));
        assert!(review_request_increased(Some(1), 2));
    }
}
