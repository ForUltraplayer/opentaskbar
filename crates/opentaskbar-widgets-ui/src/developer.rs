//! Developer widget polling and presentation shared by all dock monitors.
use opentaskbar_platform::connectivity::SpawnInherited as _;
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime};

use super::{
    DockSettings, FlyoutBlock, FlyoutSpec, IslandDevBadgeTone, IslandDevBody, IslandDevDetail,
    IslandDevIcon, IslandDevListItem, IslandDevStatCell, IssueCount, Rgb, WidgetChipSpec, format,
    loc,
    telemetry::{
        self, DeveloperData as Data, DeveloperError as Error, DeveloperWidget as Widget,
        HEATMAP_DOCK_DAYS,
    },
    widget_name,
};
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

pub(crate) const DETAIL_WIDTH: f32 = 404.0;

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

/// Selected time window in the GitHub Activity contribution map flyout.
/// Defaults to [`Self::Year`] so the full available heatmap window (up to 20 weeks) is shown on open.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ActivityPeriod {
    Day,
    Week,
    Month,
    #[default]
    Year,
}

impl ActivityPeriod {
    fn from_button_id(id: u32) -> Option<Self> {
        match id {
            1 => Some(Self::Day),
            2 => Some(Self::Week),
            3 => Some(Self::Month),
            4 => Some(Self::Year),
            _ => None,
        }
    }
}

/// Interactive state held by an open developer flyout session.
#[derive(Clone, Copy, Debug, Default)]
pub struct DeveloperFlyoutState {
    pub star_period: StarPeriod,
    pub activity_period: ActivityPeriod,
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
    /// The next fetch was asked for by the user, so it is not a background poll.
    user_requested: bool,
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
    poll_with(settings, reloaded, credential_file_stamp);
}

/// Modification time of `group`'s saved DPAPI secret (or the legacy GitHub
/// activity token), or `None` when neither file exists. Reads file metadata,
/// so callers must not hold `FEEDS`.
fn credential_file_stamp(group: Widget) -> Option<SystemTime> {
    let secret_stamp = group.secret_key().and_then(|key| {
        telemetry::secret_file_path(key)
            .and_then(|path| std::fs::metadata(path).ok())
            .and_then(|metadata| metadata.modified().ok())
    });
    secret_stamp.or_else(|| {
        (group == telemetry::DeveloperWidget::GitHubNotifications)
            .then(|| telemetry::secret_file_path(telemetry::LEGACY_GITHUB_ACTIVITY_TOKEN_SECRET))
            .flatten()
            .and_then(|path| std::fs::metadata(path).ok())
            .and_then(|metadata| metadata.modified().ok())
    })
}

/// Whether a poll re-reads `group`'s credential file: a settings reload, or a
/// membership, account or saved-secret change since the last poll. A group
/// with no saved feed and no enabled widgets is skipped entirely.
fn credential_probe_needed(
    reloaded: bool,
    feed: Option<&Feed>,
    enabled: &[Widget],
    identity: &str,
) -> bool {
    match feed {
        Some(feed) => {
            reloaded
                || !enabled.iter().copied().eq(feed.widgets.iter().copied())
                || feed.account != identity
        }
        None => !enabled.is_empty(),
    }
}

/// Enabled widgets of `group` in settings order.
fn enabled_widgets(group: Widget, settings: &DockSettings) -> Vec<Widget> {
    Widget::ALL
        .into_iter()
        .filter(|widget| widget.group() == group && settings.is_widget_enabled(widget.id()))
        .collect()
}

