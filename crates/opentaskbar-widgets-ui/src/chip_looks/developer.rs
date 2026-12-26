//! Look data of the source code widgets, read from the caches their original chips show.

use super::*;
use crate::developer::{delivery_rate, format_delta, project_status, snapshot, status};
use opentaskbar_ui::chip_look::next_milestone;
use opentaskbar_ui::chip_marks::DAY_COLUMNS;
use telemetry::{DeveloperData as Data, DeveloperError as Error, DeveloperWidget as Widget};

/// Placeholder of a value that is still loading, or that cannot be read.
pub(super) fn placeholder(loading: bool) -> String {
    if loading { "…" } else { "–" }.to_owned()
}

/// Look data of a widget backed by the shared account feed.
pub(super) fn account_look_data(id: &str, settings: &DockSettings) -> Option<ChipLookData> {
    let widget = Widget::from_id(canonical_widget_id(id))?;
    let (data, error) = snapshot(widget, settings);
    Some(account_look(widget, data.as_deref(), error))
}

fn account_look(widget: Widget, data: Option<&Data>, error: Option<Error>) -> ChipLookData {
    let count = format::compact_count;
    let stale = error.is_some();
    match (widget, data) {
        (
            Widget::GitHubNotifications,
            Some(Data::GitHubNotifications {
                login,
                open_prs,
                open_issues,
                ..
            }),
        ) => pulls_look(
            format!("@{login}"),
            Some(*open_prs),
            Some(*open_issues),
            stale,
        ),
        (
            Widget::GitHubActivity,
            Some(Data::GitHubActivity {
                today,
                streak,
                dock_cells,
                ..
            }),
        ) => ChipLookData::Contributions {
            icon: IslandDevIcon::GitHub,
            count: count(*today),
            label: loc::t(loc::Key::Today).to_owned(),
            active: *today > 0,
            streak: loc::t(loc::Key::DeveloperDays.arg(&streak.to_string())),
            days: last_days(dock_cells),
            stale,
        },
        (
            Widget::GitHubOverview,
            Some(Data::GitHubOverview {
                stars,
                month_growth,
                month_series,
                ..
            }),
        ) => stars_look(*stars, *month_growth, month_series, stale),
        (
            Widget::Resend,
            Some(Data::Resend {
                sent,
                delivered,
                statuses,
                ..
            }),
        ) => delivery_look(
            *sent,
            *delivered,
            statuses.get("bounced").is_some_and(|count| *count > 0),
            stale,
        ),
        (
            Widget::Linear,
            Some(Data::Linear {
                assigned,
                started,
                high_priority,
                ..
            }),
        ) => issues_look(*assigned, *started, *high_priority > 0, stale),
        (
            Widget::Supabase,
            Some(Data::Supabase {
                name,
                status,
                requests,
                region,
                ..
            }),
        ) => project_look(name, status, *requests, region.as_deref(), stale),
        (
            Widget::LeetCode,
            Some(Data::LeetCode {
                solved,
                streak,
                dock_cells,
                ..
            }),
        ) => solved_look(*solved, *streak, dock_cells, stale),
        (Widget::GitHubNotifications, _) => waiting(IslandDevIcon::PullRequest, error),
        (Widget::GitHubActivity, _) => waiting(IslandDevIcon::GitHub, error),
        (Widget::GitHubOverview, _) => waiting(IslandDevIcon::Star, error),
        (Widget::Resend, _) => waiting(IslandDevIcon::Resend, error),
        (Widget::Linear, _) => waiting(IslandDevIcon::Linear, error),
        (Widget::Supabase, _) => waiting(IslandDevIcon::Supabase, error),
        (Widget::LeetCode, _) => waiting(IslandDevIcon::LeetCode, error),
    }
}

fn waiting(icon: IslandDevIcon, error: Option<Error>) -> ChipLookData {
    ChipLookData::Waiting {
        icon,
        placeholder: placeholder(error.is_none()),
        status: status(error, false),
    }
}

/// Newest days of the dock heatmap, which is stored oldest first.
fn last_days(cells: &[u8; telemetry::HEATMAP_DOCK_DAYS]) -> [u8; DAY_COLUMNS] {
    std::array::from_fn(|index| cells[cells.len() - DAY_COLUMNS + index])
}

