use crate::*;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitStatusDisplay {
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

pub fn git_status_display_from_shared(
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

pub fn git_status_state_key(state: telemetry::GitStatusState) -> &'static str {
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

pub fn git_status_chip_text(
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
    .unwrap_or_else(|| loc::t(loc::Key::WidgetGitStatus).to_owned());

    let Some(changed_files) = display.changed_files else {
        return (primary, loc::t(display.state_key).to_owned());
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
            loc::t(loc::Key::GitStatusClean).to_owned()
        } else {
            loc::t(loc::Key::GitStatusChangedFiles.arg(&changed_files.to_string()))
        });
    }
    if display.stale {
        details.push(loc::t(display.state_key).to_owned());
    }
    let secondary = if details.is_empty() {
        loc::t(display.state_key).to_owned()
    } else {
        details.join(" · ")
    };
    (primary, secondary)
}

/// Instance index of a Git Status chip id: plain `gitstatus` is 0,
/// `gitstatus:<n>` is n (1-based over the extra repositories).
pub fn git_status_instance_index(id: &str) -> Option<usize> {
    let trimmed = id.trim();
    if trimmed.eq_ignore_ascii_case("gitstatus") {
        return Some(0);
    }
    opentaskbar_core::settings::parse_git_status_instance_id(trimmed)
}

impl WidgetRuntime {
    /// Repository path for one chip id (primary path or the matching extra).
    pub fn git_status_path_for_id(settings: &DockSettings, id: &str) -> String {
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
    pub fn git_status_cache_for_id(
        &self,
        id: &str,
    ) -> Option<std::sync::Arc<std::sync::Mutex<telemetry::GitStatusCache>>> {
        match git_status_instance_index(id) {
            Some(0) | None => Some(std::sync::Arc::clone(&self.git_status)),
            Some(index) => self.git_status_extra.get(index - 1).cloned(),
        }
    }

    pub fn git_status_display_for_id(&self, id: &str) -> GitStatusDisplay {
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
    pub fn poll_git_status(&mut self, settings: &DockSettings, force: bool) {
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
    pub fn refresh_git_status_instance(&mut self, id: &str, settings: &DockSettings, force: bool) {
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

    pub fn git_status_spec(
        &self,
        display: &GitStatusDisplay,
        _settings: &DockSettings,
        is_dark: bool,
    ) -> FlyoutSpec {
        use crate::flyout_detail::{gallery, gallery_spec};
        use opentaskbar_ui::flyout::{GalleryInk, GalleryItem, GallerySurface, GalleryText};
        let tones = crate::flyout_detail::gallery_tones(is_dark);
        let status_summary = match display.changed_files {
            Some(0) => loc::t(loc::Key::GitStatusClean).to_owned(),
            Some(count) => loc::t(loc::Key::GitStatusChangedFiles.arg(&count.to_string())),
            None => loc::t(display.state_key).to_owned(),
        };
        let status_ink = match display.changed_files {
            Some(0) => GalleryInk::Tint(tones.mint),
            Some(_) => GalleryInk::Tint(tones.amber),
            None => GalleryInk::Sub,
        };
        let mut items = vec![GalleryItem::Head {
            glyph: 0xe943,
            tone: tones.blue,
            title: display
                .repository_name
                .clone()
                .unwrap_or_else(|| loc::t(loc::Key::WidgetGitStatus).to_owned()),
            right: None,
            select: None,
        }];
        if let Some(branch) = &display.branch {
            items.push(GalleryItem::Spread {
                left: GalleryText::new(branch.clone(), 24.0, true, GalleryInk::Text),
                right: Some(GalleryText::new(status_summary, 13.0, true, status_ink)),
                height: 32.0,
            });
        } else if display.changed_files.is_some() {
            items.push(GalleryItem::Message(status_summary));
        }
        if let (Some(ahead), Some(behind)) = (display.ahead, display.behind) {
            items.push(GalleryItem::Spread {
                left: GalleryText::new(
                    loc::t(loc::Key::GitStatusAheadBehind),
                    13.0,
                    false,
                    GalleryInk::Sub,
                ),
                right: Some(GalleryText::new(
                    format!("↑ {ahead}   ↓ {behind}"),
                    13.0,
                    true,
                    GalleryInk::Text,
                )),
                height: 20.3,
            });
        }
        if let Some(commit_sha) = &display.last_commit_sha {
            items.push(GalleryItem::Commit {
                sha: commit_sha.clone(),
                subject: display.last_commit_subject.clone().unwrap_or_default(),
            });
        } else if let Some(subject) = &display.last_commit_subject {
            items.push(GalleryItem::Message(subject.clone()));
        }
        let mut spec = gallery_spec(GallerySurface::Neutral, 360.0);
        let state_follows = display.changed_files.is_none() || display.stale;
        let last = items.len() - 1;
        for (index, item) in items.into_iter().enumerate() {
            let gap = if index == last && !state_follows {
                0.0
            } else {
                16.0
            };
            spec.blocks.push(gallery(item, gap));
        }
        let blocks = &mut spec.blocks;
        if display.changed_files.is_none() {
            let kind = match display.state_key {
                "GitStatusChooseRepository" => flyout::FlyoutStateKind::Unconfigured,
                "GitStatusLoading" => flyout::FlyoutStateKind::Loading,
                _ => flyout::FlyoutStateKind::Error,
            };
            blocks.push(FlyoutBlock::StateBanner {
                kind,
                title: std::borrow::Cow::Borrowed(loc::t(display.state_key)),
                detail: None,
                action_id: (kind == flyout::FlyoutStateKind::Error).then_some(2),
                action_label: (kind == flyout::FlyoutStateKind::Error)
                    .then(|| loc::t(loc::Key::FlyoutRetry).to_owned()),
            });
        } else if display.stale {
            blocks.push(FlyoutBlock::StateBanner {
                kind: flyout::FlyoutStateKind::Stale,
                title: std::borrow::Cow::Borrowed(loc::t(loc::Key::FlyoutDelayedData)),
                detail: Some(loc::t(display.state_key).to_owned()),
                action_id: Some(2),
                action_label: Some(loc::t(loc::Key::FlyoutRetry).to_owned()),
            });
        }
        spec
    }
}