/// Poll with an injectable credential-file stamp probe. The probe runs outside
/// the `FEEDS` lock so slow file metadata I/O cannot block snapshots.
fn poll_with(
    settings: &DockSettings,
    reloaded: bool,
    mut probe: impl FnMut(Widget) -> Option<SystemTime>,
) {
    let probe_groups: Vec<Widget> = {
        let Ok(feeds) = FEEDS.lock() else { return };
        GROUPS
            .into_iter()
            .filter(|&group| {
                let enabled = enabled_widgets(group, settings);
                credential_probe_needed(
                    reloaded,
                    feeds.get(&group),
                    &enabled,
                    account(group, settings),
                )
            })
            .collect()
    };
    let probes: Vec<(Widget, Option<SystemTime>)> = probe_groups
        .into_iter()
        .map(|group| (group, probe(group)))
        .collect();
    let Ok(mut feeds) = FEEDS.lock() else { return };
    let now = Instant::now();
    let mut repositories = None;
    let offline = std::cell::LazyCell::new(opentaskbar_platform::connectivity::is_offline);
    for group in GROUPS {
        let enabled = enabled_widgets(group, settings);
        if enabled.is_empty() && !feeds.contains_key(&group) {
            continue;
        }
        let identity = account(group, settings);
        let repositories = repositories.get_or_insert_with(|| github_repositories(settings));
        let feed = feeds.entry(group).or_default();
        let membership_changed = !enabled.iter().copied().eq(feed.widgets.iter().copied());
        let identity_changed = feed.account != identity;
        let repositories_changed = feed.repositories != *repositories;
        let credential_stamp = if reloaded || membership_changed || identity_changed {
            probes
                .iter()
                .find(|(probed, _)| *probed == group)
                .map_or(feed.credential_stamp, |(_, stamp)| *stamp)
        } else {
            feed.credential_stamp
        };
        let credentials_changed = credential_stamp != feed.credential_stamp;
        if membership_changed || identity_changed || repositories_changed || credentials_changed {
            feed.widgets = enabled;
            identity.clone_into(&mut feed.account);
            feed.repositories.clone_from(repositories);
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
        // Membership changes must invalidate stale workers even while offline.
        if !feed.user_requested && opentaskbar_platform::connectivity::is_background() && *offline {
            continue;
        }
        feed.busy = true;
        let user_requested = std::mem::take(&mut feed.user_requested);
        let _scope = opentaskbar_platform::connectivity::background_scope(
            !user_requested && opentaskbar_platform::connectivity::is_background(),
        );
        let generation = feed.generation;
        let widgets = feed.widgets.clone();
        let account = feed.account.clone();
        let repositories = feed.repositories.clone();
        if telemetry::spawn_named(
            "developer-widgets".to_owned(),
            Box::new(move || refresh(group, generation, &widgets, &account, &repositories)),
        )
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
        feed.user_requested = true;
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
            format!("{count} · {}", loc::t(loc::Key::DeveloperDays.arg("14")))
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

/// Whether the shared `dev_github_activity` feed currently has a fetch in flight.
pub(crate) fn github_activity_loading() -> bool {
    FEEDS.lock().is_ok_and(|feeds| {
        feeds
            .get(&Widget::GitHubActivity.group())
            .is_some_and(|feed| feed.busy && feed.widgets.contains(&Widget::GitHubActivity))
    })
}

pub(crate) fn snapshot(
    widget: Widget,
    settings: &DockSettings,
) -> (Option<Arc<Data>>, Option<Error>) {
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

pub(crate) fn status(error: Option<Error>, cached: bool) -> String {
    let label = loc::t(match error {
        None => "AiUsageStatusLoading",
        Some(Error::Unconfigured) => "DeveloperConfigure",
        Some(Error::Unauthorized | Error::Forbidden) => "DeveloperAccessDenied",
        Some(Error::NotFound) => "DeveloperAccountNotFound",
        Some(Error::RateLimited(_)) => "DeveloperRateLimited",
        Some(Error::InvalidResponse | Error::Unavailable) => "SystemDataUnavailable",
    });
    if cached && error.is_some() {
        format!("{} · {label}", loc::t(loc::Key::DeveloperCached))
    } else {
        label.to_owned()
    }
}

pub(crate) fn project_status(provider_status: &str) -> String {
    if provider_status == "ACTIVE_HEALTHY" {
        loc::t(loc::Key::DeveloperHealthy).to_owned()
    } else {
        provider_status.to_owned()
    }
}

pub(crate) fn format_delta(growth: u64) -> String {
    format!("+{}", format::compact_count(growth))
}

/// Delivered share of the emails sent in the rolling seven-day window.
pub(crate) fn delivery_rate(sent: u64, delivered: u64) -> String {
    if sent == 0 {
        return "–".to_owned();
    }
    let percent = (delivered.saturating_mul(100) + sent / 2)
        .checked_div(sent)
        .unwrap_or(0) as u32;
    format::format_percent(percent)
}

fn status_label(status: &str) -> String {
    match status {
        "bounced" => return loc::t(loc::Key::DeveloperBounced).to_owned(),
        "delivered" => return loc::t(loc::Key::DeveloperDelivered).to_owned(),
        _ => {}
    }
    let mut chars = status.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

fn delivery_status_tint(status: &str, tones: crate::flyout_detail::GalleryTones) -> Rgb {
    match status {
        "delivered" | "opened" | "clicked" | "sent" => tones.mint,
        "bounced" | "complained" | "failed" => tones.amber,
        _ => tones.accent,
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
    ranking.map_or_else(|| "–".to_owned(), |r| format!("#{r}"))
}

fn short_date(iso: &str) -> Option<String> {
    let date = iso.split('T').next()?.trim();
    date.get(5..10).map(str::to_owned)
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
            loc::t(loc::Key::DeveloperDays.arg(&streak.to_string()))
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
    let metric = |key: &str, value: u64| (loc::t(key).to_owned(), value.to_string());
    match data {
        Data::Resend {
            sent, delivered, ..
        } => vec![
            metric("DeveloperSentWeek", *sent),
            metric("DeveloperDelivered", *delivered),
            (
                loc::t(loc::Key::DeveloperDeliveryRate).to_owned(),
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
            (
                loc::t(loc::Key::DeveloperProjectRef).to_owned(),
                project_ref.clone(),
            ),
            (
                loc::t(loc::Key::WidgetDetailStatus).to_owned(),
                project_status(status),
            ),
            (
                loc::t(loc::Key::DeveloperRequestsDay).to_owned(),
                requests.map_or_else(|| "–".to_owned(), |n| n.to_string()),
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
                loc::t(loc::Key::DeveloperStreak).to_owned(),
                loc::t(loc::Key::DeveloperDays.arg(&streak.to_string())),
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
            (
                loc::t(loc::Key::DeveloperDay).to_owned(),
                format_delta(*day_growth),
            ),
            (
                loc::t(loc::Key::DeveloperWeek).to_owned(),
                format_delta(*week_growth),
            ),
            (
                loc::t(loc::Key::DeveloperMonth).to_owned(),
                format_delta(*month_growth),
            ),
            (
                loc::t(loc::Key::DeveloperYear).to_owned(),
                format_delta(*year_growth),
            ),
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
                loc::t(loc::Key::DeveloperStreak).to_owned(),
                loc::t(loc::Key::DeveloperDays.arg(&streak.to_string())),
            ),
            (
                loc::t(loc::Key::DeveloperRank).to_owned(),
                format_rank(*ranking),
            ),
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
        let placeholder = if error.is_none() { "…" } else { "–" };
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

pub(crate) fn flyout_with_state(
    widget: Widget,
    settings: &DockSettings,
    state: DeveloperFlyoutState,
    is_dark: bool,
) -> FlyoutSpec {
    let (data, error) = snapshot(widget, settings);
    let mut blocks = Vec::new();
    let tones = crate::flyout_detail::gallery_tones(is_dark);
    if let Some(data) = data.as_deref() {
        build_flyout_blocks(data, state, &mut blocks, tones);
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
            title: Cow::Owned(status(error, data.is_some())),
            detail: None,
            action_id: None,
            action_label: None,
        });
    }
    if gallery_panel {
        return FlyoutSpec {
            atmosphere: None,
            title: Cow::Borrowed(""),
            subtitle: None,
            width_dips: DETAIL_WIDTH,
            blocks,
        };
    }
    FlyoutSpec {
        atmosphere: None,
        title: Cow::Owned(widget_name(widget.id())),
        subtitle: data.as_deref().and_then(subtitle),
        width_dips: DETAIL_WIDTH,
        blocks,
    }
}

pub(crate) fn build_flyout_blocks(
    data: &Data,
    state: DeveloperFlyoutState,
    blocks: &mut Vec<FlyoutBlock>,
    tones: crate::flyout_detail::GalleryTones,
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
                    tones.mint,
                    loc::t(loc::Key::DeveloperOpenPulls).to_owned(),
                    open_prs.to_string(),
                ),
                (
                    0xE946,
                    tones.blue,
                    loc::t(loc::Key::DeveloperOpenIssues).to_owned(),
                    open_issues.to_string(),
                ),
            ]));
            blocks.push(FlyoutBlock::StatusHeader {
                title: Cow::Borrowed(loc::t(loc::Key::DeveloperOpenPulls)),
                status_label: open_prs.to_string(),
                status_color: tones.mint,
                action_id: None,
                action_label: None,
            });
            if prs.is_empty() {
                blocks.push(FlyoutBlock::Note(Cow::Borrowed(loc::t(
                    loc::Key::DeveloperNoOpenPrs,
                ))));
            } else {
                for (i, item) in prs.iter().enumerate() {
                    blocks.push(FlyoutBlock::GlyphActionRow {
                        id: 100 + i as u32,
                        glyph: 0xE8AB,
                        glyph_color: tones.mint,
                        title: item.title.clone(),
                        subtitle: Some(format!("{} #{}", item.repo, item.number)),
                        badge: short_date(&item.updated_at),
                    });
                }
            }
            blocks.push(FlyoutBlock::Separator);
            blocks.push(FlyoutBlock::StatusHeader {
                title: Cow::Borrowed(loc::t(loc::Key::DeveloperOpenIssues)),
                status_label: open_issues.to_string(),
                status_color: tones.blue,
                action_id: None,
                action_label: None,
            });
            if issues.is_empty() {
                blocks.push(FlyoutBlock::Note(Cow::Borrowed(loc::t(
                    loc::Key::DeveloperNoOpenIssues,
                ))));
            } else {
                for (i, item) in issues.iter().enumerate() {
                    blocks.push(FlyoutBlock::GlyphActionRow {
                        id: 200 + i as u32,
                        glyph: 0xE946,
                        glyph_color: tones.blue,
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
                glyph_color: tones.amber,
                title: Cow::Owned(stars.to_string()),
                subtitle: Some(loc::t(loc::Key::DeveloperTotalStars).to_owned()),
                right_value: Some(format_delta(selected_growth)),
            });
            blocks.push(FlyoutBlock::ButtonBar(vec![
                FlyoutButton::new(
                    1,
                    loc::t(loc::Key::DeveloperDay),
                    state.star_period == StarPeriod::Day,
                ),
                FlyoutButton::new(
                    2,
                    loc::t(loc::Key::DeveloperWeekShort),
                    state.star_period == StarPeriod::Week,
                ),
                FlyoutButton::new(
                    3,
                    loc::t(loc::Key::DeveloperMonthShort),
                    state.star_period == StarPeriod::Month,
                ),
                FlyoutButton::new(
                    4,
                    loc::t(loc::Key::DeveloperYearShort),
                    state.star_period == StarPeriod::Year,
                ),
            ]));
            let period_label = loc::t(state.star_period.label_key());
            let chart_points: Vec<f32> = raw_series.iter().map(|&v| v as f32).collect();
            blocks.push(FlyoutBlock::Chart {
                label: loc::t(loc::Key::DeveloperStarGrowthPeriod.arg(period_label)),
                series: vec![(loc::t(loc::Key::DeveloperStars).to_owned(), chart_points)],
                accent: tones.amber,
            });
            blocks.push(FlyoutBlock::IconMetricTiles(vec![
                (
                    0xEC92,
                    tones.amber,
                    loc::t(loc::Key::DeveloperDay).to_owned(),
                    format_delta(*day_growth),
                ),
                (
                    0xE8BF,
                    tones.blue,
                    loc::t(loc::Key::DeveloperWeek).to_owned(),
                    format_delta(*week_growth),
                ),
                (
                    0xE787,
                    tones.mint,
                    loc::t(loc::Key::DeveloperMonth).to_owned(),
                    format_delta(*month_growth),
                ),
                (
                    0xE9D2,
                    tones.accent,
                    loc::t(loc::Key::DeveloperYear).to_owned(),
                    format_delta(*year_growth),
                ),
            ]));
            if !top_repos.is_empty() {
                blocks.push(FlyoutBlock::Separator);
                blocks.push(FlyoutBlock::StatusHeader {
                    title: Cow::Borrowed(loc::t(loc::Key::DeveloperTopRepos)),
                    status_label: top_repos.len().to_string(),
                    status_color: tones.amber,
                    action_id: None,
                    action_label: None,
                });
                for (i, repo) in top_repos.iter().enumerate() {
                    let sub = (repo.recent_growth > 0).then(|| {
                        loc::t(
                            loc::Key::DeveloperStarsRecent.arg(&format_delta(repo.recent_growth)),
                        )
                    });
                    blocks.push(FlyoutBlock::GlyphActionRow {
                        id: 100 + i as u32,
                        glyph: 0xE735,
                        glyph_color: tones.amber,
                        title: repo.name.clone(),
                        subtitle: sub,
                        badge: Some(format!("★ {}", format::compact_count(repo.stars))),
                    });
                }
            }
        }
        Data::GitHubActivity {
            today,
            week,
            month,
            flyout_cells,
            flyout_total,
            ..
        } => {
            use opentaskbar_ui::flyout::{GalleryInk, GalleryItem, GallerySurface, GalleryText};
            let gallery = crate::flyout_detail::gallery;
            let full_days = flyout_cells.len();
            let full_label = if full_days >= 7 && full_days % 7 == 0 {
                loc::t(loc::Key::DeveloperWeeksShort.arg(&(full_days / 7).to_string()))
            } else {
                loc::t(loc::Key::DeveloperDays.arg(&full_days.to_string()))
            };
            let (selected_total, visible_cells, period_caption) = match state.activity_period {
                ActivityPeriod::Day => {
                    let slice = &flyout_cells[full_days.saturating_sub(1)..];
                    (
                        *today,
                        slice.to_vec(),
                        loc::t(loc::Key::DeveloperDay).to_owned(),
                    )
                }
                ActivityPeriod::Week => {
                    let slice = &flyout_cells[full_days.saturating_sub(7)..];
                    (
                        *week,
                        slice.to_vec(),
                        loc::t(loc::Key::DeveloperWeek).to_owned(),
                    )
                }
                ActivityPeriod::Month => {
                    // Rolling last 30 days to match `month` (`sum_last(30)`) and `DeveloperMonth`.
                    let slice = &flyout_cells[full_days.saturating_sub(30)..];
                    (
                        *month,
                        slice.to_vec(),
                        loc::t(loc::Key::DeveloperMonth).to_owned(),
                    )
                }
                ActivityPeriod::Year => {
                    // Reflect the actual heatmap window instead of mixing it with the 365-day total.
                    let caption = if full_days >= 7 && full_days % 7 == 0 {
                        loc::t(loc::Key::DeveloperLastWeeksCount.arg(&(full_days / 7).to_string()))
                    } else {
                        loc::t(loc::Key::DeveloperDays.arg(&full_days.to_string()))
                    };
                    let total = if full_days == 0 { 0 } else { *flyout_total };
                    (total, flyout_cells.clone(), caption)
                }
            };
            blocks.push(gallery(GalleryItem::Surface(GallerySurface::Neutral), 0.0));
            blocks.push(gallery(
                GalleryItem::Head {
                    glyph: 0xE943,
                    tone: tones.blue,
                    title: loc::t(loc::Key::DeveloperContributionMapTitle).to_owned(),
                    right: None,
                    select: None,
                },
                12.0,
            ));
            blocks.push(FlyoutBlock::ButtonBar(vec![
                FlyoutButton::new(
                    1,
                    loc::t(loc::Key::DeveloperDay),
                    state.activity_period == ActivityPeriod::Day,
                ),
                FlyoutButton::new(
                    2,
                    loc::t(loc::Key::DeveloperWeekShort),
                    state.activity_period == ActivityPeriod::Week,
                ),
                FlyoutButton::new(
                    3,
                    loc::t(loc::Key::DeveloperMonthShort),
                    state.activity_period == ActivityPeriod::Month,
                ),
                FlyoutButton::new(4, full_label, state.activity_period == ActivityPeriod::Year),
            ]));
            blocks.push(gallery(
                GalleryItem::Heat {
                    levels: visible_cells,
                },
                14.0,
            ));
            blocks.push(gallery(
                GalleryItem::Spread {
                    left: GalleryText::new(period_caption, 14.0, false, GalleryInk::Sub),
                    right: Some(GalleryText::new(
                        loc::t(
                            loc::Key::DeveloperContributionsTotal.arg(&selected_total.to_string()),
                        ),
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
                    tones.amber,
                    loc::t(loc::Key::DeveloperSolved).to_owned(),
                    solved.to_string(),
                ),
                (
                    0xE945,
                    tones.amber,
                    loc::t(loc::Key::DeveloperStreak).to_owned(),
                    loc::t(loc::Key::DeveloperDays.arg(&streak.to_string())),
                ),
                (
                    0xE735,
                    tones.amber,
                    loc::t(loc::Key::DeveloperRank).to_owned(),
                    format_rank(*ranking),
                ),
                (
                    0xE787,
                    tones.blue,
                    loc::t(loc::Key::DeveloperActiveDays).to_owned(),
                    active.to_string(),
                ),
            ]));
            blocks.push(FlyoutBlock::IconMetricTiles(vec![
                (
                    0xE930,
                    tones.mint,
                    loc::t(loc::Key::DeveloperEasy).to_owned(),
                    easy.to_string(),
                ),
                (
                    0xE945,
                    tones.amber,
                    loc::t(loc::Key::DeveloperMedium).to_owned(),
                    medium.to_string(),
                ),
                (
                    0xE7BA,
                    tones.red,
                    loc::t(loc::Key::DeveloperHard).to_owned(),
                    hard.to_string(),
                ),
            ]));
            blocks.push(FlyoutBlock::HeatmapGrid {
                label: loc::t(loc::Key::DeveloperSubmissions).to_owned(),
                palette: opentaskbar_design::HeatmapPalette::LeetCodeAmber,
                rows: 7,
                cols: 16,
                cells: flyout_cells[flyout_cells.len().saturating_sub(16 * 7)..].to_vec(),
                less_label: loc::t(loc::Key::DeveloperHeatmapLess).to_owned(),
                more_label: loc::t(loc::Key::DeveloperHeatmapMore).to_owned(),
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
                glyph_color: tones.accent,
                title: Cow::Owned(format::compact_count(*assigned)),
                subtitle: Some(name.clone()),
                right_value: Some(format!("{started}/{assigned}")),
            });
            blocks.push(FlyoutBlock::IconMetricTiles(vec![
                (
                    0xE9D9,
                    tones.accent,
                    loc::t(loc::Key::DeveloperOpen).to_owned(),
                    assigned.to_string(),
                ),
                (
                    0xE768,
                    tones.blue,
                    loc::t(loc::Key::DeveloperInProgress).to_owned(),
                    started.to_string(),
                ),
                (
                    0xE7BA,
                    tones.amber,
                    loc::t(loc::Key::DeveloperHighPriority).to_owned(),
                    high_priority.to_string(),
                ),
                (
                    0xE81E,
                    tones.accent,
                    loc::t(loc::Key::DeveloperNotStarted).to_owned(),
                    assigned.saturating_sub(*started).to_string(),
                ),
            ]));
            if !issues.is_empty() {
                blocks.push(FlyoutBlock::Separator);
                blocks.push(FlyoutBlock::StatusHeader {
                    title: Cow::Borrowed(loc::t(loc::Key::DeveloperAssigned)),
                    status_label: issues.len().to_string(),
                    status_color: tones.accent,
                    action_id: None,
                    action_label: None,
                });
                for issue in issues {
                    blocks.push(FlyoutBlock::GlyphStatRow {
                        glyph: 0xE9D9,
                        glyph_color: if issue.is_high_priority() {
                            tones.amber
                        } else {
                            tones.accent
                        },
                        icon: None,
                        label: issue.title.clone(),
                        detail: Some(issue.identifier.clone()),
                        value: issue.state.name.clone(),
                    });
                }
            }
            blocks.push(FlyoutBlock::ButtonBar(vec![
                FlyoutButton::new(ACTION_REFRESH, loc::t(loc::Key::AiUsageRefresh), false)
                    .with_glyph(0xE72C),
                FlyoutButton::new(
                    ACTION_OPEN_DASHBOARD,
                    loc::t(loc::Key::AiUsageOpenDashboard),
                    false,
                )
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
                glyph_color: tones.accent,
                title: Cow::Owned(format::compact_count(*sent)),
                subtitle: Some(loc::t(loc::Key::DeveloperSentWeek).to_owned()),
                right_value: Some(rate.clone()),
            });
            blocks.push(FlyoutBlock::IconMetricTiles(vec![
                (
                    0xE724,
                    tones.accent,
                    loc::t(loc::Key::NetworkSessionSent).to_owned(),
                    sent.to_string(),
                ),
                (
                    0xE73E,
                    tones.mint,
                    loc::t(loc::Key::DeveloperDelivered).to_owned(),
                    delivered.to_string(),
                ),
                (
                    0xE7BA,
                    tones.amber,
                    loc::t(loc::Key::DeveloperBounced).to_owned(),
                    bounced.to_string(),
                ),
                (
                    0xE774,
                    tones.blue,
                    loc::t(loc::Key::DeveloperDomains).to_owned(),
                    domains.map_or_else(|| "–".to_owned(), |domains| domains.to_string()),
                ),
            ]));
            if !statuses.is_empty() {
                blocks.push(FlyoutBlock::Separator);
                blocks.push(FlyoutBlock::StatusHeader {
                    title: Cow::Borrowed(loc::t(loc::Key::DeveloperDeliveryRate)),
                    status_label: rate,
                    status_color: tones.mint,
                    action_id: None,
                    action_label: None,
                });
                for (status, count) in statuses {
                    blocks.push(FlyoutBlock::GlyphStatRow {
                        glyph: delivery_status_glyph(status),
                        glyph_color: delivery_status_tint(status, tones),
                        icon: None,
                        label: status_label(status),
                        detail: None,
                        value: count.to_string(),
                    });
                }
            }
            blocks.push(FlyoutBlock::ButtonBar(vec![
                FlyoutButton::new(ACTION_REFRESH, loc::t(loc::Key::AiUsageRefresh), false)
                    .with_glyph(0xE72C),
                FlyoutButton::new(
                    ACTION_OPEN_DASHBOARD,
                    loc::t(loc::Key::AiUsageOpenDashboard),
                    false,
                )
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
            let requests_text = requests.map_or_else(|| "–".to_owned(), format::compact_count);
            blocks.push(FlyoutBlock::HeroHeader {
                glyph: 0xE81E,
                glyph_color: tones.mint,
                title: Cow::Owned(project_status(project_state)),
                subtitle: Some(name.clone()),
                right_value: Some(requests_text.clone()),
            });
            blocks.push(FlyoutBlock::IconMetricTiles(vec![
                (
                    0xE9D9,
                    tones.mint,
                    loc::t(loc::Key::DeveloperRequests).to_owned(),
                    requests_text,
                ),
                (
                    0xE73E,
                    if healthy { tones.mint } else { tones.amber },
                    loc::t(loc::Key::WidgetDetailStatus).to_owned(),
                    project_status(project_state),
                ),
                (
                    0xE774,
                    tones.blue,
                    loc::t(loc::Key::DeveloperRegion).to_owned(),
                    region.clone().unwrap_or_else(|| "–".to_owned()),
                ),
                (
                    0xE8B7,
                    tones.accent,
                    loc::t(loc::Key::DeveloperProjectRef).to_owned(),
                    project_ref.clone(),
                ),
            ]));
            blocks.push(FlyoutBlock::ButtonBar(vec![
                FlyoutButton::new(ACTION_REFRESH, loc::t(loc::Key::AiUsageRefresh), false)
                    .with_glyph(0xE72C),
                FlyoutButton::new(
                    ACTION_OPEN_DASHBOARD,
                    loc::t(loc::Key::AiUsageOpenDashboard),
                    false,
                )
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
        Data::GitHubActivity { .. } => {
            if let Some(period) = ActivityPeriod::from_button_id(action_id) {
                state.activity_period = period;
                return DeveloperClickOutcome::Refresh;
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
        Data::LeetCode { .. } => DeveloperClickOutcome::None,
    }
}

/// Builds a deterministic developer flyout spec from caller-provided synthetic data.
/// Never reads global `FEEDS`, credentials, disk, or network.
#[must_use]
pub fn preview_flyout_spec(
    id: &str,
    data: &Data,
    state: DeveloperFlyoutState,
    is_dark: bool,
) -> FlyoutSpec {
    let mut blocks = Vec::new();
    build_flyout_blocks(
        data,
        state,
        &mut blocks,
        crate::flyout_detail::gallery_tones(is_dark),
    );
    let gallery = matches!(blocks.first(), Some(FlyoutBlock::Gallery { .. }));
    FlyoutSpec {
        atmosphere: None,
        title: if gallery {
            Cow::Borrowed("")
        } else {
            Cow::Owned(widget_name(id))
        },
        subtitle: None,
        width_dips: DETAIL_WIDTH,
        blocks,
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
            "–".to_owned()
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
                    loc::t(loc::Key::DeveloperDays.arg(&streak.to_string())),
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
                    loc::t(loc::Key::WidgetDetailStatus).to_owned(),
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
            let empty_message = items
                .is_empty()
                .then(|| loc::t(loc::Key::DeveloperNoOpenPrs).to_owned());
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
                loc::t(loc::Key::DeveloperCurrentStreak.arg(&streak.to_string()))
            ),
            meta_positive: false,
            body: IslandDevBody::Heatmap {
                cells: island_cells.clone(),
                first_day: *island_start_day,
                summary: loc::t(loc::Key::DeveloperHeatmapRange.arg("6")),
                less_label: loc::t(loc::Key::DeveloperHeatmapLess).to_owned(),
                more_label: loc::t(loc::Key::DeveloperHeatmapMore).to_owned(),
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
                meta: loc::t(period_key).to_owned(),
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
                        cell(
                            assigned.to_string(),
                            loc::t(loc::Key::DeveloperAssigned).to_owned(),
                            false,
                        ),
                        cell(
                            started.to_string(),
                            loc::t(loc::Key::DeveloperInProgress).to_owned(),
                            false,
                        ),
                        cell(
                            high_priority.to_string(),
                            loc::t(loc::Key::DeveloperHighPriority).to_owned(),
                            false,
                        ),
                        cell(
                            not_started.to_string(),
                            loc::t(loc::Key::DeveloperNotStarted).to_owned(),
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
                            requests.map_or_else(|| "–".to_owned(), format::compact_count),
                            loc::t(loc::Key::DeveloperRequests).to_owned(),
                            false,
                        ),
                        cell(
                            project_status(project_state),
                            loc::t(loc::Key::WidgetDetailStatus).to_owned(),
                            healthy,
                        ),
                        cell(
                            project_ref.clone(),
                            loc::t(loc::Key::DeveloperProjectRef).to_owned(),
                            false,
                        ),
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
                    .map(|count| format!("{count} {}", loc::t(loc::Key::DeveloperDomains)))
                    .unwrap_or_default(),
                meta_positive: false,
                body: IslandDevBody::StatGrid {
                    columns: 3,
                    boxed: false,
                    cells: vec![
                        cell(
                            format::compact_count(*sent),
                            loc::t(loc::Key::DeveloperSentWeek).to_owned(),
                            false,
                        ),
                        cell(
                            delivery_rate(*sent, *delivered),
                            loc::t(loc::Key::DeveloperDeliveryRate).to_owned(),
                            *sent > 0 && *delivered > 0,
                        ),
                        cell(
                            bounced.to_string(),
                            loc::t(loc::Key::DeveloperBounced).to_owned(),
                            false,
                        ),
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
            meta: loc::t(loc::Key::DeveloperDays.arg(&streak.to_string())),
            meta_positive: false,
            body: IslandDevBody::StatGrid {
                columns: 4,
                boxed: true,
                cells: vec![
                    cell(
                        easy.to_string(),
                        loc::t(loc::Key::DeveloperEasy).to_owned(),
                        false,
                    ),
                    cell(
                        medium.to_string(),
                        loc::t(loc::Key::DeveloperMedium).to_owned(),
                        false,
                    ),
                    cell(
                        hard.to_string(),
                        loc::t(loc::Key::DeveloperHard).to_owned(),
                        false,
                    ),
                    cell(
                        solved.to_string(),
                        loc::t(loc::Key::DeveloperSolved).to_owned(),
                        false,
                    ),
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
                (
                    loc::t(loc::Key::DeveloperSolved).to_owned(),
                    solved.to_string(),
                ),
                (
                    format!(
                        "{} / {} / {}",
                        loc::t(loc::Key::DeveloperEasy),
                        loc::t(loc::Key::DeveloperMedium),
                        loc::t(loc::Key::DeveloperHard)
                    ),
                    format!("{easy} / {medium} / {hard}"),
                ),
                (
                    loc::t(loc::Key::DeveloperStreak).to_owned(),
                    loc::t(loc::Key::DeveloperDays.arg(&streak.to_string())),
                ),
                (
                    loc::t(loc::Key::DeveloperRank).to_owned(),
                    format_rank(*ranking),
                ),
            ],
            _ => metrics(data),
        })
        .into_iter()
        .take(4)
        .map(|(label, value)| super::WidgetRuntime::island_detail_row(label, value, None))
        .collect();
    if rows.is_empty() {
        rows.push(super::WidgetRuntime::island_detail_row(
            loc::t(loc::Key::WidgetDetailStatus),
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
        headline: data.as_deref().map_or_else(|| "–".to_owned(), summary),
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
                loc::t(loc::Key::Settings),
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

    /// Serializes tests that drive the process-wide developer feed table.
    static FEEDS_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn lock_feeds() -> std::sync::MutexGuard<'static, HashMap<Widget, Feed>> {
        FEEDS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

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
        let _feeds_lock = FEEDS_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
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
    fn credential_probes_run_only_on_reload_membership_or_account_changes() {
        let feed = Feed {
            widgets: vec![Widget::Resend],
            account: "ada".to_owned(),
            credential_stamp: Some(SystemTime::UNIX_EPOCH),
            ..Default::default()
        };
        // Idle poll: nothing changed, so no disk probe.
        assert!(!credential_probe_needed(
            false,
            Some(&feed),
            &[Widget::Resend],
            "ada"
        ));
        // A settings reload always re-reads the credential files.
        assert!(credential_probe_needed(
            true,
            Some(&feed),
            &[Widget::Resend],
            "ada"
        ));
        // Enabling or disabling a member widget invalidates the probe.
        assert!(credential_probe_needed(false, Some(&feed), &[], "ada"));
        assert!(credential_probe_needed(
            false,
            Some(&feed),
            &[Widget::Resend, Widget::Linear],
            "ada"
        ));
        // Changing the account does too.
        assert!(credential_probe_needed(
            false,
            Some(&feed),
            &[Widget::Resend],
            "grace"
        ));
        // A group with no saved feed is skipped until it has enabled widgets.
        assert!(!credential_probe_needed(false, None, &[], ""));
        assert!(!credential_probe_needed(true, None, &[], ""));
        assert!(credential_probe_needed(false, None, &[Widget::Resend], ""));
    }

    #[test]
    fn poll_probes_credential_metadata_without_holding_the_feed_lock() {
        let _feeds_lock = FEEDS_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let group = Widget::Resend;
        let stale = SystemTime::UNIX_EPOCH + Duration::from_hours(24);
        let fresh = SystemTime::UNIX_EPOCH + Duration::from_hours(72);
        lock_feeds().insert(
            group,
            Feed {
                widgets: vec![group],
                credential_stamp: Some(stale),
                generation: 3,
                busy: true,
                cooldown: Some(Instant::now() + Duration::from_hours(1)),
                ..Default::default()
            },
        );
        let mut settings = DockSettings::default();
        settings.set_widget_enabled(group.id(), true);

        let mut probed = Vec::new();
        poll_with(&settings, true, |probed_group| {
            assert!(
                FEEDS.try_lock().is_ok(),
                "the credential probe must run outside the FEEDS lock"
            );
            probed.push(probed_group);
            (probed_group == group).then_some(fresh)
        });

        let (credential_stamp, generation, cooldown) = {
            let feeds = lock_feeds();
            let feed = &feeds[&group];
            let values = (feed.credential_stamp, feed.generation, feed.cooldown);
            drop(feeds);
            values
        };
        lock_feeds().remove(&group);

        assert!(probed.contains(&group));
        assert_eq!(credential_stamp, Some(fresh));
        assert_eq!(generation, 4);
        assert_eq!(
            cooldown, None,
            "a rotated credential clears the previous cooldown"
        );
    }

    #[test]
    fn every_developer_flyout_has_no_atmosphere() {
        let settings = DockSettings::default();
        for widget in Widget::ALL {
            assert_eq!(
                flyout_with_state(widget, &settings, DeveloperFlyoutState::default(), true)
                    .atmosphere,
                None,
                "{widget:?}"
            );
        }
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
        build_flyout_blocks(
            &linear,
            DeveloperFlyoutState::default(),
            &mut blocks,
            crate::flyout_detail::gallery_tones(true),
        );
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
        build_flyout_blocks(
            &resend,
            DeveloperFlyoutState::default(),
            &mut blocks,
            crate::flyout_detail::gallery_tones(true),
        );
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
        build_flyout_blocks(
            &supabase,
            DeveloperFlyoutState::default(),
            &mut blocks,
            crate::flyout_detail::gallery_tones(true),
        );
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
        build_flyout_blocks(
            &data,
            DeveloperFlyoutState::default(),
            &mut blocks,
            crate::flyout_detail::gallery_tones(true),
        );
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
                ..Default::default()
            },
            &mut blocks,
            crate::flyout_detail::gallery_tones(true),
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
                .any(|b| matches!(b, FlyoutBlock::Chart { accent, .. } if *accent == crate::flyout_detail::gallery_tones(true).amber))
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
        build_flyout_blocks(
            &gh,
            DeveloperFlyoutState::default(),
            &mut gh_blocks,
            crate::flyout_detail::gallery_tones(true),
        );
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
        build_flyout_blocks(
            &lc,
            DeveloperFlyoutState::default(),
            &mut lc_blocks,
            crate::flyout_detail::gallery_tones(true),
        );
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
            format!(
                "912 · {}",
                loc::t(loc::Key::DeveloperCurrentStreak.arg("14"))
            )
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
            } if prs == "–" && issues == "–"
        ));
    }

    #[test]
    fn github_activity_period_switching_updates_slice_and_handles_empty_cells() {
        let make_cells = |n| (0..n).map(|i| (i % 5) as u8).collect::<Vec<_>>();
        let gh = Data::GitHubActivity {
            login: "octocat".to_owned(),
            today: 4,
            week: 22,
            month: 85,
            year: 912,
            streak: 14,
            dock_cells: [1; HEATMAP_DOCK_DAYS],
            flyout_cells: make_cells(HEATMAP_FLYOUT_DAYS),
            flyout_total: 280,
            island_cells: make_cells(HEATMAP_ISLAND_DAYS),
            island_start_day: 20_000,
        };
        let build = |data: &Data, period| {
            let mut blocks = Vec::new();
            build_flyout_blocks(
                data,
                DeveloperFlyoutState {
                    activity_period: period,
                    ..Default::default()
                },
                &mut blocks,
                crate::flyout_detail::gallery_tones(true),
            );
            blocks
        };
        let heat_len = |data: &Data, period| {
            build(data, period)
                .into_iter()
                .find_map(|b| match b {
                    FlyoutBlock::Gallery {
                        item: opentaskbar_ui::flyout::GalleryItem::Heat { levels },
                        ..
                    } => Some(levels.len()),
                    _ => None,
                })
                .expect("heatmap block")
        };
        let spread_texts = |data: &Data, period| {
            build(data, period)
                .into_iter()
                .find_map(|b| match b {
                    FlyoutBlock::Gallery {
                        item:
                            opentaskbar_ui::flyout::GalleryItem::Spread {
                                left,
                                right: Some(right),
                                ..
                            },
                        ..
                    } => Some((left.text, right.text)),
                    _ => None,
                })
                .expect("spread block")
        };
        let button_labels = |data: &Data| -> Vec<String> {
            build(data, ActivityPeriod::Year)
                .into_iter()
                .find_map(|b| match b {
                    FlyoutBlock::ButtonBar(buttons) => Some(
                        buttons
                            .into_iter()
                            .map(|btn| btn.label.into_owned())
                            .collect(),
                    ),
                    _ => None,
                })
                .expect("period buttons")
        };

        assert_eq!(heat_len(&gh, ActivityPeriod::Day), 1);
        assert_eq!(heat_len(&gh, ActivityPeriod::Week), 7);
        assert_eq!(heat_len(&gh, ActivityPeriod::Month), 30);
        assert_eq!(heat_len(&gh, ActivityPeriod::Year), HEATMAP_FLYOUT_DAYS);

        let (year_caption, year_total) = spread_texts(&gh, ActivityPeriod::Year);
        assert_eq!(
            year_caption,
            loc::t(loc::Key::DeveloperLastWeeksCount.arg("20"))
        );
        assert_eq!(
            year_total,
            loc::t(loc::Key::DeveloperContributionsTotal.arg("280")),
            "full window must show flyout_total, not 365-day year total"
        );
        let labels = button_labels(&gh);
        assert_eq!(labels[3], loc::t(loc::Key::DeveloperWeeksShort.arg("20")));
        assert_ne!(labels[3], loc::t(loc::Key::DeveloperYearShort));

        // Partial non-multiple-of-7 window labels exact days instead of rounding to weeks.
        let partial = Data::GitHubActivity {
            login: "octocat".to_owned(),
            today: 2,
            week: 10,
            month: 18,
            year: 400,
            streak: 3,
            dock_cells: [1; HEATMAP_DOCK_DAYS],
            flyout_cells: make_cells(10),
            flyout_total: 18,
            island_cells: make_cells(10),
            island_start_day: 20_000,
        };
        assert_eq!(heat_len(&partial, ActivityPeriod::Day), 1);
        assert_eq!(heat_len(&partial, ActivityPeriod::Week), 7);
        assert_eq!(heat_len(&partial, ActivityPeriod::Month), 10);
        assert_eq!(heat_len(&partial, ActivityPeriod::Year), 10);
        assert_eq!(
            spread_texts(&partial, ActivityPeriod::Year).0,
            loc::t(loc::Key::DeveloperDays.arg("10"))
        );
        assert_eq!(
            button_labels(&partial)[3],
            loc::t(loc::Key::DeveloperDays.arg("10"))
        );

        let empty = Data::GitHubActivity {
            login: "octocat".to_owned(),
            today: 0,
            week: 0,
            month: 0,
            year: 55,
            streak: 0,
            dock_cells: [0; HEATMAP_DOCK_DAYS],
            flyout_cells: Vec::new(),
            flyout_total: 99,
            island_cells: Vec::new(),
            island_start_day: 20_000,
        };
        for period in [
            ActivityPeriod::Day,
            ActivityPeriod::Week,
            ActivityPeriod::Month,
            ActivityPeriod::Year,
        ] {
            assert_eq!(heat_len(&empty, period), 0);
        }
        assert_eq!(
            spread_texts(&empty, ActivityPeriod::Year),
            (
                loc::t(loc::Key::DeveloperDays.arg("0")),
                loc::t(loc::Key::DeveloperContributionsTotal.arg("0")),
            )
        );
        assert_eq!(
            button_labels(&empty)[3],
            loc::t(loc::Key::DeveloperDays.arg("0"))
        );
    }
}