fn pulls_look(title: String, pulls: Option<u64>, issues: Option<u64>, stale: bool) -> ChipLookData {
    let total = pulls
        .zip(issues)
        .map(|(pulls, issues)| pulls.saturating_add(issues));
    ChipLookData::Pulls {
        title,
        pulls: pulls.map(format::compact_count),
        issues: issues.map(format::compact_count),
        total: total.map(format::compact_count),
        share: pulls.zip(total).and_then(|(pulls, all)| share(pulls, all)),
        stale,
    }
}

/// `series` holds the stars gained since the start of the month, day by day.
fn stars_look(stars: u64, growth: u64, series: &[u64], stale: bool) -> ChipLookData {
    let goal = next_milestone(stars);
    ChipLookData::Stars {
        stars: format::compact_count(stars),
        growth: if growth > 0 {
            format_delta(growth)
        } else {
            format::compact_count(0)
        },
        growing: growth > 0,
        period: loc::t(loc::Key::DeveloperMonth).to_owned(),
        trend: trend_points(series.iter().map(|&gained| gained as f64)),
        goal: (
            format::compact_count(goal),
            permille((stars as f64 / goal as f64) as f32),
        ),
        stale,
    }
}

/// Part of `whole`; `None` when there is nothing to divide.
fn share(part: u64, whole: u64) -> Option<u16> {
    (whole > 0).then(|| permille((part as f64 / whole as f64) as f32))
}

/// Emails of the last seven days. Without any there is no delivered share either.
fn delivery_look(sent: u64, delivered: u64, bounced: bool, stale: bool) -> ChipLookData {
    let period = loc::t(loc::Key::DeveloperWeek).to_owned();
    let value = format::compact_count(sent);
    let rate = (sent > 0).then(|| delivery_rate(sent, delivered));
    let detail = rate.as_ref().map_or_else(
        || period.clone(),
        |rate| format!("{} · {rate}", loc::t(loc::Key::DeveloperDelivered)),
    );
    ChipLookData::Service {
        icon: IslandDevIcon::Resend,
        lines: [value.clone(), detail],
        value,
        caption: period,
        badge: rate,
        tone: if bounced {
            MarkTone::Warn
        } else {
            MarkTone::Good
        },
        attention: bounced,
        fill: share(delivered, sent),
        stale,
    }
}

fn issues_look(assigned: u64, started: u64, urgent: bool, stale: bool) -> ChipLookData {
    let value = format::compact_count(assigned);
    let progress = format!(
        "{} · {}",
        loc::t(loc::Key::DeveloperInProgress),
        format::compact_count(started)
    );
    ChipLookData::Service {
        icon: IslandDevIcon::Linear,
        lines: [value.clone(), progress.clone()],
        value,
        caption: loc::t(if urgent {
            loc::Key::DeveloperHighPriority
        } else {
            loc::Key::DeveloperOpen
        })
        .to_owned(),
        badge: Some(progress),
        tone: MarkTone::Accent,
        attention: urgent,
        fill: share(started, assigned),
        stale,
    }
}

/// Project whose plan may not report requests; its state then takes their place.
fn project_look(
    name: &str,
    provider_status: &str,
    requests: Option<u64>,
    region: Option<&str>,
    stale: bool,
) -> ChipLookData {
    let healthy = provider_status == "ACTIVE_HEALTHY";
    let state = project_status(provider_status);
    let detail = region.map_or_else(|| state.clone(), |region| format!("{state} · {region}"));
    let (value, caption, badge) = match requests {
        Some(requests) => (
            format::compact_count(requests),
            format!(
                "{} · {}",
                loc::t(loc::Key::DeveloperRequests),
                loc::t(loc::Key::AnalyticsRange24h)
            ),
            Some(state),
        ),
        None => (state, name.to_owned(), region.map(str::to_owned)),
    };
    ChipLookData::Service {
        icon: IslandDevIcon::Supabase,
        value,
        caption,
        badge,
        lines: [name.to_owned(), detail],
        tone: if healthy {
            MarkTone::Good
        } else {
            MarkTone::Warn
        },
        attention: !healthy,
        fill: healthy.then_some(1000),
        stale,
    }
}

