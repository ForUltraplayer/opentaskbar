use crate::*;
use opentaskbar_core::i18n::StrTranslationExt as _;
use std::borrow::Cow;

fn review_request_increased(previous: Option<u32>, current: u32) -> bool {
    previous.is_some_and(|previous| current > previous)
}

pub const GITHUB_FLYOUT_ITEM_ID_BASE: u32 = 100;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitHubActivityDisplay {
    pub repository: Option<String>,
    pub account_login: Option<String>,
    pub open_pull_requests: Option<u32>,
    pub open_issues: Option<u32>,
    pub reviews_requested: Option<u32>,
    pub pull_requests: Vec<telemetry::GitHubItemSummary>,
    pub issues: Vec<telemetry::GitHubItemSummary>,
    pub reviews: Vec<telemetry::GitHubItemSummary>,
    pub latest_workflow: Option<telemetry::GitHubWorkflowSummary>,
    pub state_key: &'static str,
    pub stale: bool,
}

impl GitHubActivityDisplay {
    /// Explicit open-issue count so missing readings never fabricate `"0"`.
    #[must_use]
    pub fn issue_count(&self) -> IssueCount {
        IssueCount::from_option(self.open_issues.map(u64::from))
    }

    /// Returns the validated GitHub HTML URL for `(column, index)` (`0 = PRs, 1 = Issues, 2 = Reviews`).
    #[must_use]
    pub fn item_url(&self, column: usize, index: usize) -> Option<&str> {
        let list = match column {
            0 => &self.pull_requests,
            1 => &self.issues,
            2 => &self.reviews,
            _ => return None,
        };
        list.get(index)
            .map(|item| item.html_url.as_str())
            .filter(|url| telemetry::is_safe_github_html_url(url))
    }

    /// Resolves a clickable flyout item ID in `100..115` to its validated GitHub HTML URL.
    #[must_use]
    pub fn item_url_for_flyout_id(&self, id: u32) -> Option<&str> {
        let offset = usize::try_from(id.checked_sub(GITHUB_FLYOUT_ITEM_ID_BASE)?).ok()?;
        let col = offset / telemetry::GITHUB_MAX_ITEMS_PER_COLUMN;
        let idx = offset % telemetry::GITHUB_MAX_ITEMS_PER_COLUMN;
        self.item_url(col, idx)
    }
}

pub fn github_activity_display_from_shared(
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
        pull_requests: snapshot
            .map(|value| value.pull_requests.clone())
            .unwrap_or_default(),
        issues: snapshot
            .map(|value| value.issues.clone())
            .unwrap_or_default(),
        reviews: snapshot
            .map(|value| value.reviews.clone())
            .unwrap_or_default(),
        latest_workflow: snapshot.and_then(|value| value.latest_workflow.clone()),
        state_key: github_activity_state_key(guard.state),
        stale: guard.state != telemetry::GitHubActivityState::Available && snapshot.is_some(),
    }
}

pub fn github_activity_state_key(state: telemetry::GitHubActivityState) -> &'static str {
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

pub fn github_activity_chip_text(display: &GitHubActivityDisplay) -> (String, String) {
    let repository = display
        .repository
        .as_deref()
        .and_then(|repository| repository.rsplit('/').next())
        .unwrap_or_default();
    let top = if repository.is_empty() {
        loc::t(loc::Key::WidgetGitHubActivity).to_owned()
    } else {
        repository.to_owned()
    };
    let bottom = if display.stale {
        loc::t(display.state_key)
    } else if let Some(workflow) = &display.latest_workflow {
        loc::t(workflow.status_key)
    } else {
        loc::t(display.state_key)
    }
    .to_owned();
    (top, bottom)
}

