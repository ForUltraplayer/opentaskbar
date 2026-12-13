use crate::ui::flyout::FlyoutButton;
use crate::widgets::*;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct GitStatusDisplay {
    pub repository_name: Option<String>,
    pub branch: Option<String>,
    pub ahead: Option<u32>,
    pub behind: Option<u32>,
    pub changed_files: Option<usize>,
    pub last_commit_sha: Option<String>,
    pub last_commit_subject: Option<String>,
    pub state_key: &'static str,
    pub stale: bool,
}

pub(crate) fn git_status_display_from_shared(
    cache: &std::sync::Arc<std::sync::Mutex<telemetry::GitStatusCache>>,
) -> GitStatusDisplay {
    let guard = match cache.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    let snapshot = guard.snapshot.as_ref();
    GitStatusDisplay {
        repository_name: snapshot.map(|value| value.repository_name.clone()),
        branch: snapshot.and_then(|value| value.branch.clone()),
        ahead: snapshot.and_then(|value| value.ahead),
        behind: snapshot.and_then(|value| value.behind),
        changed_files: snapshot.map(|value| value.changed_files),
        last_commit_sha: snapshot
            .and_then(|value| value.last_commit.as_ref())
            .map(|value| value.short_sha.clone()),
        last_commit_subject: snapshot
            .and_then(|value| value.last_commit.as_ref())
            .map(|value| value.subject.clone()),
        state_key: git_status_state_key(guard.state),
        stale: guard.state == telemetry::GitStatusState::Stale,
    }
}

pub(crate) fn git_status_state_key(state: telemetry::GitStatusState) -> &'static str {
    match state {
        telemetry::GitStatusState::Idle | telemetry::GitStatusState::Loading => "GitStatusLoading",
        telemetry::GitStatusState::Unconfigured => "GitStatusChooseRepository",
        telemetry::GitStatusState::Available => "GitStatusAvailable",
        telemetry::GitStatusState::Stale => "GitStatusStale",
        telemetry::GitStatusState::NotRepository => "GitStatusNotRepository",
        telemetry::GitStatusState::GitUnavailable => "GitStatusGitUnavailable",
        telemetry::GitStatusState::Failed => "GitStatusFailed",
    }
}

pub(crate) fn git_status_chip_text(
    display: &GitStatusDisplay,
    settings: &DockSettings,
) -> (String, String) {
    let primary = if settings.git_status_show_branch() {
        display
            .branch
            .clone()
            .or_else(|| display.repository_name.clone())
    } else {
        display.repository_name.clone()
    }
    .unwrap_or_else(|| loc::t("WidgetGitStatus"));

    let Some(changed_files) = display.changed_files else {
        return (primary, loc::t(display.state_key));
    };
    let mut details = Vec::new();
    if let (Some(ahead), Some(behind)) = (display.ahead, display.behind) {
        let sync = match (ahead, behind) {
            (0, 0) => None,
            (ahead, 0) => Some(format!("↑{ahead}")),
            (0, behind) => Some(format!("↓{behind}")),
            (ahead, behind) => Some(format!("↑{ahead} · ↓{behind}")),
        };
        details.extend(sync);
    }
    if settings.git_status_show_changes() {
        details.push(if changed_files == 0 {
            loc::t("GitStatusClean")
        } else {
            loc::t_fmt("GitStatusChangedFiles", &[&changed_files.to_string()])
        });
    }
    if display.stale {
        details.push(loc::t(display.state_key));
    }
    let secondary = if details.is_empty() {
        loc::t(display.state_key)
    } else {
        details.join(" · ")
    };
    (primary, secondary)
}

/// Instance index of a Git Status chip id: plain `gitstatus` is 0,
/// `gitstatus:<n>` is n (1-based over the extra repositories).
pub(crate) fn git_status_instance_index(id: &str) -> Option<usize> {
    let trimmed = id.trim();
    if trimmed.eq_ignore_ascii_case("gitstatus") {
        return Some(0);
    }
    opentaskbar_core::settings::parse_git_status_instance_id(trimmed)
}

impl WidgetRuntime {
    /// Repository path for one chip id (primary path or the matching extra).
    pub(crate) fn git_status_path_for_id(settings: &DockSettings, id: &str) -> String {
        match git_status_instance_index(id) {
            Some(0) | None => settings.git_status_repo_path(),
            Some(index) => settings
                .git_status_extra_repo_paths()
                .get(index - 1)
                .cloned()
                .unwrap_or_default(),
        }
    }