fn solved_look(
    solved: u64,
    streak: u64,
    cells: &[u8; telemetry::HEATMAP_DOCK_DAYS],
    stale: bool,
) -> ChipLookData {
    let days = last_days(cells);
    ChipLookData::Contributions {
        icon: IslandDevIcon::LeetCode,
        count: format::compact_count(solved),
        label: "LeetCode".to_owned(),
        active: days[DAY_COLUMNS - 1] > 0,
        streak: loc::t(loc::Key::DeveloperDays.arg(&streak.to_string())),
        days,
        stale,
    }
}

/// Counts of a repository or account chip of the activity widget.
pub(super) fn activity_look(display: &GitHubActivityDisplay) -> ChipLookData {
    let pulls = display.open_pull_requests.map(u64::from);
    let issues = display.open_issues.map(u64::from);
    if pulls.is_none() && issues.is_none() {
        return ChipLookData::Waiting {
            icon: IslandDevIcon::PullRequest,
            placeholder: placeholder(display.state_key == "GitHubActivityLoading"),
            status: loc::t(display.state_key).to_owned(),
        };
    }
    let (title, _) = github_activity_chip_text(display);
    pulls_look(title, pulls, issues, display.stale)
}

/// State of a local repository, without the parts the user hides.
pub(super) fn repo_look(display: &GitStatusDisplay, settings: &DockSettings) -> ChipLookData {
    let (Some(name), Some(changed)) = (&display.repository_name, display.changed_files) else {
        return ChipLookData::Waiting {
            icon: IslandDevIcon::GitBranch,
            placeholder: placeholder(display.state_key == "GitStatusLoading"),
            status: loc::t(display.state_key).to_owned(),
        };
    };
    let (ahead, behind) = (display.ahead.unwrap_or(0), display.behind.unwrap_or(0));
    let sync = match (ahead, behind) {
        (0, 0) => None,
        (ahead, 0) => Some(format!("↑{ahead}")),
        (0, behind) => Some(format!("↓{behind}")),
        (ahead, behind) => Some(format!("↑{ahead} ↓{behind}")),
    };
    let clean = settings.git_status_show_changes().then_some(changed == 0);
    let tone = if behind > 0 {
        MarkTone::Warn
    } else if clean == Some(true) && ahead == 0 {
        MarkTone::Good
    } else {
        MarkTone::Accent
    };
    ChipLookData::Repo {
        name: name.clone(),
        branch: display
            .branch
            .clone()
            .filter(|_| settings.git_status_show_branch()),
        sync,
        changes: clean.map(|clean| changes_text(clean, changed)),
        clean,
        commit: display.last_commit_sha.clone(),
        tone,
        // Every state but the available one keeps the readings of the last success.
        stale: display.state_key != "GitStatusAvailable",
    }
}

fn changes_text(clean: bool, changed: usize) -> String {
    if clean {
        loc::t(loc::Key::GitStatusClean).to_owned()
    } else {
        loc::t(loc::Key::GitStatusChangedFiles.arg(&changed.to_string()))
    }
}

/// Fills a source code chip without data with sample values for a settings preview, the
/// original chip included. Reported values, zeros among them, are left alone.
/// Live Settings previews keep error states (`"–"`) visible.
pub(super) fn fill_sample(spec: &mut WidgetChipSpec, id: &str, settings: &DockSettings) {
    fill_sample_inner(spec, id, settings, false);
}

/// Fills a source code chip for isolated Preview Studio and appearance catalogs where no
/// credentials are available, so every look renders its populated sample layout.
pub(super) fn fill_sample_for_preview(
    spec: &mut WidgetChipSpec,
    id: &str,
    settings: &DockSettings,
) {
    fill_sample_inner(spec, id, settings, true);
}

