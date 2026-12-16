//! Developer widget polling and presentation shared by all dock monitors.
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime};

use super::{
    DockSettings, FlyoutBlock, FlyoutSpec, IslandDevBadgeTone, IslandDevBody, IslandDevDetail,
    IslandDevIcon, IslandDevListItem, IslandDevStatCell, IssueCount, Rgb, WidgetChipSpec,
    WidgetIcon, design, format, loc,
    telemetry::{
        self, DeveloperData as Data, DeveloperError as Error, DeveloperWidget as Widget,
        HEATMAP_DOCK_DAYS,
    },
    widget_name,
};
use opentaskbar_ui::atmosphere::{DevAtmosphereKind, SurfaceAtmosphere};
use opentaskbar_ui::flyout::FlyoutButton;

const POLL_INTERVAL: Duration = Duration::from_mins(5);
const MAX_CACHE_AGE: Duration = Duration::from_mins(30);
const GROUPS: [Widget; 5] = [
    Widget::Resend,
    Widget::Linear,
    Widget::Supabase,
    Widget::GitHubNotifications,
    Widget::LeetCode,
];

const STAR_GOLD: Rgb = (251, 191, 36);
const PR_GREEN: Rgb = (0x3f, 0xb9, 0x50);
const ISSUE_BLUE: Rgb = (0x58, 0xa6, 0xff);
const LEETCODE_AMBER: Rgb = (0xff, 0xb8, 0x30);
const LINEAR_INDIGO: Rgb = (0x81, 0x8c, 0xf8);
const RESEND_TEAL: Rgb = (0x2d, 0xd4, 0xbf);
const SUPABASE_GREEN: Rgb = (0x3e, 0xcf, 0x8e);
const PUSH_GREEN: Rgb = (0x22, 0xc5, 0x5e);
const SKY_BLUE: Rgb = (0x38, 0xbd, 0xf8);
const WARN_AMBER: Rgb = (0xf5, 0x9e, 0x0b);
const VIOLET: Rgb = (0xa7, 0x8b, 0xfa);

/// Flyout action ids for the Linear, Resend and Supabase button bars.
const ACTION_REFRESH: u32 = 1;
const ACTION_OPEN_DASHBOARD: u32 = 2;

/// Selected time window in the GitHub Stars flyout.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StarPeriod {
    Day,
    Week,
    #[default]
    Month,
    Year,
}

impl StarPeriod {
    fn from_button_id(id: u32) -> Option<Self> {
        match id {
            1 => Some(Self::Day),
            2 => Some(Self::Week),
            3 => Some(Self::Month),
            4 => Some(Self::Year),
            _ => None,
        }
    }

    fn label_key(self) -> &'static str {
        match self {
            Self::Day => "DeveloperDay",
            Self::Week => "DeveloperWeekShort",
            Self::Month => "DeveloperMonthShort",
            Self::Year => "DeveloperYearShort",
        }
    }
}

/// Interactive state held by an open developer flyout session.
#[derive(Clone, Copy, Debug, Default)]
pub struct DeveloperFlyoutState {
    pub star_period: StarPeriod,
}

/// Result of clicking a row or period button in a developer widget flyout.
pub enum DeveloperClickOutcome {
    None,
    /// Rebuild the flyout from cached readings only.
    Refresh,
    /// Drop the poll deadline so the next dock tick refetches from the provider.
    RefreshFeed,
    OpenUrl(String),
}

#[derive(Default)]
struct Feed {
    widgets: Vec<Widget>,
    account: String,
    repositories: Vec<String>,
    credential_stamp: Option<SystemTime>,
    generation: u64,
    busy: bool,
    next_poll: Option<Instant>,
    cooldown: Option<Instant>,
    cached: HashMap<Widget, Reading>,
}

#[derive(Default)]
struct Reading {
    data: Option<(Instant, Arc<Data>)>,
    error: Option<Error>,
}

static FEEDS: LazyLock<Mutex<HashMap<Widget, Feed>>> = LazyLock::new(Mutex::default);

fn account(widget: Widget, settings: &DockSettings) -> &str {
    match widget {
        Widget::Supabase => settings.supabase_project_ref.trim(),
        Widget::LeetCode => settings.leetcode_username.trim(),
        _ => "",
    }
}

/// Repositories shared by the GitHub widgets.
fn github_repositories(settings: &DockSettings) -> Vec<String> {
    settings.github_activity_repositories()
}

/// Called from the dock tick and after a settings reload. Only a reload or an account
/// change probes the credential file, so idle ticks need no disk access.
pub fn poll(settings: &DockSettings, reloaded: bool) {
    let Ok(mut feeds) = FEEDS.lock() else { return };
    let now = Instant::now();
    for group in GROUPS {
        let enabled = Widget::ALL
            .into_iter()
            .filter(|widget| widget.group() == group && settings.is_widget_enabled(widget.id()));
        let identity = account(group, settings);
        let repositories = github_repositories(settings);
        if enabled.clone().next().is_none() && !feeds.contains_key(&group) {
            continue;
        }
        let feed = feeds.entry(group).or_default();
        let membership_changed = !enabled.clone().eq(feed.widgets.iter().copied());
        let identity_changed = feed.account != identity;
        let repositories_changed = feed.repositories != repositories;
        let credential_stamp = if reloaded || membership_changed || identity_changed {
            let secret_stamp = group.secret_key().and_then(|key| {
                telemetry::secret_file_path(key)
                    .and_then(|path| std::fs::metadata(path).ok())
                    .and_then(|metadata| metadata.modified().ok())
            });
            secret_stamp.or_else(|| {
                (group == telemetry::DeveloperWidget::GitHubNotifications)
                    .then(|| {
                        telemetry::secret_file_path(telemetry::LEGACY_GITHUB_ACTIVITY_TOKEN_SECRET)
                    })
                    .flatten()
                    .and_then(|path| std::fs::metadata(path).ok())
                    .and_then(|metadata| metadata.modified().ok())
            })
        } else {
            feed.credential_stamp
        };
        let credentials_changed = credential_stamp != feed.credential_stamp;
        if membership_changed || identity_changed || repositories_changed || credentials_changed {
            feed.widgets = enabled.collect();
            identity.clone_into(&mut feed.account);
            feed.repositories.clone_from(&repositories);
            feed.credential_stamp = credential_stamp;
            feed.generation = feed.generation.wrapping_add(1);
            feed.next_poll = None;
            if credentials_changed {
                // A rotated credential gets a clean slate: the previous
                // token's rate-limit cooldown must not park the new one.
                feed.cooldown = None;
            }
            if identity_changed || repositories_changed || credentials_changed {
                feed.cached.clear();
            } else {
                feed.cached
                    .retain(|widget, _| feed.widgets.contains(widget));
            }
        }
        if feed.widgets.is_empty()
            || feed.busy
            || feed.next_poll.is_some_and(|next| now < next)
            || feed.cooldown.is_some_and(|next| now < next)
        {
            continue;
        }
        // A saved DPAPI secret always authenticates. Without one, the three GitHub widgets
        // accept the auto-detected `gh auth token` login, probed strictly on the background
        // worker thread (never spawning `gh` synchronously on the dock UI thread).
        let credentials_missing = group.secret_key().is_some()
            && credential_stamp.is_none()
            && (group != telemetry::DeveloperWidget::GitHubNotifications
                || telemetry::github_cli_probe_is_fresh_miss());
        if !group.valid_account(identity) || credentials_missing {
            for &widget in &feed.widgets {
                feed.cached.entry(widget).or_default().error = Some(Error::Unconfigured);
            }
            feed.next_poll = Some(now + POLL_INTERVAL);
            continue;
        }
        feed.busy = true;
        let generation = feed.generation;
        let widgets = feed.widgets.clone();
        let account = feed.account.clone();
        let repositories = feed.repositories.clone();
        if std::thread::Builder::new()
            .name("developer-widgets".to_owned())
            .spawn(move || refresh(group, generation, &widgets, &account, &repositories))
            .is_err()
        {
            feed.busy = false;
            feed.next_poll = Some(now + POLL_INTERVAL);
            for &widget in &feed.widgets {
                feed.cached.entry(widget).or_default().error = Some(Error::Unavailable);
            }
        }
    }
}

/// Drops the next-poll deadline so the following dock tick refetches immediately. Backs the
/// flyout Refresh button; a provider cooldown still wins, so refresh cannot bypass rate limits.
pub fn request_refresh(widget: Widget) {
    let Ok(mut feeds) = FEEDS.lock() else { return };
    if let Some(feed) = feeds.get_mut(&widget.group()) {
        feed.next_poll = None;
    }
}

fn refresh(
    group: Widget,
    generation: u64,
    widgets: &[Widget],
    account: &str,
    repositories: &[String],
) {
    let active = || {
        FEEDS.lock().is_ok_and(|feeds| {
            feeds
                .get(&group)
                .is_some_and(|feed| feed.generation == generation)
        })
    };
    let results = telemetry::fetch_developer_group(widgets, account, repositories, &active);
    let Ok(mut feeds) = FEEDS.lock() else { return };
    let Some(feed) = feeds.get_mut(&group) else {
        return;
    };
    let now = Instant::now();
    feed.busy = false;
    for (_, result) in &results {
        if let Err(Error::RateLimited(delay)) = result {
            feed.cooldown = feed.cooldown.max(Some(now + *delay));
        }
    }
    if feed.generation != generation {
        return;
    }
    feed.next_poll = Some(now + POLL_INTERVAL);
    for (widget, result) in results {
        let reading = feed.cached.entry(widget).or_default();
        match result {
            Ok(data) => {
                reading.data = Some((now, Arc::new(data)));
                reading.error = None;
            }
            Err(error) => {
                if matches!(
                    error,
                    Error::Unconfigured | Error::Unauthorized | Error::Forbidden | Error::NotFound
                ) {
                    reading.data = None;
                }
                reading.error = Some(error);
            }
        }
    }
}

pub fn sample_value(id: &str) -> String {
    match Widget::from_id(id) {
        Some(Widget::Resend) => format::compact_count(124),
        Some(Widget::Linear) => format::compact_count(12),
        Some(Widget::Supabase) => format::compact_count(41_800),
        Some(Widget::GitHubNotifications) => "4 / 7".to_owned(),
        Some(Widget::GitHubOverview) => format!("{} +14", format::compact_count(1_240)),
        Some(Widget::GitHubActivity | Widget::LeetCode) => {
            let count = if id == Widget::GitHubActivity.id() {
                6
            } else {
                412
            };
            format!("{count} · {}", loc::t_fmt("DeveloperDays", &["14"]))
        }
        None => String::new(),
    }
}