    fn ensure_git_status_extra_caches(&mut self, count: usize) {
        self.git_status_extra.resize_with(count, || {
            std::sync::Arc::new(std::sync::Mutex::new(telemetry::GitStatusCache::default()))
        });
    }

    /// Cache of one chip; `None` until the extra caches are sized by a poll.
    pub(crate) fn git_status_cache_for_id(
        &self,
        id: &str,
    ) -> Option<std::sync::Arc<std::sync::Mutex<telemetry::GitStatusCache>>> {
        match git_status_instance_index(id) {
            Some(0) | None => Some(std::sync::Arc::clone(&self.git_status)),
            Some(index) => self.git_status_extra.get(index - 1).cloned(),
        }
    }

    pub(crate) fn git_status_display_for_id(&self, id: &str) -> GitStatusDisplay {
        match self.git_status_cache_for_id(id) {
            Some(cache) => git_status_display_from_shared(&cache),
            None => GitStatusDisplay {
                state_key: "GitStatusLoading",
                ..GitStatusDisplay::default()
            },
        }
    }

    /// Polls the primary repository and each extra (bounded by the settings
    /// cap) through the existing per-cache refresh guards.
    pub(crate) fn poll_git_status(&mut self, settings: &DockSettings, force: bool) {
        let extras = settings.git_status_extra_repo_paths();
        self.ensure_git_status_extra_caches(extras.len());
        telemetry::refresh_git_status(
            &self.git_status,
            &settings.git_status_repo_path(),
            settings.git_status_refresh_seconds(),
            force,
        );
        for (cache, path) in self.git_status_extra.iter().zip(&extras) {
            telemetry::refresh_git_status(
                cache,
                path,
                settings.git_status_refresh_seconds(),
                force,
            );
        }
    }

    /// Refreshes only the clicked chip's repository (middle-click / flyout).
    /// Other instances keep their own schedules; a background poll covers them.
    pub(crate) fn refresh_git_status_instance(
        &mut self,
        id: &str,
        settings: &DockSettings,
        force: bool,
    ) {
        let extras = settings.git_status_extra_repo_paths();
        self.ensure_git_status_extra_caches(extras.len());
        let path = Self::git_status_path_for_id(settings, id);
        if let Some(cache) = self.git_status_cache_for_id(id) {
            telemetry::refresh_git_status(
                &cache,
                &path,
                settings.git_status_refresh_seconds(),
                force,
            );
        }
    }

    pub(crate) fn git_status_spec(
        &self,
        display: &GitStatusDisplay,
        settings: &DockSettings,
        is_dark: bool,
    ) -> FlyoutSpec {
        let mut blocks = vec![FlyoutBlock::HeroHeader {
            glyph: 0xe756,
            glyph_color: design::palette(is_dark).widget_accent,
            title: loc::t("WidgetGitStatus"),
            subtitle: Some(
                display
                    .repository_name
                    .clone()
                    .unwrap_or_else(|| loc::t(display.state_key)),
            ),
            right_value: display.branch.clone(),
        }];
        if let Some(branch) = &display.branch {
            blocks.push(FlyoutBlock::StatRow {
                label: loc::t("GitStatusBranch"),
                value: branch.clone(),
            });
        }
        if let (Some(ahead), Some(behind)) = (display.ahead, display.behind) {
            blocks.push(FlyoutBlock::StatRow {
                label: loc::t("GitStatusSync"),
                value: format!("↑{ahead} · ↓{behind}"),
            });
        }
        if let Some(changed_files) = display.changed_files {
            blocks.push(FlyoutBlock::StatRow {
                label: loc::t("GitStatusChanges"),
                value: if changed_files == 0 {
                    loc::t("GitStatusClean")
                } else {
                    loc::t_fmt("GitStatusChangedFiles", &[&changed_files.to_string()])
                },
            });
        }
        if let Some(commit_sha) = &display.last_commit_sha {
            blocks.push(FlyoutBlock::StatRow {
                label: loc::t("GitStatusLastCommit"),
                value: commit_sha.clone(),
            });
        }
        if let Some(subject) = &display.last_commit_subject {
            blocks.push(FlyoutBlock::Note(subject.clone()));
        }
        if display.changed_files.is_none() || display.stale {
            blocks.push(FlyoutBlock::Note(loc::t(display.state_key)));
        }
        let mut actions = Vec::new();
        if !settings.git_status_repo_path().is_empty() || display.repository_name.is_some() {
            actions.push(
                FlyoutButton::new(1, loc::t("GitStatusOpenRepository"), false).with_glyph(0xE8A7),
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