fn fill_sample_inner(
    spec: &mut WidgetChipSpec,
    id: &str,
    settings: &DockSettings,
    include_unconfigured: bool,
) {
    const PULLS: (u64, u64) = (4, 7);
    const MONTH: [u64; 10] = [0, 2, 3, 8, 11, 12, 19, 23, 26, 34];
    let id = canonical_widget_id(id);
    let data = match spec {
        WidgetChipSpec::Styled { data, .. } => {
            let ChipLookData::Waiting { placeholder, .. } = &*data else {
                return;
            };
            if *placeholder != "…" && !(include_unconfigured && *placeholder == "–") {
                return;
            }
            data
        }
        // The original repository chip shows the widget's name until it has data.
        WidgetChipSpec::IslandDevPill {
            icon: IslandDevIcon::GitBranch,
            primary,
            secondary: secondary @ None,
            ..
        } => {
            "main".clone_into(primary);
            *secondary = Some(changes_text(false, 3));
            return;
        }
        _ => return,
    };
    *data = match id {
        "dev_github_notifications" | "githubactivity" => {
            pulls_look(widget_name(id), Some(PULLS.0), Some(PULLS.1), false)
        }
        "dev_github_activity" => ChipLookData::Contributions {
            icon: IslandDevIcon::GitHub,
            count: format::compact_count(6),
            label: loc::t(loc::Key::Today).to_owned(),
            active: true,
            streak: loc::t(loc::Key::DeveloperDays.arg("14")),
            days: last_days(&crate::developer::sample_heatmap_cells(id)),
            stale: false,
        },
        "dev_github_overview" => stars_look(1_240, 34, &MONTH, false),
        "gitstatus" => repo_look(&sample_repository(), settings),
        "dev_resend" => delivery_look(124, 123, false, false),
        "dev_linear" => issues_look(25, 18, false, false),
        "dev_supabase" => project_look(
            "opentaskbar",
            "ACTIVE_HEALTHY",
            Some(41_800),
            Some("eu-central-1"),
            false,
        ),
        "dev_leetcode" => solved_look(126, 14, &crate::developer::sample_heatmap_cells(id), false),
        _ => return,
    };
}