/// Deterministic sample star count for Settings widget card preview.
pub fn sample_stars_value() -> String {
    format::compact_count(1_240)
}

/// Deterministic sample 3x10 heatmap cells for Settings widget card previews.
pub fn sample_heatmap_cells(id: &str) -> [u8; HEATMAP_DOCK_DAYS] {
    if id == Widget::LeetCode.id() {
        [
            0, 1, 2, 1, 0, 3, 2, 1, 0, 2, 4, 3, 1, 2, 0, 1, 3, 2, 0, 1, 2, 4, 3, 1, 2, 3, 4, 2, 3,
            4,
        ]
    } else {
        [
            1, 0, 2, 3, 1, 2, 0, 1, 4, 2, 1, 3, 2, 4, 1, 0, 2, 3, 1, 2, 3, 4, 2, 1, 3, 2, 4, 3, 2,
            4,
        ]
    }
}

fn snapshot(widget: Widget, settings: &DockSettings) -> (Option<Arc<Data>>, Option<Error>) {
    if !settings.is_widget_enabled(widget.id()) || !widget.valid_account(account(widget, settings))
    {
        return (None, Some(Error::Unconfigured));
    }
    let Ok(feeds) = FEEDS.lock() else {
        return (None, Some(Error::Unavailable));
    };
    let Some(feed) = feeds.get(&widget.group()) else {
        return (None, None);
    };
    let reading = feed
        .cached
        .get(&widget)
        .filter(|_| feed.account == account(widget, settings));
    let data = reading
        .and_then(|r| r.data.as_ref())
        .filter(|(at, _)| at.elapsed() < MAX_CACHE_AGE)
        .map(|(_, data)| Arc::clone(data));
    let error = reading.and_then(|r| r.error).or_else(|| {
        feed.cooldown
            .filter(|until| *until > Instant::now())
            .map(|until| Error::RateLimited(until.saturating_duration_since(Instant::now())))
    });
    (data, error)
}

fn status(error: Option<Error>, cached: bool) -> String {
    let label = loc::t(match error {
        None => "AiUsageStatusLoading",
        Some(Error::Unconfigured) => "DeveloperConfigure",
        Some(Error::Unauthorized | Error::Forbidden) => "DeveloperAccessDenied",
        Some(Error::NotFound) => "DeveloperAccountNotFound",
        Some(Error::RateLimited(_)) => "DeveloperRateLimited",
        Some(Error::InvalidResponse | Error::Unavailable) => "SystemDataUnavailable",
    });
    if cached && error.is_some() {
        format!("{} · {label}", loc::t("DeveloperCached"))
    } else {
        label
    }
}

fn project_status(provider_status: &str) -> String {
    if provider_status == "ACTIVE_HEALTHY" {
        loc::t("DeveloperHealthy")
    } else {
        provider_status.to_owned()
    }
}

fn format_delta(growth: u64) -> String {
    format!("+{}", format::compact_count(growth))
}

/// Delivered share of the emails sent in the rolling seven-day window.
fn delivery_rate(sent: u64, delivered: u64) -> String {
    if sent == 0 {
        return "—".to_owned();
    }
    let percent = (delivered.saturating_mul(100) + sent / 2)
        .checked_div(sent)
        .unwrap_or(0) as u32;
    format::format_percent(percent)
}