pub fn github_activity_tooltip(display: &GitHubActivityDisplay) -> String {
    let (top, bottom) = github_activity_chip_text(display);
    if display.open_pull_requests.is_some() && display.issue_count() == IssueCount::Unknown {
        format!(
            "{top} · {bottom} · {}",
            loc::t(loc::Key::GitHubIssuesUnknown)
        )
    } else {
        format!("{top} · {bottom}")
    }
}

/// Instance index of a GitHub Activity chip id: plain `githubactivity` is 0,
/// `githubactivity:<n>` is n (1-based over the extra usernames).
pub fn github_activity_instance_index(id: &str) -> Option<usize> {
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
    pub fn github_activity_cache_for_id(
        &self,
        id: &str,
    ) -> Option<std::sync::Arc<std::sync::Mutex<telemetry::GitHubActivityCache>>> {
        match github_activity_instance_index(id) {
            Some(0) | None => Some(std::sync::Arc::clone(&self.github_activity)),
            Some(index) => self.github_activity_extra.get(index - 1).cloned(),
        }
    }

    pub fn github_activity_display_for_id(&self, id: &str) -> GitHubActivityDisplay {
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
    pub fn poll_github_activity(&mut self, settings: &DockSettings, force: bool) {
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
    pub fn refresh_github_activity_instance(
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

    pub fn poll_github_activity_review_alerts(&mut self, settings: &DockSettings) {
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
            let message = loc::t(
                loc::Key::GitHubActivityReviewAlert.arg(&snapshot.reviews_requested.to_string()),
            );
            if !opentaskbar_platform::toast::show_info_toast(&message) {
                opentaskbar_core::log::warn(
                    "GitHub Activity review alert could not be shown as a Windows toast.",
                );
            }
        }
    }

    pub fn github_activity_spec(
        &self,
        display: &GitHubActivityDisplay,
        settings: &DockSettings,
        is_dark: bool,
    ) -> FlyoutSpec {
        let mut blocks = vec![FlyoutBlock::GalleryHeader {
            glyph: 0xe943,
            glyph_color: opentaskbar_design::active_palette(is_dark).widget_accent,
            title: loc::t(loc::Key::WidgetGitHubActivity).to_owned(),
            right_caption: display
                .latest_workflow
                .as_ref()
                .map(|workflow| loc::t(workflow.status_key).to_owned()),
        }];
        if let Some(repo) = &display.repository {
            blocks.push(FlyoutBlock::Note(Cow::Owned(repo.clone())));
        }
        if let (Some(pull_requests), Some(issues), Some(reviews)) = (
            display.open_pull_requests,
            display.open_issues,
            display.reviews_requested,
        ) {
            blocks.push(FlyoutBlock::MetricColumns(vec![
                (
                    loc::t(loc::Key::GitHubActivityPullRequests).to_owned(),
                    pull_requests.to_string(),
                ),
                (
                    loc::t(loc::Key::GitHubActivityIssues).to_owned(),
                    issues.to_string(),
                ),
                (
                    loc::t(loc::Key::GitHubActivityReviews).to_owned(),
                    reviews.to_string(),
                ),
            ]));
            let open_badge = loc::t(loc::Key::GitHubActivityOpenItemTooltip);
            let sections: [(usize, &str, &[telemetry::GitHubItemSummary]); 3] = [
                (0, "GitHubActivityPullRequests", &display.pull_requests),
                (1, "GitHubActivityIssues", &display.issues),
                (2, "GitHubActivityReviews", &display.reviews),
            ];
            for (col, title_key, items) in sections {
                if items.is_empty() {
                    continue;
                }
                blocks.push(FlyoutBlock::Note(loc::t(title_key.cow())));
                for (idx, item) in items
                    .iter()
                    .take(telemetry::GITHUB_MAX_ITEMS_PER_COLUMN)
                    .enumerate()
                {
                    let id = GITHUB_FLYOUT_ITEM_ID_BASE
                        + (col * telemetry::GITHUB_MAX_ITEMS_PER_COLUMN + idx) as u32;
                    blocks.push(FlyoutBlock::ActionRow {
                        id,
                        title: format!("#{} {}", item.number, item.title),
                        subtitle: None,
                        badge: Some(open_badge.to_owned()),
                        icon: None,
                        destructive: false,
                    });
                }
            }
        }
        if let Some(workflow) = &display.latest_workflow {
            blocks.push(FlyoutBlock::StatRow {
                label: Cow::Owned(workflow.title.clone()),
                value: loc::t(workflow.status_key).to_owned(),
            });
        } else if display.open_pull_requests.is_some() {
            if !display.stale {
                blocks.push(FlyoutBlock::Note(loc::t(display.state_key.cow())));
            }
            blocks.push(FlyoutBlock::Note(Cow::Borrowed(loc::t(
                loc::Key::GitHubActivityNoWorkflow,
            ))));
        }
        if let Some(login) = &display.account_login {
            blocks.push(FlyoutBlock::StatRow {
                label: Cow::Borrowed(loc::t(loc::Key::GitHubActivityAccount)),
                value: format!("@{login}"),
            });
        }
        if display.open_pull_requests.is_none() {
            let kind = match display.state_key {
                "GitHubActivityTokenMissing" => flyout::FlyoutStateKind::Unconfigured,
                "GitHubActivityLoading" => flyout::FlyoutStateKind::Loading,
                _ => flyout::FlyoutStateKind::Error,
            };
            blocks.push(FlyoutBlock::StateBanner {
                kind,
                title: loc::t(display.state_key.cow()),
                detail: None,
                action_id: (kind == flyout::FlyoutStateKind::Error).then_some(2),
                action_label: (kind == flyout::FlyoutStateKind::Error)
                    .then(|| loc::t(loc::Key::FlyoutRetry).to_owned()),
            });
        } else if display.stale {
            blocks.push(FlyoutBlock::StateBanner {
                kind: flyout::FlyoutStateKind::Stale,
                title: Cow::Borrowed(loc::t(loc::Key::FlyoutDelayedData)),
                detail: Some(loc::t(display.state_key).to_owned()),
                action_id: Some(2),
                action_label: Some(loc::t(loc::Key::FlyoutRetry).to_owned()),
            });
        }
        let _ = settings;
        FlyoutSpec {
            atmosphere: None,
            title: Cow::Borrowed(""),
            subtitle: None,
            width_dips: 364.0,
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

    #[test]
    fn github_display_maps_flyout_ids_and_validates_urls() {
        let display = GitHubActivityDisplay {
            repository: Some("alztrk/opentaskbar".to_owned()),
            account_login: Some("alztrk".to_owned()),
            open_pull_requests: Some(2),
            open_issues: Some(1),
            reviews_requested: Some(1),
            pull_requests: vec![
                telemetry::GitHubItemSummary {
                    number: 412,
                    title: "Add 3-column card".to_owned(),
                    html_url: "https://github.com/alztrk/opentaskbar/pull/412".to_owned(),
                },
                telemetry::GitHubItemSummary {
                    number: 413,
                    title: "Spoofed URL".to_owned(),
                    html_url: "https://evil.example/pull/413".to_owned(),
                },
            ],
            issues: vec![telemetry::GitHubItemSummary {
                number: 88,
                title: "Fix blur".to_owned(),
                html_url: "https://github.com/alztrk/opentaskbar/issues/88".to_owned(),
            }],
            reviews: vec![telemetry::GitHubItemSummary {
                number: 401,
                title: "Review me".to_owned(),
                html_url: "https://github.com/alztrk/opentaskbar/pull/401".to_owned(),
            }],
            latest_workflow: None,
            state_key: "GitHubActivityAvailable",
            stale: false,
        };
        assert_eq!(
            display.item_url_for_flyout_id(100),
            Some("https://github.com/alztrk/opentaskbar/pull/412")
        );
        assert_eq!(display.item_url_for_flyout_id(101), None);
        assert_eq!(
            display.item_url_for_flyout_id(105),
            Some("https://github.com/alztrk/opentaskbar/issues/88")
        );
        assert_eq!(
            display.item_url_for_flyout_id(110),
            Some("https://github.com/alztrk/opentaskbar/pull/401")
        );
        assert_eq!(display.item_url_for_flyout_id(99), None);
        assert_eq!(display.item_url_for_flyout_id(115), None);

        let runtime = WidgetRuntime::default();
        let settings = DockSettings::default();
        let spec = runtime.github_activity_spec(&display, &settings, true);
        let row_ids: Vec<u32> = spec
            .blocks
            .iter()
            .filter_map(|block| match block {
                FlyoutBlock::ActionRow { id, .. } => Some(*id),
                _ => None,
            })
            .collect();
        assert_eq!(row_ids, vec![100, 101, 105, 110]);
    }

    #[test]
    fn issue_count_semantics_never_fabricate_zero_and_show_zero_when_known() {
        assert_eq!(
            IssueCount::Known(0).display_text(None, format::compact_count),
            ("0".to_owned(), false)
        );
        assert_eq!(
            IssueCount::Unknown.display_text(None, format::compact_count),
            ("–".to_owned(), true)
        );
        assert_eq!(
            IssueCount::Unknown.display_text(Some(9), format::compact_count),
            ("9".to_owned(), true)
        );

        let missing_issues = GitHubActivityDisplay {
            repository: Some("alztrk/opentaskbar".to_owned()),
            open_pull_requests: Some(4),
            open_issues: None,
            state_key: "GitHubActivityAvailable",
            ..GitHubActivityDisplay::default()
        };
        assert!(matches!(
            crate::chips::githubactivity_pr_issues_chip_from_display(&missing_issues, None),
            WidgetChipSpec::GitHubPrIssues {
                ref prs,
                ref issues,
                available: true,
                issues_muted: true,
            } if prs == "4" && issues == "–"
        ));
        assert!(matches!(
            crate::chips::githubactivity_pr_issues_chip_from_display(&missing_issues, Some(12)),
            WidgetChipSpec::GitHubPrIssues {
                ref prs,
                ref issues,
                available: true,
                issues_muted: true,
            } if prs == "4" && issues == "12"
        ));
        assert!(matches!(
            crate::chips::githubactivity_dev_pill_from_display(&missing_issues, None),
            WidgetChipSpec::IslandDevPill {
                icon: IslandDevIcon::PullRequest,
                ref primary,
                secondary: Some(ref issues),
                secondary_icon: Some(IslandDevIcon::Issue),
                ..
            } if primary == "4" && issues == "–"
        ));
        assert!(
            github_activity_tooltip(&missing_issues)
                .contains(loc::t(loc::Key::GitHubIssuesUnknown)),
            "tooltip should explain when issue count is unavailable"
        );

        let zero_issues = GitHubActivityDisplay {
            open_issues: Some(0),
            ..missing_issues
        };
        assert!(matches!(
            crate::chips::githubactivity_pr_issues_chip_from_display(&zero_issues, None),
            WidgetChipSpec::GitHubPrIssues {
                ref prs,
                ref issues,
                available: true,
                issues_muted: false,
            } if prs == "4" && issues == "0"
        ));
        assert!(matches!(
            crate::chips::githubactivity_dev_pill_from_display(&zero_issues, None),
            WidgetChipSpec::IslandDevPill {
                icon: IslandDevIcon::PullRequest,
                ref primary,
                secondary: Some(ref issues),
                secondary_icon: Some(IslandDevIcon::Issue),
                ..
            } if primary == "4" && issues == "0"
        ));
        assert!(
            !github_activity_tooltip(&zero_issues).contains(loc::t(loc::Key::GitHubIssuesUnknown)),
            "tooltip must not flag zero known issues as unavailable"
        );
    }
}