fn sample_repository() -> GitStatusDisplay {
    GitStatusDisplay {
        repository_name: Some("opentaskbar".to_owned()),
        branch: Some("main".to_owned()),
        ahead: Some(2),
        behind: Some(0),
        changed_files: Some(3),
        last_commit_sha: Some("0496ac2".to_owned()),
        last_commit_subject: None,
        state_key: "GitStatusAvailable",
        stale: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn overview(stars: u64, month_growth: u64) -> Data {
        Data::GitHubOverview {
            login: "octo-cat".into(),
            stars,
            day_growth: 0,
            week_growth: 0,
            month_growth,
            year_growth: 900,
            day_series: Vec::new(),
            week_series: Vec::new(),
            month_series: vec![0, month_growth],
            year_series: Vec::new(),
            top_repos: Vec::new(),
        }
    }

    #[test]
    fn missing_data_waits_with_a_reason_instead_of_zeros() {
        for widget in [
            Widget::GitHubNotifications,
            Widget::GitHubActivity,
            Widget::GitHubOverview,
            Widget::Resend,
            Widget::Linear,
            Widget::Supabase,
            Widget::LeetCode,
        ] {
            for (error, mark) in [(None, "…"), (Some(Error::Unconfigured), "–")] {
                match account_look(widget, None, error) {
                    ChipLookData::Waiting {
                        placeholder,
                        status: reason,
                        ..
                    } => assert_eq!((placeholder.as_str(), reason), (mark, status(error, false))),
                    other => panic!("{other:?}"),
                }
            }
        }
    }
    #[test]
    fn samples_keep_error_states_visible_in_the_settings_preview() {
        use opentaskbar_core::settings::ChipLook;
        let settings = DockSettings::default();
        let styled = |data| WidgetChipSpec::Styled {
            base: Box::new(WidgetChipSpec::IslandDevPill {
                icon: IslandDevIcon::GitBranch,
                primary: String::new(),
                secondary: None,
                secondary_icon: None,
                secondary_positive: false,
                primary_mono: true,
                progress: None,
                heatmap_strip: None,
            }),
            look: ChipLook::Original,
            data,
        };
        // A loading chip without a reading gets the sample so the preview is informative.
        let mut spec = styled(account_look(Widget::Linear, None, None));
        fill_sample(&mut spec, "dev_linear", &settings);
        assert!(matches!(
            &spec,
            WidgetChipSpec::Styled {
                data: ChipLookData::Service { value, .. },
                ..
            } if value == &format::compact_count(25)
        ));
        // Errors keep their waiting placeholder and localized reason instead of a
        // healthy sample the preview never fetched.
        for error in [
            Error::Unconfigured,
            Error::Unauthorized,
            Error::RateLimited(std::time::Duration::from_secs(30)),
        ] {
            let expected = account_look(Widget::Linear, None, Some(error));
            assert!(matches!(
                &expected,
                ChipLookData::Waiting { placeholder, .. } if placeholder == "–"
            ));
            let mut spec = styled(expected.clone());
            fill_sample(&mut spec, "dev_linear", &settings);
            match &spec {
                WidgetChipSpec::Styled { data, .. } => assert_eq!(data, &expected),
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn cached_account_data_stays_and_is_marked_stale() {
        let read =
            |data: &Data, error| match account_look(Widget::GitHubOverview, Some(data), error) {
                ChipLookData::Stars {
                    stars,
                    growth,
                    growing,
                    trend,
                    goal,
                    stale,
                    ..
                } => (stars, (growth, growing, trend), goal, stale),
                other => panic!("{other:?}"),
            };
        let count = format::compact_count;
        assert_eq!(
            read(&overview(1_240, 34), None),
            (
                count(1_240),
                ("+34".to_owned(), true, vec![0, 1000]),
                (count(2_000), 620),
                false
            )
        );
        // No growth in the period is a zero, not the growth of a longer one.
        assert_eq!(
            read(&overview(0, 0), Some(Error::Unavailable)),
            (
                count(0),
                (count(0), false, vec![500, 500]),
                (count(10), 0),
                true
            )
        );
    }

    #[test]
    fn contributions_show_the_newest_days_in_order() {
        let mut dock_cells = [0; telemetry::HEATMAP_DOCK_DAYS];
        for (index, cell) in dock_cells.iter_mut().enumerate() {
            *cell = (index % 5) as u8;
        }
        let data = Data::GitHubActivity {
            login: "octo-cat".into(),
            today: 0,
            week: 9,
            month: 30,
            year: 200,
            streak: 0,
            dock_cells,
            flyout_cells: Vec::new(),
            flyout_total: 0,
            island_cells: Vec::new(),
            island_start_day: 0,
        };
        match account_look(Widget::GitHubActivity, Some(&data), None) {
            ChipLookData::Contributions {
                count,
                active,
                streak,
                days,
                ..
            } => {
                assert_eq!((count.as_str(), active), ("0", false));
                assert_eq!(streak, loc::t(loc::Key::DeveloperDays.arg("0")));
                assert_eq!(days, [0, 1, 2, 3, 4, 0, 1, 2, 3, 4]);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn services_report_only_shares_they_can_divide() {
        let read = |data| match data {
            ChipLookData::Service {
                value,
                badge,
                lines,
                attention,
                fill,
                ..
            } => (value, badge, lines, attention, fill),
            other => panic!("{other:?}"),
        };
        let count = format::compact_count;
        let resend = |sent, delivered, bounced: u64| Data::Resend {
            sent,
            delivered,
            statuses: [("bounced".to_owned(), bounced)].into(),
            domains: None,
        };
        let (value, badge, _, attention, fill) = read(account_look(
            Widget::Resend,
            Some(&resend(200, 150, 2)),
            None,
        ));
        assert_eq!((value, badge), (count(200), Some(format_percent(75))));
        assert_eq!((attention, fill), (true, Some(750)));
        // No emails is a real zero without a delivery rate.
        let (value, badge, lines, attention, fill) =
            read(account_look(Widget::Resend, Some(&resend(0, 0, 0)), None));
        assert_eq!(
            (value, badge, attention, fill),
            (count(0), None, false, None)
        );
        assert_eq!(lines[1], loc::t(loc::Key::DeveloperWeek));

        let linear = |assigned, started, high_priority| Data::Linear {
            name: "Ada".into(),
            assigned,
            started,
            high_priority,
            issues: Vec::new(),
        };
        let (value, _, _, attention, fill) =
            read(account_look(Widget::Linear, Some(&linear(12, 3, 1)), None));
        assert_eq!((value, attention, fill), (count(12), true, Some(250)));
        let (value, badge, _, attention, fill) =
            read(account_look(Widget::Linear, Some(&linear(0, 0, 0)), None));
        assert_eq!((value, attention, fill), (count(0), false, None));
        assert!(badge.is_some_and(|text| text.ends_with(&count(0))));
    }

    #[test]
    fn projects_show_their_state_and_region_and_never_a_rate() {
        let project = |status: &str, requests, region: Option<&str>| Data::Supabase {
            name: "shop".into(),
            status: status.into(),
            project_ref: "ref".into(),
            requests,
            region: region.map(Into::into),
        };
        let read = |data: &Data| match account_look(Widget::Supabase, Some(data), None) {
            ChipLookData::Service {
                value,
                badge,
                lines,
                attention,
                fill,
                ..
            } => (value, badge, lines, attention, fill),
            other => panic!("{other:?}"),
        };
        let healthy = loc::t(loc::Key::DeveloperHealthy).to_owned();
        let some = |text: &str| Some(text.to_owned());
        let shop = "shop".to_owned();
        assert_eq!(
            read(&project("ACTIVE_HEALTHY", Some(0), Some("eu-west-1"))),
            (
                format::compact_count(0),
                Some(healthy.clone()),
                [shop.clone(), format!("{healthy} · eu-west-1")],
                false,
                Some(1000)
            )
        );
        // Without request counts the state is the value, not a zero.
        assert_eq!(
            read(&project("ACTIVE_HEALTHY", None, Some("eu-west-1"))).0,
            healthy
        );
        assert_eq!(
            read(&project("INACTIVE", None, None)),
            (
                "INACTIVE".to_owned(),
                None,
                [shop, "INACTIVE".to_owned()],
                true,
                None
            )
        );
        assert_eq!(
            read(&project("INACTIVE", Some(9), None)).1,
            some("INACTIVE")
        );
    }

    #[test]
    fn solved_problems_keep_the_streak_and_the_newest_days() {
        let mut dock_cells = [0; telemetry::HEATMAP_DOCK_DAYS];
        dock_cells[telemetry::HEATMAP_DOCK_DAYS - 2] = 4;
        let read = |dock_cells| {
            let data = Data::LeetCode {
                username: "ada".into(),
                solved: 412,
                easy: 200,
                medium: 180,
                hard: 32,
                streak: 14,
                active: 90,
                ranking: None,
                dock_cells,
                flyout_cells: Vec::new(),
            };
            match account_look(Widget::LeetCode, Some(&data), Some(Error::Unavailable)) {
                ChipLookData::Contributions {
                    count,
                    active,
                    days,
                    stale,
                    ..
                } => (count, active, days, stale),
                other => panic!("{other:?}"),
            }
        };
        let solved = format::compact_count(412);
        assert_eq!(
            read(dock_cells),
            (solved.clone(), false, [0, 0, 0, 0, 0, 0, 0, 0, 4, 0], true)
        );
        dock_cells[telemetry::HEATMAP_DOCK_DAYS - 1] = 1;
        assert!(read(dock_cells).1, "a submission today lights the chip");
    }

    #[test]
    fn activity_counts_keep_zeros_and_leave_unknown_issues_unknown() {
        let mut display = GitHubActivityDisplay {
            repository: Some("octo-cat/opentaskbar".into()),
            open_pull_requests: Some(0),
            open_issues: Some(0),
            state_key: "GitHubActivityAvailable",
            ..GitHubActivityDisplay::default()
        };
        let read = |display: &GitHubActivityDisplay| match activity_look(display) {
            ChipLookData::Pulls {
                title,
                pulls,
                issues,
                total,
                share,
                stale,
            } => (title, pulls, issues, total, share, stale),
            other => panic!("{other:?}"),
        };
        let zero = Some("0".to_owned());
        let title = "opentaskbar".to_owned();
        assert_eq!(
            read(&display),
            (title.clone(), zero.clone(), zero.clone(), zero, None, false)
        );
        (display.open_pull_requests, display.open_issues) = (Some(4), Some(12));
        assert_eq!(read(&display).4, Some(250));
        display.open_issues = None;
        display.stale = true;
        assert_eq!(
            read(&display),
            (title, Some("4".to_owned()), None, None, None, true)
        );
        display.open_pull_requests = None;
        assert!(matches!(
            activity_look(&display),
            ChipLookData::Waiting { .. }
        ));
    }

    #[test]
    fn repository_looks_follow_the_snapshot_and_the_display_settings() {
        let mut settings = DockSettings::default();
        let read = |display: &GitStatusDisplay, settings: &DockSettings| match repo_look(
            display, settings,
        ) {
            ChipLookData::Repo {
                branch,
                sync,
                changes,
                clean,
                tone,
                stale,
                ..
            } => (branch, sync, changes, clean, tone, stale),
            other => panic!("{other:?}"),
        };
        let some = |text: &str| Some(text.to_owned());
        let mut display = sample_repository();
        let changed = Some(changes_text(false, 3));
        assert_eq!(
            read(&display, &settings),
            (
                some("main"),
                some("↑2"),
                changed.clone(),
                Some(false),
                MarkTone::Accent,
                false
            )
        );
        display.behind = Some(4);
        display.state_key = "GitStatusNotRepository";
        let (_, sync, _, _, tone, stale) = read(&display, &settings);
        assert_eq!((sync, tone, stale), (some("↑2 ↓4"), MarkTone::Warn, true));

        // Without an upstream there is nothing to compare with.
        (display.ahead, display.behind) = (None, None);
        display.changed_files = Some(0);
        let (_, sync, changes, clean, tone, _) = read(&display, &settings);
        assert_eq!((sync, clean, tone), (None, Some(true), MarkTone::Good));
        assert_eq!(changes, some(loc::t(loc::Key::GitStatusClean)));

        // Hidden parts are neither shown nor hinted at by the colour.
        settings.set_git_status_show_branch(false);
        settings.set_git_status_show_changes(false);
        let (branch, _, changes, clean, tone, _) = read(&display, &settings);
        assert_eq!((branch, changes, clean), (None, None, None));
        assert_eq!(tone, MarkTone::Accent);

        let empty = GitStatusDisplay {
            state_key: "GitStatusChooseRepository",
            ..GitStatusDisplay::default()
        };
        assert!(matches!(
            repo_look(&empty, &settings),
            ChipLookData::Waiting { placeholder, .. } if placeholder == "–"
        ));
    }

    #[test]
    fn every_chip_reads_the_cache_of_its_own_repository() {
        let mut settings = DockSettings::default();
        settings.set_git_status_extra_repo_paths(vec![r"C:\one".into(), r"C:\two".into()]);
        settings.set_chip_look("gitstatus:2", ChipLook::Commit);
        let mut runtime = WidgetRuntime::with_settings(&settings);
        let cache = |branch: &str| {
            let mut cache = telemetry::GitStatusCache::default();
            cache.state = telemetry::GitStatusState::Available;
            cache.snapshot = Some(telemetry::GitStatusSnapshot {
                repository_name: "repo".into(),
                branch: Some(branch.into()),
                ahead: None,
                behind: None,
                changed_files: 0,
                last_commit: None,
                retrieved_at_unix: 0,
            });
            std::sync::Arc::new(std::sync::Mutex::new(cache))
        };
        runtime.git_status_extra = vec![cache("first"), cache("second")];
        assert!(!matches!(
            runtime.chip_spec("gitstatus:1", &settings, true),
            WidgetChipSpec::Styled { .. }
        ));
        match runtime.chip_spec("gitstatus:2", &settings, true) {
            WidgetChipSpec::Styled {
                look: ChipLook::Commit,
                data: ChipLookData::Repo { branch, commit, .. },
                ..
            } => assert_eq!((branch.as_deref(), commit), (Some("second"), None)),
            other => panic!("{other:?}"),
        }
    }
}