/// Capitalizes provider-supplied delivery statuses for display. These are external content,
/// so they are never translation keys.
fn status_label(status: &str) -> String {
    let mut chars = status.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

fn delivery_status_tint(status: &str) -> Rgb {
    match status {
        "delivered" | "opened" | "clicked" | "sent" => PUSH_GREEN,
        "bounced" | "complained" | "failed" => WARN_AMBER,
        _ => RESEND_TEAL,
    }
}

fn delivery_status_glyph(status: &str) -> u16 {
    match status {
        "delivered" | "opened" | "clicked" | "sent" => 0xE73E,
        "bounced" | "complained" | "failed" => 0xE7BA,
        _ => 0xE724,
    }
}

fn format_rank(ranking: Option<u64>) -> String {
    ranking.map_or_else(|| "—".to_owned(), |r| format!("#{r}"))
}

fn short_date(iso: &str) -> Option<String> {
    let date = iso.split('T').next()?.trim();
    if date.len() >= 10 {
        Some(date[5..10].to_owned())
    } else {
        None
    }
}

fn normalize_sparkline(series: &[u64]) -> Vec<f32> {
    if series.is_empty() {
        return Vec::new();
    }
    let peak = series.iter().copied().max().unwrap_or(0);
    if peak == 0 {
        return vec![0.14; series.len().clamp(2, 12)];
    }
    series
        .iter()
        .map(|&v| (v as f32 / peak as f32).clamp(0.08, 1.0))
        .collect()
}

fn is_safe_github_url(url: &str) -> bool {
    url.starts_with("https://github.com/")
}

fn summary(data: &Data) -> String {
    let count = format::compact_count;
    let with_streak = |n, streak: u64| {
        format!(
            "{} · {}",
            count(n),
            loc::t_fmt("DeveloperDays", &[&streak.to_string()])
        )
    };
    match data {
        Data::Resend { sent, .. } => count(*sent),
        Data::Linear { assigned, .. } => count(*assigned),
        Data::Supabase {
            requests, status, ..
        } => requests.map_or_else(|| project_status(status), count),
        Data::GitHubNotifications {
            open_prs,
            open_issues,
            ..
        } => format!("{} / {}", count(*open_prs), count(*open_issues)),
        Data::GitHubActivity { today, streak, .. } => with_streak(*today, *streak),
        Data::GitHubOverview {
            stars,
            month_growth,
            ..
        } => {
            if *month_growth > 0 {
                format!("{} {}", count(*stars), format_delta(*month_growth))
            } else {
                count(*stars)
            }
        }
        Data::LeetCode { solved, streak, .. } => with_streak(*solved, *streak),
    }
}

fn subtitle(data: &Data) -> Option<String> {
    match data {
        Data::Linear { name, .. } | Data::Supabase { name, .. } => Some(name.clone()),
        Data::GitHubNotifications { login, .. }
        | Data::GitHubActivity { login, .. }
        | Data::GitHubOverview { login, .. } => Some(format!("@{login}")),
        Data::LeetCode { username, .. } => Some(format!("@{username}")),
        Data::Resend { .. } => None,
    }
}

fn metrics(data: &Data) -> Vec<(String, String)> {
    let metric = |key, value: u64| (loc::t(key), value.to_string());
    match data {
        Data::Resend {
            sent, delivered, ..
        } => vec![
            metric("DeveloperSentWeek", *sent),
            metric("DeveloperDelivered", *delivered),
            (
                loc::t("DeveloperDeliveryRate"),
                delivery_rate(*sent, *delivered),
            ),
        ],
        Data::Linear {
            assigned, started, ..
        } => vec![
            metric("DeveloperAssigned", *assigned),
            metric("DeveloperInProgress", *started),
        ],
        Data::Supabase {
            project_ref,
            status,
            requests,
            ..
        } => vec![
            (loc::t("DeveloperProjectRef"), project_ref.clone()),
            (loc::t("WidgetDetailStatus"), project_status(status)),
            (
                loc::t("DeveloperRequestsDay"),
                requests.map_or_else(|| "—".to_owned(), |n| n.to_string()),
            ),
        ],
        Data::GitHubNotifications {
            open_prs,
            open_issues,
            ..
        } => vec![
            metric("DeveloperOpenPulls", *open_prs),
            metric("DeveloperOpenIssues", *open_issues),
        ],
        Data::GitHubActivity {
            today,
            week,
            month,
            year,
            streak,
            ..
        } => vec![
            metric("Today", *today),
            metric("DeveloperWeek", *week),
            metric("DeveloperMonth", *month),
            metric("DeveloperYear", *year),
            (
                loc::t("DeveloperStreak"),
                loc::t_fmt("DeveloperDays", &[&streak.to_string()]),
            ),
        ],
        Data::GitHubOverview {
            stars,
            day_growth,
            week_growth,
            month_growth,
            year_growth,
            ..
        } => vec![
            metric("DeveloperTotalStars", *stars),
            (loc::t("DeveloperDay"), format_delta(*day_growth)),
            (loc::t("DeveloperWeek"), format_delta(*week_growth)),
            (loc::t("DeveloperMonth"), format_delta(*month_growth)),
            (loc::t("DeveloperYear"), format_delta(*year_growth)),
        ],
        Data::LeetCode {
            solved,
            easy,
            medium,
            hard,
            streak,
            ranking,
            ..
        } => vec![
            metric("DeveloperSolved", *solved),
            (
                loc::t("DeveloperStreak"),
                loc::t_fmt("DeveloperDays", &[&streak.to_string()]),
            ),
            (loc::t("DeveloperRank"), format_rank(*ranking)),
            metric("DeveloperEasy", *easy),
            metric("DeveloperMedium", *medium),
            metric("DeveloperHard", *hard),
        ],
    }
}

pub(super) fn chip(widget: Widget, settings: &DockSettings, _is_dark: bool) -> WidgetChipSpec {
    if widget == Widget::GitHubNotifications {
        let (data, error) = snapshot(widget, settings);
        return pr_issues_chip_from_data(data.as_deref(), error);
    }
    island_chip(widget, settings)
}

/// Dock PR & Issues chip: both counts stay visible, including zeros.
fn pr_issues_chip_from_data(data: Option<&Data>, error: Option<Error>) -> WidgetChipSpec {
    if let Some(Data::GitHubNotifications {
        open_prs,
        open_issues,
        ..
    }) = data
    {
        let (issues, issues_muted) =
            IssueCount::Known(*open_issues).display_text(None, format::compact_count);
        WidgetChipSpec::GitHubPrIssues {
            prs: format::compact_count(*open_prs),
            issues,
            available: true,
            issues_muted,
        }
    } else {
        let placeholder = if error.is_none() { "…" } else { "—" };
        WidgetChipSpec::GitHubPrIssues {
            prs: placeholder.to_owned(),
            issues: placeholder.to_owned(),
            available: false,
            issues_muted: true,
        }
    }
}

pub(super) fn tooltip(widget: Widget, settings: &DockSettings) -> String {
    let (data, error) = snapshot(widget, settings);
    let mut lines = vec![widget_name(widget.id())];
    if let Some(data) = data.as_deref() {
        lines.extend(
            metrics(data)
                .into_iter()
                .map(|(label, value)| format!("{label} · {value}")),
        );
    }
    if data.is_none() || error.is_some() {
        lines.push(status(error, data.is_some()));
    }
    lines.join("\n")
}

/// State-reactive flyout atmosphere for one developer widget. A widget without a reading
/// keeps its dim scene instead of dropping the wash, so every Developer flyout shares the
/// same header treatment.
fn atmosphere(widget: Widget, data: Option<&Data>) -> SurfaceAtmosphere {
    let kind = match data {
        Some(Data::GitHubActivity { today, .. }) => DevAtmosphereKind::GitHubActivity {
            active_today: *today > 0,
        },
        Some(Data::GitHubOverview {
            day_growth,
            week_growth,
            ..
        }) => DevAtmosphereKind::GitHubStars {
            rising: *day_growth > 0 || *week_growth > 0,
        },
        Some(Data::GitHubNotifications {
            open_prs,
            open_issues,
            ..
        }) => DevAtmosphereKind::GitHubPrIssues {
            has_open: *open_prs > 0 || *open_issues > 0,
        },
        Some(Data::LeetCode { flyout_cells, .. }) => DevAtmosphereKind::LeetCode {
            active_today: flyout_cells.last().is_some_and(|&level| level > 0),
        },
        Some(Data::Linear { .. }) => DevAtmosphereKind::Linear,
        Some(Data::Resend { .. }) => DevAtmosphereKind::Resend,
        Some(Data::Supabase { .. }) => DevAtmosphereKind::Supabase,
        None => match widget {
            Widget::GitHubActivity => DevAtmosphereKind::GitHubActivity {
                active_today: false,
            },
            Widget::GitHubOverview => DevAtmosphereKind::GitHubStars { rising: false },
            Widget::GitHubNotifications => DevAtmosphereKind::GitHubPrIssues { has_open: false },
            Widget::LeetCode => DevAtmosphereKind::LeetCode {
                active_today: false,
            },
            Widget::Linear => DevAtmosphereKind::Linear,
            Widget::Resend => DevAtmosphereKind::Resend,
            Widget::Supabase => DevAtmosphereKind::Supabase,
        },
    };
    SurfaceAtmosphere::Developer(kind)
}

pub(crate) fn flyout_with_state(
    widget: Widget,
    settings: &DockSettings,
    state: DeveloperFlyoutState,
) -> FlyoutSpec {
    let (data, error) = snapshot(widget, settings);
    let mut blocks = Vec::new();
    if let Some(data) = data.as_deref() {
        build_flyout_blocks(data, state, &mut blocks);
    }
    let gallery_panel = matches!(blocks.first(), Some(FlyoutBlock::Gallery { .. }));
    if data.is_none() || error.is_some() {
        if gallery_panel && let Some(FlyoutBlock::Gallery { gap, .. }) = blocks.last_mut() {
            *gap = 16.0;
        }
        let kind = match error {
            None => opentaskbar_ui::flyout::FlyoutStateKind::Loading,
            Some(Error::Unconfigured) => opentaskbar_ui::flyout::FlyoutStateKind::Unconfigured,
            Some(_) if data.is_some() => opentaskbar_ui::flyout::FlyoutStateKind::Stale,
            Some(_) => opentaskbar_ui::flyout::FlyoutStateKind::Error,
        };
        blocks.push(FlyoutBlock::StateBanner {
            kind,
            title: status(error, data.is_some()),
            detail: None,
            action_id: None,
            action_label: None,
        });
    }
    if gallery_panel {
        return FlyoutSpec {
            atmosphere: None,
            title: String::new(),
            subtitle: None,
            width_dips: 360.0,
            blocks,
        };
    }
    FlyoutSpec {
        atmosphere: Some(atmosphere(widget, data.as_deref())),
        title: widget_name(widget.id()),
        subtitle: data.as_deref().and_then(subtitle),
        width_dips: 360.0,
        blocks,
    }
}

pub(crate) fn build_flyout_blocks(
    data: &Data,
    state: DeveloperFlyoutState,
    blocks: &mut Vec<FlyoutBlock>,
) {
    match data {
        Data::GitHubNotifications {
            open_prs,
            open_issues,
            prs,
            issues,
            ..
        } => {
            blocks.push(FlyoutBlock::IconMetricTiles(vec![
                (
                    0xE8AB,
                    PR_GREEN,
                    loc::t("DeveloperOpenPulls"),
                    open_prs.to_string(),
                ),
                (
                    0xE946,
                    ISSUE_BLUE,
                    loc::t("DeveloperOpenIssues"),
                    open_issues.to_string(),
                ),
            ]));
            blocks.push(FlyoutBlock::StatusHeader {
                title: loc::t("DeveloperOpenPulls"),
                status_label: open_prs.to_string(),
                status_color: PR_GREEN,
                action_id: None,
                action_label: None,
            });
            if prs.is_empty() {
                blocks.push(FlyoutBlock::Note(loc::t("DeveloperNoOpenPrs")));
            } else {
                for (i, item) in prs.iter().enumerate() {
                    blocks.push(FlyoutBlock::GlyphActionRow {
                        id: 100 + i as u32,
                        glyph: 0xE8AB,
                        glyph_color: PR_GREEN,
                        title: item.title.clone(),
                        subtitle: Some(format!("{} #{}", item.repo, item.number)),
                        badge: short_date(&item.updated_at),
                    });
                }
            }
            blocks.push(FlyoutBlock::Separator);
            blocks.push(FlyoutBlock::StatusHeader {
                title: loc::t("DeveloperOpenIssues"),
                status_label: open_issues.to_string(),
                status_color: ISSUE_BLUE,
                action_id: None,
                action_label: None,
            });
            if issues.is_empty() {
                blocks.push(FlyoutBlock::Note(loc::t("DeveloperNoOpenIssues")));
            } else {
                for (i, item) in issues.iter().enumerate() {
                    blocks.push(FlyoutBlock::GlyphActionRow {
                        id: 200 + i as u32,
                        glyph: 0xE946,
                        glyph_color: ISSUE_BLUE,
                        title: item.title.clone(),
                        subtitle: Some(format!("{} #{}", item.repo, item.number)),
                        badge: short_date(&item.updated_at),
                    });
                }
            }
        }
        Data::GitHubOverview {
            stars,
            day_growth,
            week_growth,
            month_growth,
            year_growth,
            day_series,
            week_series,
            month_series,
            year_series,
            top_repos,
            ..
        } => {
            let (selected_growth, raw_series) = match state.star_period {
                StarPeriod::Day => (*day_growth, day_series.as_slice()),
                StarPeriod::Week => (*week_growth, week_series.as_slice()),
                StarPeriod::Month => (*month_growth, month_series.as_slice()),
                StarPeriod::Year => (*year_growth, year_series.as_slice()),
            };
            blocks.push(FlyoutBlock::HeroHeader {
                glyph: 0xE735,
                glyph_color: STAR_GOLD,
                title: stars.to_string(),
                subtitle: Some(loc::t("DeveloperTotalStars")),
                right_value: Some(format_delta(selected_growth)),
            });
            blocks.push(FlyoutBlock::ButtonBar(vec![
                FlyoutButton::new(
                    1,
                    loc::t("DeveloperDay"),
                    state.star_period == StarPeriod::Day,
                ),
                FlyoutButton::new(
                    2,
                    loc::t("DeveloperWeekShort"),
                    state.star_period == StarPeriod::Week,
                ),
                FlyoutButton::new(
                    3,
                    loc::t("DeveloperMonthShort"),
                    state.star_period == StarPeriod::Month,
                ),
                FlyoutButton::new(
                    4,
                    loc::t("DeveloperYearShort"),
                    state.star_period == StarPeriod::Year,
                ),
            ]));
            let period_label = loc::t(state.star_period.label_key());
            let chart_points: Vec<f32> = raw_series.iter().map(|&v| v as f32).collect();
            blocks.push(FlyoutBlock::Chart {
                label: loc::t_fmt("DeveloperStarGrowthPeriod", &[&period_label]),
                series: vec![(loc::t("DeveloperStars"), chart_points)],
                accent: STAR_GOLD,
            });
            blocks.push(FlyoutBlock::IconMetricTiles(vec![
                (
                    0xEC92,
                    STAR_GOLD,
                    loc::t("DeveloperDay"),
                    format_delta(*day_growth),
                ),
                (
                    0xE8BF,
                    (0x38, 0xbd, 0xf8),
                    loc::t("DeveloperWeek"),
                    format_delta(*week_growth),
                ),
                (
                    0xE787,
                    PR_GREEN,
                    loc::t("DeveloperMonth"),
                    format_delta(*month_growth),
                ),
                (
                    0xE9D2,
                    (0xa7, 0x8b, 0xfa),
                    loc::t("DeveloperYear"),
                    format_delta(*year_growth),
                ),
            ]));
            if !top_repos.is_empty() {
                blocks.push(FlyoutBlock::Separator);
                blocks.push(FlyoutBlock::StatusHeader {
                    title: loc::t("DeveloperTopRepos"),
                    status_label: top_repos.len().to_string(),
                    status_color: STAR_GOLD,
                    action_id: None,
                    action_label: None,
                });
                for (i, repo) in top_repos.iter().enumerate() {
                    let sub = (repo.recent_growth > 0).then(|| {
                        loc::t_fmt("DeveloperStarsRecent", &[&format_delta(repo.recent_growth)])
                    });
                    blocks.push(FlyoutBlock::GlyphActionRow {
                        id: 100 + i as u32,
                        glyph: 0xE735,
                        glyph_color: STAR_GOLD,
                        title: repo.name.clone(),
                        subtitle: sub,
                        badge: Some(format!("★ {}", format::compact_count(repo.stars))),
                    });
                }
            }
        }
        Data::GitHubActivity {
            flyout_cells,
            flyout_total,
            ..
        } => {
            use opentaskbar_ui::flyout::{GalleryInk, GalleryItem, GallerySurface, GalleryText};
            let gallery = crate::flyout_detail::gallery;
            blocks.push(gallery(GalleryItem::Surface(GallerySurface::Neutral), 0.0));
            blocks.push(gallery(
                GalleryItem::Head {
                    glyph: 0xE943,
                    tone: (0xa6, 0xcb, 0xff),
                    title: loc::t("DeveloperContributionMapTitle"),
                    right: None,
                    select: None,
                },
                16.0,
            ));
            blocks.push(gallery(
                GalleryItem::Heat {
                    levels: flyout_cells.clone(),
                },
                16.0,
            ));
            let weeks = (flyout_cells.len() / 7).clamp(1, 20).to_string();
            blocks.push(gallery(
                GalleryItem::Spread {
                    left: GalleryText::new(
                        loc::t_fmt("DeveloperLastWeeksCount", &[&weeks]),
                        14.0,
                        false,
                        GalleryInk::Sub,
                    ),
                    right: Some(GalleryText::new(
                        loc::t_fmt("DeveloperContributionsTotal", &[&flyout_total.to_string()]),
                        14.0,
                        true,
                        GalleryInk::Text,
                    )),
                    height: 20.3,
                },
                0.0,
            ));
        }
        Data::LeetCode {
            solved,
            easy,
            medium,
            hard,
            streak,
            active,
            ranking,
            flyout_cells,
            ..
        } => {
            blocks.push(FlyoutBlock::IconMetricTiles(vec![
                (
                    0xE930,
                    LEETCODE_AMBER,
                    loc::t("DeveloperSolved"),
                    solved.to_string(),
                ),
                (
                    0xE945,
                    (0xf5, 0x9e, 0x0b),
                    loc::t("DeveloperStreak"),
                    loc::t_fmt("DeveloperDays", &[&streak.to_string()]),
                ),
                (
                    0xE735,
                    STAR_GOLD,
                    loc::t("DeveloperRank"),
                    format_rank(*ranking),
                ),
                (
                    0xE787,
                    (0x38, 0xbd, 0xf8),
                    loc::t("DeveloperActiveDays"),
                    active.to_string(),
                ),
            ]));
            blocks.push(FlyoutBlock::IconMetricTiles(vec![
                (
                    0xE930,
                    (0x22, 0xc5, 0x5e),
                    loc::t("DeveloperEasy"),
                    easy.to_string(),
                ),
                (
                    0xE945,
                    (0xf5, 0x9e, 0x0b),
                    loc::t("DeveloperMedium"),
                    medium.to_string(),
                ),
                (
                    0xE7BA,
                    (0xef, 0x44, 0x44),
                    loc::t("DeveloperHard"),
                    hard.to_string(),
                ),
            ]));
            blocks.push(FlyoutBlock::HeatmapGrid {
                label: loc::t("DeveloperSubmissions"),
                palette: opentaskbar_design::HeatmapPalette::LeetCodeAmber,
                rows: 7,
                cols: 16,
                cells: flyout_cells[flyout_cells.len().saturating_sub(16 * 7)..].to_vec(),
                less_label: loc::t("DeveloperHeatmapLess"),
                more_label: loc::t("DeveloperHeatmapMore"),
            });
        }
        Data::Linear {
            name,
            assigned,
            started,
            high_priority,
            issues,
        } => {
            blocks.push(FlyoutBlock::HeroHeader {
                glyph: 0xE9D9,
                glyph_color: LINEAR_INDIGO,
                title: format::compact_count(*assigned),
                subtitle: Some(name.clone()),
                right_value: Some(format!("{started}/{assigned}")),
            });
            blocks.push(FlyoutBlock::IconMetricTiles(vec![
                (
                    0xE9D9,
                    LINEAR_INDIGO,
                    loc::t("DeveloperOpen"),
                    assigned.to_string(),
                ),
                (
                    0xE768,
                    SKY_BLUE,
                    loc::t("DeveloperInProgress"),
                    started.to_string(),
                ),
                (
                    0xE7BA,
                    WARN_AMBER,
                    loc::t("DeveloperHighPriority"),
                    high_priority.to_string(),
                ),
                (
                    0xE81E,
                    VIOLET,
                    loc::t("DeveloperNotStarted"),
                    assigned.saturating_sub(*started).to_string(),
                ),
            ]));
            if !issues.is_empty() {
                blocks.push(FlyoutBlock::Separator);
                blocks.push(FlyoutBlock::StatusHeader {
                    title: loc::t("DeveloperAssigned"),
                    status_label: issues.len().to_string(),
                    status_color: LINEAR_INDIGO,
                    action_id: None,
                    action_label: None,
                });
                for issue in issues {
                    blocks.push(FlyoutBlock::GlyphStatRow {
                        glyph: 0xE9D9,
                        glyph_color: if issue.is_high_priority() {
                            WARN_AMBER
                        } else {
                            LINEAR_INDIGO
                        },
                        icon: None,
                        label: issue.title.clone(),
                        detail: Some(issue.identifier.clone()),
                        value: issue.state.name.clone(),
                    });
                }
            }
            blocks.push(FlyoutBlock::ButtonBar(vec![
                FlyoutButton::new(ACTION_REFRESH, loc::t("AiUsageRefresh"), false)
                    .with_glyph(0xE72C),
                FlyoutButton::new(ACTION_OPEN_DASHBOARD, loc::t("AiUsageOpenDashboard"), false)
                    .with_glyph(0xE8A7),
            ]));
        }
        Data::Resend {
            sent,
            delivered,
            statuses,
            domains,
        } => {
            let rate = delivery_rate(*sent, *delivered);
            let bounced: u64 = statuses
                .iter()
                .filter(|(status, _)| matches!(status.as_str(), "bounced" | "complained"))
                .map(|(_, count)| *count)
                .sum();
            blocks.push(FlyoutBlock::HeroHeader {
                glyph: 0xE715,
                glyph_color: RESEND_TEAL,
                title: format::compact_count(*sent),
                subtitle: Some(loc::t("DeveloperSentWeek")),
                right_value: Some(rate.clone()),
            });
            blocks.push(FlyoutBlock::IconMetricTiles(vec![
                (
                    0xE724,
                    RESEND_TEAL,
                    loc::t("DeveloperSentWeek"),
                    sent.to_string(),
                ),
                (
                    0xE73E,
                    PUSH_GREEN,
                    loc::t("DeveloperDelivered"),
                    delivered.to_string(),
                ),
                (
                    0xE7BA,
                    WARN_AMBER,
                    loc::t("DeveloperBounced"),
                    bounced.to_string(),
                ),
                (
                    0xE774,
                    SKY_BLUE,
                    loc::t("DeveloperDomains"),
                    domains.map_or_else(|| "—".to_owned(), |domains| domains.to_string()),
                ),
            ]));
            if !statuses.is_empty() {
                blocks.push(FlyoutBlock::Separator);
                blocks.push(FlyoutBlock::StatusHeader {
                    title: loc::t("DeveloperDeliveryRate"),
                    status_label: rate,
                    status_color: PUSH_GREEN,
                    action_id: None,
                    action_label: None,
                });
                for (status, count) in statuses {
                    blocks.push(FlyoutBlock::GlyphStatRow {
                        glyph: delivery_status_glyph(status),
                        glyph_color: delivery_status_tint(status),
                        icon: None,
                        label: status_label(status),
                        detail: None,
                        value: count.to_string(),
                    });
                }
            }
            blocks.push(FlyoutBlock::ButtonBar(vec![
                FlyoutButton::new(ACTION_REFRESH, loc::t("AiUsageRefresh"), false)
                    .with_glyph(0xE72C),
                FlyoutButton::new(ACTION_OPEN_DASHBOARD, loc::t("AiUsageOpenDashboard"), false)
                    .with_glyph(0xE8A7),
            ]));
        }
        Data::Supabase {
            name,
            status: project_state,
            project_ref,
            requests,
            region,
        } => {
            let healthy = project_state == "ACTIVE_HEALTHY";
            let requests_text = requests.map_or_else(|| "—".to_owned(), format::compact_count);
            blocks.push(FlyoutBlock::HeroHeader {
                glyph: 0xE81E,
                glyph_color: SUPABASE_GREEN,
                title: project_status(project_state),
                subtitle: Some(name.clone()),
                right_value: Some(requests_text.clone()),
            });
            blocks.push(FlyoutBlock::IconMetricTiles(vec![
                (
                    0xE9D9,
                    SUPABASE_GREEN,
                    loc::t("DeveloperRequests"),
                    requests_text,
                ),
                (
                    0xE73E,
                    if healthy { PUSH_GREEN } else { WARN_AMBER },
                    loc::t("WidgetDetailStatus"),
                    project_status(project_state),
                ),
                (
                    0xE774,
                    SKY_BLUE,
                    loc::t("DeveloperRegion"),
                    region.clone().unwrap_or_else(|| "—".to_owned()),
                ),
                (
                    0xE8B7,
                    VIOLET,
                    loc::t("DeveloperProjectRef"),
                    project_ref.clone(),
                ),
            ]));
            blocks.push(FlyoutBlock::ButtonBar(vec![
                FlyoutButton::new(ACTION_REFRESH, loc::t("AiUsageRefresh"), false)
                    .with_glyph(0xE72C),
                FlyoutButton::new(ACTION_OPEN_DASHBOARD, loc::t("AiUsageOpenDashboard"), false)
                    .with_glyph(0xE8A7),
            ]));
        }
    }
}

pub fn handle_flyout_click(
    widget: Widget,
    settings: &DockSettings,
    state: &mut DeveloperFlyoutState,
    action_id: u32,
) -> DeveloperClickOutcome {
    let (data, _) = snapshot(widget, settings);
    let Some(data) = data.as_deref() else {
        return DeveloperClickOutcome::None;
    };
    match data {
        Data::GitHubNotifications { prs, issues, .. } => {
            let item = if (100..200).contains(&action_id) {
                prs.get((action_id - 100) as usize)
            } else if (200..300).contains(&action_id) {
                issues.get((action_id - 200) as usize)
            } else {
                None
            };
            if let Some(item) = item
                && is_safe_github_url(&item.url)
            {
                return DeveloperClickOutcome::OpenUrl(item.url.clone());
            }
            DeveloperClickOutcome::None
        }
        Data::GitHubOverview { top_repos, .. } => {
            if let Some(period) = StarPeriod::from_button_id(action_id) {
                state.star_period = period;
                return DeveloperClickOutcome::Refresh;
            }
            if (100..200).contains(&action_id)
                && let Some(repo) = top_repos.get((action_id - 100) as usize)
                && is_safe_github_url(&repo.url)
            {
                return DeveloperClickOutcome::OpenUrl(repo.url.clone());
            }
            DeveloperClickOutcome::None
        }
        Data::Linear { .. } | Data::Resend { .. } => match action_id {
            ACTION_REFRESH => DeveloperClickOutcome::RefreshFeed,
            ACTION_OPEN_DASHBOARD => DeveloperClickOutcome::OpenUrl(
                match widget {
                    Widget::Linear => "https://linear.app",
                    _ => "https://resend.com/emails",
                }
                .to_owned(),
            ),
            _ => DeveloperClickOutcome::None,
        },
        Data::Supabase { project_ref, .. } => match action_id {
            ACTION_REFRESH => DeveloperClickOutcome::RefreshFeed,
            ACTION_OPEN_DASHBOARD if Widget::Supabase.valid_account(project_ref) => {
                DeveloperClickOutcome::OpenUrl(format!(
                    "https://supabase.com/dashboard/project/{project_ref}"
                ))
            }
            _ => DeveloperClickOutcome::None,
        },
        _ => DeveloperClickOutcome::None,
    }
}

pub(super) fn island_chip(widget: Widget, settings: &DockSettings) -> WidgetChipSpec {
    let (data, error) = snapshot(widget, settings);
    island_chip_from_data(widget, data.as_deref(), error)
}

pub fn island_chip_from_data(
    widget: Widget,
    data: Option<&Data>,
    error: Option<Error>,
) -> WidgetChipSpec {
    let placeholder = || {
        if error.is_none() {
            "…".to_owned()
        } else {
            "—".to_owned()
        }
    };
    match widget {
        Widget::GitHubNotifications => {
            let (primary, secondary) = match data {
                Some(Data::GitHubNotifications {
                    open_prs,
                    open_issues,
                    ..
                }) => {
                    let (issues_text, _) =
                        IssueCount::Known(*open_issues).display_text(None, format::compact_count);
                    (format::compact_count(*open_prs), Some(issues_text))
                }
                _ => (placeholder(), Some(placeholder())),
            };
            WidgetChipSpec::IslandDevPill {
                icon: IslandDevIcon::PullRequest,
                primary,
                secondary,
                secondary_icon: Some(IslandDevIcon::Issue),
                secondary_positive: false,
                primary_mono: false,
                progress: None,
                heatmap_strip: None,
            }
        }
        Widget::GitHubActivity => {
            let (strip, primary) = match data {
                Some(Data::GitHubActivity {
                    dock_cells, streak, ..
                }) => (
                    *dock_cells,
                    loc::t_fmt("DeveloperDays", &[&streak.to_string()]),
                ),
                _ => ([0u8; HEATMAP_DOCK_DAYS], placeholder()),
            };
            WidgetChipSpec::IslandDevPill {
                icon: IslandDevIcon::GitHub,
                primary,
                secondary: None,
                secondary_icon: None,
                secondary_positive: false,
                primary_mono: false,
                progress: None,
                heatmap_strip: Some(strip),
            }
        }
        Widget::GitHubOverview => {
            let (primary, secondary, secondary_positive) = match data {
                Some(Data::GitHubOverview {
                    stars,
                    week_growth,
                    month_growth,
                    ..
                }) => {
                    let growth = if *week_growth > 0 {
                        *week_growth
                    } else {
                        *month_growth
                    };
                    (
                        format::compact_count(*stars),
                        (growth > 0).then(|| format_delta(growth)),
                        growth > 0,
                    )
                }
                _ => (placeholder(), None, false),
            };
            WidgetChipSpec::IslandDevPill {
                icon: IslandDevIcon::Star,
                primary,
                secondary,
                secondary_icon: None,
                secondary_positive,
                primary_mono: false,
                progress: None,
                heatmap_strip: None,
            }
        }
        Widget::Linear => {
            let (progress, secondary) = match data {
                Some(Data::Linear {
                    assigned, started, ..
                }) => {
                    if *assigned > 0 {
                        let ratio = (*started as f32 / *assigned as f32).clamp(0.0, 1.0);
                        let pct = ((*started as f64 / *assigned as f64) * 100.0).round() as u32;
                        (Some(ratio), Some(super::format_percent(pct)))
                    } else {
                        (Some(0.0), Some("0".to_owned()))
                    }
                }
                _ => (None, Some(placeholder())),
            };
            WidgetChipSpec::IslandDevPill {
                icon: IslandDevIcon::Linear,
                primary: "Linear".to_owned(),
                secondary,
                secondary_icon: None,
                secondary_positive: false,
                primary_mono: false,
                progress,
                heatmap_strip: None,
            }
        }
        Widget::Supabase => {
            let (secondary, secondary_positive) = match data {
                Some(Data::Supabase {
                    requests, status, ..
                }) => {
                    if let Some(req) = requests {
                        (Some(format::compact_count(*req)), false)
                    } else {
                        (Some(project_status(status)), status == "ACTIVE_HEALTHY")
                    }
                }
                _ => (Some(placeholder()), false),
            };
            WidgetChipSpec::IslandDevPill {
                icon: IslandDevIcon::Supabase,
                primary: "Supabase".to_owned(),
                secondary,
                secondary_icon: None,
                secondary_positive,
                primary_mono: false,
                progress: None,
                heatmap_strip: None,
            }
        }
        Widget::Resend => {
            let secondary = match data {
                Some(Data::Resend {
                    sent, delivered, ..
                }) => Some(if *sent > 0 {
                    delivery_rate(*sent, *delivered)
                } else {
                    format::compact_count(*sent)
                }),
                _ => Some(placeholder()),
            };
            WidgetChipSpec::IslandDevPill {
                icon: IslandDevIcon::Resend,
                primary: "Resend".to_owned(),
                secondary,
                secondary_icon: None,
                secondary_positive: false,
                primary_mono: false,
                progress: None,
                heatmap_strip: None,
            }
        }
        Widget::LeetCode => {
            let secondary = match data {
                Some(Data::LeetCode { solved, .. }) => Some(format::compact_count(*solved)),
                _ => Some(placeholder()),
            };
            WidgetChipSpec::IslandDevPill {
                icon: IslandDevIcon::LeetCode,
                primary: "LeetCode".to_owned(),
                secondary,
                secondary_icon: None,
                secondary_positive: false,
                primary_mono: false,
                progress: None,
                heatmap_strip: None,
            }
        }
    }
}

pub fn island_dev_detail_from_data(
    widget: Widget,
    data: Option<&Data>,
    error: Option<Error>,
) -> IslandDevDetail {
    let cell = |value: String, label: String, accent_positive: bool| IslandDevStatCell {
        value,
        label,
        accent_positive,
    };
    let Some(data) = data else {
        let icon = match widget {
            Widget::GitHubNotifications | Widget::GitHubActivity => IslandDevIcon::GitHub,
            Widget::GitHubOverview => IslandDevIcon::Star,
            Widget::Linear => IslandDevIcon::Linear,
            Widget::Supabase => IslandDevIcon::Supabase,
            Widget::Resend => IslandDevIcon::Resend,
            Widget::LeetCode => IslandDevIcon::LeetCode,
        };
        return IslandDevDetail {
            icon,
            title: widget_name(widget.id()),
            meta: String::new(),
            meta_positive: false,
            body: IslandDevBody::StatGrid {
                columns: 1,
                boxed: false,
                cells: vec![cell(
                    status(error, false),
                    loc::t("WidgetDetailStatus"),
                    false,
                )],
                progress: None,
                sparkline: None,
            },
        };
    };
    match data {
        Data::GitHubNotifications {
            login,
            open_prs,
            open_issues,
            prs,
            issues,
        } => {
            let title = prs
                .first()
                .or_else(|| issues.first())
                .map(|item| item.repo.clone())
                .filter(|r| !r.is_empty())
                .unwrap_or_else(|| format!("@{login}"));
            let repo_url = opentaskbar_core::settings::normalized_github_repository(&title)
                .map(|repo| format!("https://github.com/{repo}"));
            let mut items = Vec::with_capacity(4);
            let pr_take = if issues.is_empty() { 4 } else { 2 };
            for item in prs.iter().take(pr_take) {
                items.push(IslandDevListItem {
                    url: telemetry::is_safe_github_html_url(&item.url).then(|| item.url.clone()),
                    is_pr: true,
                    title: item.title.clone(),
                    number: format!("#{}", item.number),
                    badge: short_date(&item.updated_at).unwrap_or_default(),
                    tone: IslandDevBadgeTone::Open,
                });
            }
            let remaining = 4usize.saturating_sub(items.len());
            for item in issues.iter().take(remaining) {
                items.push(IslandDevListItem {
                    url: telemetry::is_safe_github_html_url(&item.url).then(|| item.url.clone()),
                    is_pr: false,
                    title: item.title.clone(),
                    number: format!("#{}", item.number),
                    badge: short_date(&item.updated_at).unwrap_or_default(),
                    tone: IslandDevBadgeTone::Open,
                });
            }
            let empty_message = items.is_empty().then(|| loc::t("DeveloperNoOpenPrs"));
            IslandDevDetail {
                icon: IslandDevIcon::GitHub,
                title,
                meta: format!(
                    "{} / {}",
                    format::compact_count(*open_prs),
                    format::compact_count(*open_issues)
                ),
                meta_positive: false,
                body: IslandDevBody::GitHubList {
                    repo_url,
                    items,
                    empty_message,
                },
            }
        }
        Data::GitHubActivity {
            year,
            streak,
            island_cells,
            island_start_day,
            ..
        } => IslandDevDetail {
            icon: IslandDevIcon::GitHub,
            title: widget_name(Widget::GitHubActivity.id()),
            meta: format!(
                "{} · {}",
                format::compact_count(*year),
                loc::t_fmt("DeveloperCurrentStreak", &[&streak.to_string()])
            ),
            meta_positive: false,
            body: IslandDevBody::Heatmap {
                cells: island_cells.clone(),
                first_day: *island_start_day,
                summary: loc::t_fmt("DeveloperHeatmapRange", &["6"]),
                less_label: loc::t("DeveloperHeatmapLess"),
                more_label: loc::t("DeveloperHeatmapMore"),
            },
        },
        Data::GitHubOverview {
            stars,
            week_growth,
            month_growth,
            week_series,
            month_series,
            ..
        } => {
            let (growth, period_key) = if *week_growth > 0 {
                (*week_growth, "DeveloperWeekShort")
            } else {
                (*month_growth, "DeveloperMonthShort")
            };
            let raw_series = if !month_series.is_empty() {
                month_series.as_slice()
            } else {
                week_series.as_slice()
            };
            IslandDevDetail {
                icon: IslandDevIcon::Star,
                title: widget_name(Widget::GitHubOverview.id()),
                meta: loc::t(period_key),
                meta_positive: false,
                body: IslandDevBody::StarsChart {
                    total_stars: format::compact_count(*stars),
                    delta_text: (growth > 0).then(|| format_delta(growth)),
                    delta_positive: growth > 0,
                    points: normalize_sparkline(raw_series),
                },
            }
        }
        Data::Linear {
            name,
            assigned,
            started,
            high_priority,
            ..
        } => {
            let not_started = assigned.saturating_sub(*started);
            IslandDevDetail {
                icon: IslandDevIcon::Linear,
                title: "Linear".to_owned(),
                meta: name.clone(),
                meta_positive: false,
                body: IslandDevBody::StatGrid {
                    columns: 4,
                    boxed: false,
                    cells: vec![
                        cell(assigned.to_string(), loc::t("DeveloperAssigned"), false),
                        cell(started.to_string(), loc::t("DeveloperInProgress"), false),
                        cell(
                            high_priority.to_string(),
                            loc::t("DeveloperHighPriority"),
                            false,
                        ),
                        cell(
                            not_started.to_string(),
                            loc::t("DeveloperNotStarted"),
                            false,
                        ),
                    ],
                    progress: None,
                    sparkline: None,
                },
            }
        }
        Data::Supabase {
            name,
            status: project_state,
            project_ref,
            requests,
            region,
        } => {
            let healthy = project_state == "ACTIVE_HEALTHY";
            IslandDevDetail {
                icon: IslandDevIcon::Supabase,
                title: "Supabase".to_owned(),
                meta: region.clone().unwrap_or_else(|| name.clone()),
                meta_positive: false,
                body: IslandDevBody::StatGrid {
                    columns: 3,
                    boxed: false,
                    cells: vec![
                        cell(
                            requests.map_or_else(|| "—".to_owned(), format::compact_count),
                            loc::t("DeveloperRequests"),
                            false,
                        ),
                        cell(
                            project_status(project_state),
                            loc::t("WidgetDetailStatus"),
                            healthy,
                        ),
                        cell(project_ref.clone(), loc::t("DeveloperProjectRef"), false),
                    ],
                    progress: None,
                    sparkline: None,
                },
            }
        }
        Data::Resend {
            sent,
            delivered,
            statuses,
            domains,
        } => {
            let bounced = statuses.get("bounced").copied().unwrap_or(0);
            let progress = (*sent > 0).then(|| {
                (
                    (*delivered as f32 / *sent as f32).clamp(0.0, 1.0),
                    format!(
                        "{} / {}",
                        format::compact_count(*delivered),
                        format::compact_count(*sent)
                    ),
                )
            });
            IslandDevDetail {
                icon: IslandDevIcon::Resend,
                title: "Resend".to_owned(),
                meta: domains
                    .map(|count| format!("{count} {}", loc::t("DeveloperDomains")))
                    .unwrap_or_default(),
                meta_positive: false,
                body: IslandDevBody::StatGrid {
                    columns: 3,
                    boxed: false,
                    cells: vec![
                        cell(
                            format::compact_count(*sent),
                            loc::t("DeveloperSentWeek"),
                            false,
                        ),
                        cell(
                            delivery_rate(*sent, *delivered),
                            loc::t("DeveloperDeliveryRate"),
                            *sent > 0 && *delivered > 0,
                        ),
                        cell(bounced.to_string(), loc::t("DeveloperBounced"), false),
                    ],
                    progress,
                    sparkline: None,
                },
            }
        }
        Data::LeetCode {
            solved,
            easy,
            medium,
            hard,
            streak,
            ..
        } => IslandDevDetail {
            icon: IslandDevIcon::LeetCode,
            title: "LeetCode".to_owned(),
            meta: loc::t_fmt("DeveloperDays", &[&streak.to_string()]),
            meta_positive: false,
            body: IslandDevBody::StatGrid {
                columns: 4,
                boxed: true,
                cells: vec![
                    cell(easy.to_string(), loc::t("DeveloperEasy"), false),
                    cell(medium.to_string(), loc::t("DeveloperMedium"), false),
                    cell(hard.to_string(), loc::t("DeveloperHard"), false),
                    cell(solved.to_string(), loc::t("DeveloperSolved"), false),
                ],
                progress: None,
                sparkline: None,
            },
        },
    }
}

pub(super) fn island(widget: Widget, settings: &DockSettings) -> super::IslandDetailSpec {
    let (data, error) = snapshot(widget, settings);
    let dev = island_dev_detail_from_data(widget, data.as_deref(), error);
    let mut rows: Vec<_> = data
        .as_deref()
        .map_or_else(Vec::new, |data| match data {
            Data::LeetCode {
                solved,
                easy,
                medium,
                hard,
                streak,
                ranking,
                ..
            } => vec![
                (loc::t("DeveloperSolved"), solved.to_string()),
                (
                    format!(
                        "{} / {} / {}",
                        loc::t("DeveloperEasy"),
                        loc::t("DeveloperMedium"),
                        loc::t("DeveloperHard")
                    ),
                    format!("{easy} / {medium} / {hard}"),
                ),
                (
                    loc::t("DeveloperStreak"),
                    loc::t_fmt("DeveloperDays", &[&streak.to_string()]),
                ),
                (loc::t("DeveloperRank"), format_rank(*ranking)),
            ],
            _ => metrics(data),
        })
        .into_iter()
        .take(4)
        .map(|(label, value)| super::WidgetRuntime::island_detail_row(label, value, None))
        .collect();
    if rows.is_empty() {
        rows.push(super::WidgetRuntime::island_detail_row(
            loc::t("WidgetDetailStatus"),
            status(error, false),
            None,
        ));
    }
    // No data at all: the status is the whole card.
    let empty = data.is_none().then(|| super::IslandEmptyState {
        glyph: "\u{E943}",
        message: status(error, false),
        caption: String::new(),
        meta: String::new(),
    });
    super::IslandDetailSpec {
        widget_id: widget.id().to_owned(),
        title: widget_name(widget.id()),
        headline: data.as_deref().map_or_else(|| "—".to_owned(), summary),
        subtitle: if error.is_some() || data.is_none() {
            status(error, data.is_some())
        } else {
            data.as_deref().and_then(subtitle).unwrap_or_default()
        },
        stats: None,
        live: None,
        productivity: None,
        dev: empty.is_none().then_some(dev),
        empty,
        rows,
        actions: if error == Some(Error::Unconfigured) {
            vec![super::WidgetRuntime::island_detail_action(
                "open_settings",
                loc::t("Settings"),
                true,
            )]
        } else {
            Vec::new()
        },
        has_full_flyout: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opentaskbar_widgets::telemetry::{
        GitHubItem, HEATMAP_FLYOUT_DAYS, HEATMAP_ISLAND_DAYS, StarredRepo,
    };

    fn activity(today: u64) -> Data {
        Data::GitHubActivity {
            login: "octocat".to_owned(),
            today,
            week: 22,
            month: 85,
            year: 912,
            streak: 14,
            dock_cells: [1; HEATMAP_DOCK_DAYS],
            flyout_cells: vec![u8::from(today > 0); HEATMAP_FLYOUT_DAYS],
            flyout_total: today,
            island_cells: vec![u8::from(today > 0); HEATMAP_ISLAND_DAYS],
            island_start_day: 20_000,
        }
    }

    #[test]
    fn credential_rotation_clears_the_rate_limit_cooldown() {
        // Regression (W-05): a rotated credential must not inherit the
        // previous token's rate-limit cooldown. `busy` is seeded so the poll
        // exercises the credential-change branch and returns before any
        // network spawn; the stale stamp is derived from the real secret
        // file stamp so the test is independent of the host's secrets.
        let group = Widget::Resend;
        let actual_stamp = group
            .secret_key()
            .and_then(telemetry::secret_file_path)
            .and_then(|path| std::fs::metadata(path).ok())
            .and_then(|metadata| metadata.modified().ok());
        let stale_stamp = Some(actual_stamp.map_or(SystemTime::UNIX_EPOCH, |stamp| {
            stamp + Duration::from_hours(24)
        }));
        {
            let mut feeds = FEEDS.lock().unwrap();
            feeds.insert(
                group,
                Feed {
                    widgets: vec![group],
                    credential_stamp: stale_stamp,
                    generation: 7,
                    busy: true,
                    cooldown: Some(Instant::now() + Duration::from_hours(1)),
                    ..Default::default()
                },
            );
            drop(feeds);
        }
        let mut settings = DockSettings::default();
        settings.set_widget_enabled(group.id(), true);
        poll(&settings, true);
        let (cooldown, generation) = {
            let feeds = FEEDS.lock().unwrap();
            let feed = &feeds[&group];
            let values = (feed.cooldown, feed.generation);
            drop(feeds);
            values
        };
        {
            let mut feeds = FEEDS.lock().unwrap();
            feeds.remove(&group);
            drop(feeds);
        }
        assert_eq!(cooldown, None, "rotated credential starts un-cooled-down");
        assert_eq!(generation, 8);
    }

    #[test]
    fn every_developer_flyout_carries_its_bespoke_atmosphere() {
        // An unconfigured widget keeps its dim scene instead of dropping the wash.
        let settings = DockSettings::default();
        for (widget, kind) in [
            (
                Widget::GitHubNotifications,
                DevAtmosphereKind::GitHubPrIssues { has_open: false },
            ),
            (
                Widget::GitHubActivity,
                DevAtmosphereKind::GitHubActivity {
                    active_today: false,
                },
            ),
            (
                Widget::GitHubOverview,
                DevAtmosphereKind::GitHubStars { rising: false },
            ),
            (
                Widget::LeetCode,
                DevAtmosphereKind::LeetCode {
                    active_today: false,
                },
            ),
            (Widget::Linear, DevAtmosphereKind::Linear),
            (Widget::Resend, DevAtmosphereKind::Resend),
            (Widget::Supabase, DevAtmosphereKind::Supabase),
        ] {
            assert_eq!(
                flyout_with_state(widget, &settings, DeveloperFlyoutState::default()).atmosphere,
                Some(SurfaceAtmosphere::Developer(kind)),
                "{widget:?}"
            );
        }
    }

    #[test]
    fn developer_atmospheres_follow_live_state() {
        let idle = activity(0);
        let busy = activity(3);
        assert_eq!(
            atmosphere(Widget::GitHubActivity, Some(&idle)),
            SurfaceAtmosphere::Developer(DevAtmosphereKind::GitHubActivity {
                active_today: false,
            })
        );
        assert_eq!(
            atmosphere(Widget::GitHubActivity, Some(&busy)),
            SurfaceAtmosphere::Developer(DevAtmosphereKind::GitHubActivity { active_today: true })
        );

        let overview = |day_growth, week_growth| Data::GitHubOverview {
            login: "octocat".to_owned(),
            stars: 1_240,
            day_growth,
            week_growth,
            month_growth: 14,
            year_growth: 210,
            day_series: vec![0, 1, 2],
            week_series: vec![1, 3, 8],
            month_series: vec![0, 4, 9, 14],
            year_series: vec![20, 80, 150, 210],
            top_repos: Vec::new(),
        };
        assert_eq!(
            atmosphere(Widget::GitHubOverview, Some(&overview(0, 0))),
            SurfaceAtmosphere::Developer(DevAtmosphereKind::GitHubStars { rising: false })
        );
        assert_eq!(
            atmosphere(Widget::GitHubOverview, Some(&overview(0, 4))),
            SurfaceAtmosphere::Developer(DevAtmosphereKind::GitHubStars { rising: true })
        );

        let notifications = |open_prs, open_issues| Data::GitHubNotifications {
            login: "octocat".to_owned(),
            open_prs,
            open_issues,
            prs: Vec::new(),
            issues: Vec::new(),
        };
        assert_eq!(
            atmosphere(Widget::GitHubNotifications, Some(&notifications(0, 0))),
            SurfaceAtmosphere::Developer(DevAtmosphereKind::GitHubPrIssues { has_open: false })
        );
        assert_eq!(
            atmosphere(Widget::GitHubNotifications, Some(&notifications(2, 0))),
            SurfaceAtmosphere::Developer(DevAtmosphereKind::GitHubPrIssues { has_open: true })
        );

        let leetcode = |dock_level: u8| Data::LeetCode {
            username: "coder".to_owned(),
            solved: 412,
            easy: 150,
            medium: 210,
            hard: 52,
            streak: 19,
            active: 140,
            ranking: Some(14_280),
            dock_cells: [dock_level; HEATMAP_DOCK_DAYS],
            flyout_cells: vec![dock_level; HEATMAP_FLYOUT_DAYS],
        };
        assert_eq!(
            atmosphere(Widget::LeetCode, Some(&leetcode(0))),
            SurfaceAtmosphere::Developer(DevAtmosphereKind::LeetCode {
                active_today: false,
            })
        );
        assert_eq!(
            atmosphere(Widget::LeetCode, Some(&leetcode(2))),
            SurfaceAtmosphere::Developer(DevAtmosphereKind::LeetCode { active_today: true })
        );
    }

    #[test]
    fn linear_resend_and_supabase_flyouts_use_hero_tiles_and_button_bar() {
        let linear = Data::Linear {
            name: "Ada".to_owned(),
            assigned: 12,
            started: 5,
            high_priority: 3,
            issues: Vec::new(),
        };
        let mut blocks = Vec::new();
        build_flyout_blocks(&linear, DeveloperFlyoutState::default(), &mut blocks);
        assert!(blocks.iter().any(|b| matches!(
            b,
            FlyoutBlock::HeroHeader { glyph: 0xE9D9, right_value: Some(right), .. } if right == "5/12"
        )));
        assert!(
            blocks
                .iter()
                .any(|b| matches!(b, FlyoutBlock::IconMetricTiles(t) if t.len() == 4))
        );
        assert!(blocks.iter().any(|b| matches!(
            b,
            FlyoutBlock::ButtonBar(buttons)
                if buttons.len() == 2 && buttons[0].id == ACTION_REFRESH
                    && buttons[1].id == ACTION_OPEN_DASHBOARD
        )));

        let resend = Data::Resend {
            sent: 200,
            delivered: 196,
            statuses: [("bounced".to_owned(), 4u64)].into_iter().collect(),
            domains: Some(2),
        };
        let mut blocks = Vec::new();
        build_flyout_blocks(&resend, DeveloperFlyoutState::default(), &mut blocks);
        assert!(blocks.iter().any(|b| matches!(
            b,
            FlyoutBlock::HeroHeader { glyph: 0xE715, right_value: Some(right), .. } if right == "98%"
        )));
        assert!(blocks.iter().any(|b| matches!(
            b,
            FlyoutBlock::GlyphStatRow { label, value, .. } if label == "Bounced" && value == "4"
        )));
        assert!(
            blocks
                .iter()
                .any(|b| matches!(b, FlyoutBlock::IconMetricTiles(t) if t.len() == 4))
        );

        let supabase = Data::Supabase {
            name: "Project".to_owned(),
            status: "ACTIVE_HEALTHY".to_owned(),
            project_ref: "abcdefghijklmnopqrst".to_owned(),
            requests: Some(42_000),
            region: Some("eu-central-1".to_owned()),
        };
        let mut blocks = Vec::new();
        build_flyout_blocks(&supabase, DeveloperFlyoutState::default(), &mut blocks);
        assert!(blocks.iter().any(|b| matches!(
            b,
            FlyoutBlock::HeroHeader { glyph: 0xE81E, right_value: Some(right), .. } if right == "42K"
        )));
        assert!(
            blocks
                .iter()
                .any(|b| matches!(b, FlyoutBlock::IconMetricTiles(t) if t.len() == 4))
        );
    }

    #[test]
    fn github_pr_issues_flyout_renders_clickable_rows() {
        let data = Data::GitHubNotifications {
            login: "octocat".to_owned(),
            open_prs: 2,
            open_issues: 1,
            prs: vec![GitHubItem {
                number: 365,
                title: "Redesign widgets".to_owned(),
                repo: "org/repo".to_owned(),
                url: "https://github.com/org/repo/pull/365".to_owned(),
                updated_at: "2026-12-06T12:00:00Z".to_owned(),
            }],
            issues: vec![GitHubItem {
                number: 42,
                title: "Track stars".to_owned(),
                repo: "org/repo".to_owned(),
                url: "https://github.com/org/repo/issues/42".to_owned(),
                updated_at: "2026-12-05T09:00:00Z".to_owned(),
            }],
        };
        let mut blocks = Vec::new();
        build_flyout_blocks(&data, DeveloperFlyoutState::default(), &mut blocks);
        assert!(
            blocks
                .iter()
                .any(|b| matches!(b, FlyoutBlock::IconMetricTiles(t) if t.len() == 2))
        );
        assert!(
            blocks
                .iter()
                .any(|b| matches!(b, FlyoutBlock::GlyphActionRow { id: 100, .. }))
        );
        assert!(
            blocks
                .iter()
                .any(|b| matches!(b, FlyoutBlock::GlyphActionRow { id: 200, .. }))
        );
    }

    #[test]
    fn github_stars_flyout_includes_amber_chart_period_buttons_and_top_repos() {
        let data = Data::GitHubOverview {
            login: "octocat".to_owned(),
            stars: 1_240,
            day_growth: 2,
            week_growth: 8,
            month_growth: 14,
            year_growth: 210,
            day_series: vec![0, 1, 2],
            week_series: vec![1, 3, 8],
            month_series: vec![0, 4, 9, 14],
            year_series: vec![20, 80, 150, 210],
            top_repos: vec![StarredRepo {
                name: "octocat/opentaskbar".to_owned(),
                url: "https://github.com/octocat/opentaskbar".to_owned(),
                stars: 1_200,
                recent_growth: 14,
            }],
        };
        let mut blocks = Vec::new();
        build_flyout_blocks(
            &data,
            DeveloperFlyoutState {
                star_period: StarPeriod::Week,
            },
            &mut blocks,
        );
        assert!(
            blocks
                .iter()
                .any(|b| matches!(b, FlyoutBlock::HeroHeader { glyph: 0xE735, .. }))
        );
        assert!(blocks.iter().any(
            |b| matches!(b, FlyoutBlock::ButtonBar(btns) if btns.len() == 4 && btns[1].primary)
        ));
        assert!(
            blocks
                .iter()
                .any(|b| matches!(b, FlyoutBlock::Chart { accent, .. } if *accent == STAR_GOLD))
        );
        assert!(
            blocks
                .iter()
                .any(|b| matches!(b, FlyoutBlock::GlyphActionRow { id: 100, .. }))
        );
    }

    #[test]
    fn github_activity_and_leetcode_flyouts_render_icon_tiles_and_heatmaps() {
        let gh = Data::GitHubActivity {
            login: "octocat".to_owned(),
            today: 4,
            week: 22,
            month: 85,
            year: 912,
            streak: 14,
            dock_cells: [1; HEATMAP_DOCK_DAYS],
            flyout_cells: vec![2; HEATMAP_FLYOUT_DAYS],
            flyout_total: 280,
            island_cells: vec![2; HEATMAP_ISLAND_DAYS],
            island_start_day: 20_000,
        };
        let mut gh_blocks = Vec::new();
        build_flyout_blocks(&gh, DeveloperFlyoutState::default(), &mut gh_blocks);
        assert!(gh_blocks.iter().any(|b| matches!(
            b,
            FlyoutBlock::Gallery {
                item: opentaskbar_ui::flyout::GalleryItem::Head { glyph: 0xE943, .. },
                ..
            }
        )));
        assert!(
            !gh_blocks
                .iter()
                .any(|b| matches!(b, FlyoutBlock::IconMetricTiles(_)))
        );
        assert!(gh_blocks.iter().any(|b| matches!(
            b,
            FlyoutBlock::Gallery {
                item: opentaskbar_ui::flyout::GalleryItem::Heat { levels },
                ..
            } if levels.len() == 20 * 7
        )));

        let lc = Data::LeetCode {
            username: "coder".to_owned(),
            solved: 412,
            easy: 150,
            medium: 210,
            hard: 52,
            streak: 19,
            active: 140,
            ranking: Some(14_280),
            dock_cells: [2; HEATMAP_DOCK_DAYS],
            flyout_cells: vec![3; HEATMAP_FLYOUT_DAYS],
        };
        let mut lc_blocks = Vec::new();
        build_flyout_blocks(&lc, DeveloperFlyoutState::default(), &mut lc_blocks);
        assert!(
            lc_blocks
                .iter()
                .any(|b| matches!(b, FlyoutBlock::IconMetricTiles(t) if t.len() == 4))
        );
        assert!(
            lc_blocks
                .iter()
                .any(|b| matches!(b, FlyoutBlock::IconMetricTiles(t) if t.len() == 3))
        );
        assert!(lc_blocks.iter().any(|b| matches!(
            b,
            FlyoutBlock::HeatmapGrid {
                palette: opentaskbar_design::HeatmapPalette::LeetCodeAmber,
                rows: 7,
                cols: 16,
                ..
            }
        )));
    }

    #[test]
    fn developer_island_compact_pills_and_expanded_cards_match_pack56_contract() {
        // GitHub PR & Issues
        let gh_pr = Data::GitHubNotifications {
            login: "octocat".to_owned(),
            open_prs: 7,
            open_issues: 3,
            prs: vec![GitHubItem {
                number: 453,
                title: "Dock resize fix".to_owned(),
                repo: "opentaskbar/opentaskbar".to_owned(),
                url: "https://github.com/opentaskbar/opentaskbar/pull/453".to_owned(),
                updated_at: "2026-04-10T10:00:00Z".to_owned(),
            }],
            issues: vec![GitHubItem {
                number: 447,
                title: "Multi-monitor offset".to_owned(),
                repo: "opentaskbar/opentaskbar".to_owned(),
                url: "https://github.com/opentaskbar/opentaskbar/issues/447".to_owned(),
                updated_at: "2026-04-09T10:00:00Z".to_owned(),
            }],
        };
        assert!(matches!(
            island_chip_from_data(Widget::GitHubNotifications, Some(&gh_pr), None),
            WidgetChipSpec::IslandDevPill {
                icon: IslandDevIcon::PullRequest,
                ref primary,
                secondary: Some(ref issues),
                secondary_icon: Some(IslandDevIcon::Issue),
                ..
            } if primary == "7" && issues == "3"
        ));
        let pr_detail =
            island_dev_detail_from_data(Widget::GitHubNotifications, Some(&gh_pr), None);
        assert_eq!(
            pr_detail.body.github_links().collect::<Vec<_>>(),
            vec![
                (0, "https://github.com/opentaskbar/opentaskbar"),
                (1, "https://github.com/opentaskbar/opentaskbar/pull/453"),
                (2, "https://github.com/opentaskbar/opentaskbar/issues/447"),
            ]
        );
        assert_eq!(pr_detail.icon, IslandDevIcon::GitHub);
        assert!(matches!(
            pr_detail.body,
            IslandDevBody::GitHubList { ref items, .. } if items.len() == 2 && items[0].number == "#453" && items[1].number == "#447"
        ));

        let mut invalid = gh_pr;
        if let Data::GitHubNotifications { prs, .. } = &mut invalid {
            prs[0].url = "https://example.org/pull/453".to_owned();
        }
        let filtered =
            island_dev_detail_from_data(Widget::GitHubNotifications, Some(&invalid), None);
        assert_eq!(
            filtered.body.github_links().collect::<Vec<_>>(),
            vec![
                (0, "https://github.com/opentaskbar/opentaskbar"),
                (2, "https://github.com/opentaskbar/opentaskbar/issues/447"),
            ]
        );

        // GitHub Contributions (heatmap strip + expanded heatmap with legend)
        let gh_act = activity(4);
        assert!(matches!(
            island_chip_from_data(Widget::GitHubActivity, Some(&gh_act), None),
            WidgetChipSpec::IslandDevPill {
                heatmap_strip: Some(strip),
                ..
            } if strip.len() == HEATMAP_DOCK_DAYS && strip[0] == 1
        ));
        let act_detail = island_dev_detail_from_data(Widget::GitHubActivity, Some(&gh_act), None);
        assert_eq!(
            act_detail.meta,
            format!("912 · {}", loc::t_fmt("DeveloperCurrentStreak", &["14"]))
        );
        assert!(matches!(
            act_detail.body,
            IslandDevBody::Heatmap { ref cells, ref summary, ref less_label, ref more_label, .. }
                if cells.len() == HEATMAP_ISLAND_DAYS && !summary.is_empty()
                    && !less_label.is_empty() && !more_label.is_empty()
        ));

        // GitHub Stars (count + positive delta + full area/line chart)
        let gh_stars = Data::GitHubOverview {
            login: "octocat".to_owned(),
            stars: 1428,
            day_growth: 5,
            week_growth: 34,
            month_growth: 120,
            year_growth: 900,
            day_series: vec![1, 2, 5],
            week_series: vec![10, 18, 26, 34],
            month_series: vec![100, 110, 115, 120],
            year_series: vec![500, 700, 900],
            top_repos: Vec::new(),
        };
        assert!(matches!(
            island_chip_from_data(Widget::GitHubOverview, Some(&gh_stars), None),
            WidgetChipSpec::IslandDevPill {
                icon: IslandDevIcon::Star,
                secondary: Some(ref delta),
                secondary_positive: true,
                ..
            } if delta == "+34"
        ));
        let stars_detail =
            island_dev_detail_from_data(Widget::GitHubOverview, Some(&gh_stars), None);
        assert!(matches!(
            stars_detail.body,
            IslandDevBody::StarsChart { delta_positive: true, ref points, .. } if points.len() == 4
        ));

        // Linear (thin progress bar + 4-column stat grid)
        let linear = Data::Linear {
            name: "Cycle 42".to_owned(),
            assigned: 25,
            started: 18,
            high_priority: 3,
            issues: Vec::new(),
        };
        assert!(matches!(
            island_chip_from_data(Widget::Linear, Some(&linear), None),
            WidgetChipSpec::IslandDevPill {
                icon: IslandDevIcon::Linear,
                ref primary,
                progress: Some(p),
                ..
            } if primary == "Linear" && (p - 0.72).abs() < 0.01
        ));
        let linear_detail = island_dev_detail_from_data(Widget::Linear, Some(&linear), None);
        assert!(matches!(
            linear_detail.body,
            IslandDevBody::StatGrid { columns: 4, boxed: false, ref cells, .. } if cells.len() == 4
        ));

        // Supabase
        let supabase = Data::Supabase {
            name: "prod".to_owned(),
            status: "ACTIVE_HEALTHY".to_owned(),
            project_ref: "abcdefghijklmnopqrst".to_owned(),
            requests: Some(18_400),
            region: Some("eu-central-1".to_owned()),
        };
        assert!(matches!(
            island_chip_from_data(Widget::Supabase, Some(&supabase), None),
            WidgetChipSpec::IslandDevPill {
                icon: IslandDevIcon::Supabase,
                ref primary,
                secondary: Some(_),
                ..
            } if primary == "Supabase"
        ));
        let supa_detail = island_dev_detail_from_data(Widget::Supabase, Some(&supabase), None);
        assert!(matches!(
            supa_detail.body,
            IslandDevBody::StatGrid { columns: 3, ref cells, .. } if cells[1].accent_positive
        ));

        // Resend
        let mut statuses = std::collections::BTreeMap::new();
        statuses.insert("bounced".to_owned(), 2);
        let resend = Data::Resend {
            sent: 1000,
            delivered: 993,
            statuses,
            domains: Some(2),
        };
        assert!(matches!(
            island_chip_from_data(Widget::Resend, Some(&resend), None),
            WidgetChipSpec::IslandDevPill {
                icon: IslandDevIcon::Resend,
                ref primary,
                secondary: Some(_),
                ..
            } if primary == "Resend"
        ));
        let resend_detail = island_dev_detail_from_data(Widget::Resend, Some(&resend), None);
        assert!(matches!(
            resend_detail.body,
            IslandDevBody::StatGrid { columns: 3, progress: Some((r, _)), .. } if (r - 0.993).abs() < 0.01
        ));

        // LeetCode (4-cell boxed grid)
        let leetcode = Data::LeetCode {
            username: "coder".to_owned(),
            solved: 126,
            easy: 60,
            medium: 54,
            hard: 12,
            streak: 47,
            active: 100,
            ranking: Some(10_000),
            dock_cells: [1; HEATMAP_DOCK_DAYS],
            flyout_cells: vec![1; HEATMAP_FLYOUT_DAYS],
        };
        assert!(matches!(
            island_chip_from_data(Widget::LeetCode, Some(&leetcode), None),
            WidgetChipSpec::IslandDevPill {
                icon: IslandDevIcon::LeetCode,
                ref primary,
                secondary: Some(ref solved),
                ..
            } if primary == "LeetCode" && solved == "126"
        ));
        let lc_detail = island_dev_detail_from_data(Widget::LeetCode, Some(&leetcode), None);
        assert!(matches!(
            lc_detail.body,
            IslandDevBody::StatGrid { columns: 4, boxed: true, ref cells, .. } if cells.len() == 4
        ));
    }

    #[test]
    fn dock_pr_issues_chip_keeps_both_counts_including_zeros() {
        let quiet = Data::GitHubNotifications {
            login: "octocat".to_owned(),
            open_prs: 0,
            open_issues: 0,
            prs: Vec::new(),
            issues: Vec::new(),
        };
        assert!(matches!(
            pr_issues_chip_from_data(Some(&quiet), None),
            WidgetChipSpec::GitHubPrIssues {
                ref prs,
                ref issues,
                available: true,
                issues_muted: false,
            } if prs == "0" && issues == "0"
        ));
        let busy = Data::GitHubNotifications {
            login: "octocat".to_owned(),
            open_prs: 7,
            open_issues: 0,
            prs: Vec::new(),
            issues: Vec::new(),
        };
        assert!(matches!(
            pr_issues_chip_from_data(Some(&busy), None),
            WidgetChipSpec::GitHubPrIssues {
                ref prs,
                ref issues,
                available: true,
                issues_muted: false,
            } if prs == "7" && issues == "0"
        ));
        assert!(matches!(
            island_chip_from_data(Widget::GitHubNotifications, Some(&busy), None),
            WidgetChipSpec::IslandDevPill {
                icon: IslandDevIcon::PullRequest,
                ref primary,
                secondary: Some(ref issues),
                secondary_icon: Some(IslandDevIcon::Issue),
                ..
            } if primary == "7" && issues == "0"
        ));
        assert!(matches!(
            pr_issues_chip_from_data(None, Some(Error::Unconfigured)),
            WidgetChipSpec::GitHubPrIssues {
                ref prs,
                ref issues,
                available: false,
                issues_muted: true,
            } if prs == "—" && issues == "—"
        ));
    }
}
