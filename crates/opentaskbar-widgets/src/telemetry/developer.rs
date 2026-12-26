//! Read-only developer API clients. Provider payloads and credentials stay out of logs.
use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use serde_json::{Value, json};

use super::{parse_civil_date, winhttp_developer_json};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum DeveloperWidget {
    Resend,
    Linear,
    Supabase,
    GitHubNotifications,
    GitHubActivity,
    GitHubOverview,
    LeetCode,
}

impl DeveloperWidget {
    pub const ALL: [Self; 7] = [
        Self::Resend,
        Self::Linear,
        Self::Supabase,
        Self::GitHubNotifications,
        Self::GitHubActivity,
        Self::GitHubOverview,
        Self::LeetCode,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Resend => "dev_resend",
            Self::Linear => "dev_linear",
            Self::Supabase => "dev_supabase",
            Self::GitHubNotifications => "dev_github_notifications",
            Self::GitHubActivity => "dev_github_activity",
            Self::GitHubOverview => "dev_github_overview",
            Self::LeetCode => "dev_leetcode",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|widget| widget.id() == id)
    }

    pub const fn secret_key(self) -> Option<&'static str> {
        match self {
            Self::Resend => Some("dev_resend_api_key"),
            Self::Linear => Some("dev_linear_api_key"),
            Self::Supabase => Some("dev_supabase_token"),
            Self::GitHubNotifications | Self::GitHubActivity | Self::GitHubOverview => {
                Some("dev_github_token")
            }
            Self::LeetCode => None,
        }
    }

    pub const fn group(self) -> Self {
        match self {
            Self::GitHubActivity | Self::GitHubOverview => Self::GitHubNotifications,
            _ => self,
        }
    }

    pub fn valid_account(self, account: &str) -> bool {
        match self {
            Self::Supabase => {
                account.len() == 20 && account.bytes().all(|b| b.is_ascii_lowercase())
            }
            Self::LeetCode => {
                !account.is_empty()
                    && account.len() <= 64
                    && account
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            }
            _ => true,
        }
    }
}

pub fn valid_developer_secret(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 512
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

pub const HEATMAP_DOCK_DAYS: usize = 30;
pub const HEATMAP_FLYOUT_DAYS: usize = 140; // 7 rows x 20 cols
/// Days behind the expanded island card: 28 weeks fill its full inner width.
pub const HEATMAP_ISLAND_DAYS: usize = 196; // 7 rows x 28 cols

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeveloperData {
    Resend {
        sent: u64,
        delivered: u64,
        statuses: BTreeMap<String, u64>,
        /// Domains on the account when the key may list them.
        domains: Option<u64>,
    },
    Linear {
        name: String,
        assigned: u64,
        started: u64,
        /// Assigned issues at urgent or high priority (`priority` 1 or 2).
        high_priority: u64,
        issues: Vec<LinearIssue>,
    },
    Supabase {
        name: String,
        status: String,
        project_ref: String,
        requests: Option<u64>,
        region: Option<String>,
    },
    GitHubNotifications {
        login: String,
        open_prs: u64,
        open_issues: u64,
        prs: Vec<GitHubItem>,
        issues: Vec<GitHubItem>,
    },
    GitHubActivity {
        login: String,
        today: u64,
        week: u64,
        month: u64,
        year: u64,
        streak: u64,
        /// 30 recent days (oldest to newest), intensity level 0..=4 for the 3x10 dock grid.
        dock_cells: [u8; HEATMAP_DOCK_DAYS],
        /// 140 recent days (oldest to newest, 7 rows x 20 cols), intensity level 0..=4.
        flyout_cells: Vec<u8>,
        /// Contributions summed over the days shown in `flyout_cells`.
        flyout_total: u64,
        /// 196 recent days (oldest to newest, 7 rows x 28 cols) for the expanded island card.
        island_cells: Vec<u8>,
        /// Days since the Unix epoch of `island_cells[0]`.
        island_start_day: i64,
    },
    GitHubOverview {
        login: String,
        stars: u64,
        day_growth: u64,
        week_growth: u64,
        month_growth: u64,
        year_growth: u64,
        day_series: Vec<u64>,
        week_series: Vec<u64>,
        month_series: Vec<u64>,
        year_series: Vec<u64>,
        top_repos: Vec<StarredRepo>,
    },
    LeetCode {
        username: String,
        solved: u64,
        easy: u64,
        medium: u64,
        hard: u64,
        streak: u64,
        active: u64,
        ranking: Option<u64>,
        /// 30 recent days (oldest to newest), intensity level 0..=4 for the 3x10 dock grid.
        dock_cells: [u8; HEATMAP_DOCK_DAYS],
        /// 112 recent days (oldest to newest, 7 rows x 16 cols), intensity level 0..=4.
        flyout_cells: Vec<u8>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct LinearIssue {
    pub identifier: String,
    pub title: String,
    /// Linear priority: 0 none, 1 urgent, 2 high, 3 normal, 4 low.
    #[serde(default)]
    pub priority: Option<u8>,
    pub state: IssueState,
}

impl LinearIssue {
    /// True for urgent and high priority issues, the ones the flyout flags first.
    pub fn is_high_priority(&self) -> bool {
        self.priority
            .is_some_and(|priority| matches!(priority, 1 | 2))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct IssueState {
    pub name: String,
    #[serde(rename = "type")]
    kind: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitHubItem {
    pub number: u64,
    pub title: String,
    pub repo: String,
    pub url: String,
    pub updated_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StarredRepo {
    pub name: String,
    pub url: String,
    pub stars: u64,
    pub recent_growth: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeveloperError {
    Unconfigured,
    Unauthorized,
    Forbidden,
    NotFound,
    RateLimited(Duration),
    Unavailable,
    InvalidResponse,
}

type Result<T> = std::result::Result<T, DeveloperError>;
use DeveloperError as Error;

const DETAILS_LIMIT: usize = 7;
const TOP_REPOS_LIMIT: usize = 6;
const MAX_PAGES: usize = 100;
const SECONDS_PER_DAY: i64 = 86_400;
const GITHUB: &str = "api.github.com";
const LINEAR: &str = "api.linear.app";
const SUPABASE: &str = "api.supabase.com";

const LINEAR_QUERY: &str = r#"query($after: String) {
  viewer { name assignedIssues(first: 50, after: $after,
    filter: { state: { type: { nin: ["completed", "canceled"] } } }) {
    nodes { identifier title state { name type } priority }
    pageInfo { hasNextPage endCursor }
  } }
}"#;

const ACTIVITY_TOTAL_QUERY: &str = r"query($from: DateTime!, $to: DateTime!) {
  viewer {
    contributionsCollection(from: $from, to: $to) {
      contributionCalendar { totalContributions }
    }
  }
}";

const GITHUB_PR_ISSUES_QUERY: &str = r"query($owner: String!, $name: String!) {
  viewer { login }
  repository(owner: $owner, name: $name) {
    pullRequests(states: OPEN, first: 8, orderBy: { field: UPDATED_AT, direction: DESC }) {
      totalCount
      nodes {
        number
        title
        url
        updatedAt
        repository { nameWithOwner }
      }
    }
    issues(states: OPEN, first: 8, orderBy: { field: UPDATED_AT, direction: DESC }) {
      totalCount
      nodes {
        number
        title
        url
        updatedAt
        repository { nameWithOwner }
      }
    }
  }
}";

const ACTIVITY_QUERY: &str = r"query($from: DateTime!, $to: DateTime!) {
  viewer {
    login
    contributionsCollection(from: $from, to: $to) {
      contributionCalendar {
        totalContributions
        weeks { contributionDays { date contributionCount contributionLevel } }
      }
    }
  }
}";

/// Contribution window fetched per refresh: the 196-day heatmap plus a
/// streak buffer. `totalContributions` still covers the requested range
/// only, so the year total comes from `ACTIVITY_TOTAL_QUERY` instead of
/// asking GitHub to build a full year of calendar data every refresh
/// (that full-year collection is what took ~20 s per poll).
const ACTIVITY_WINDOW_DAYS: i64 = HEATMAP_ISLAND_DAYS as i64 + 62;

/// Owned (owner, repo) pair for the repo-scoped queries, from the
/// normalized `owner/repo` setting. `None` when unconfigured/invalid.
fn repository_parts(repository: &str) -> Option<(String, String)> {
    let normalized = opentaskbar_core::settings::normalized_github_repository(repository)?;
    let (owner, repo) = normalized.split_once('/')?;
    Some((owner.to_owned(), repo.to_owned()))
}

const STARS_REPO_QUERY: &str = r"query($owner: String!, $name: String!) {
  viewer { login }
  repository(owner: $owner, name: $name) {
    nameWithOwner
    url
    stargazerCount
    stargazers(last: 100) {
      edges { starredAt }
    }
  }
}";

const LEETCODE_QUERY: &str = "query userProfile($username: String!) {
  matchedUser(username: $username) {
    username
    profile { ranking }
    submitStatsGlobal { acSubmissionNum { difficulty count } }
    userCalendar { streak totalActiveDays submissionCalendar }
  }
}";

fn checked_reply(reply: Option<(u32, String, Option<u32>)>) -> Result<Value> {
    let (status, body, retry_after) = reply.ok_or(Error::Unavailable)?;
    match status {
        200..=299 => serde_json::from_str(&body).map_err(|_| Error::InvalidResponse),
        401 => Err(Error::Unauthorized),
        403 if retry_after.is_none() => Err(Error::Forbidden),
        404 => Err(Error::NotFound),
        // Clamp the server-provided delay: an absurd `Retry-After` (faulty
        // proxy, hostile mirror) must never park the widget for years.
        403 | 429 => Err(Error::RateLimited(Duration::from_secs(u64::from(
            retry_after.unwrap_or(300).min(3600),
        )))),
        _ => Err(Error::Unavailable),
    }
}

fn graphql_data(value: Value) -> Result<Value> {
    if let Some(errors) = value.get("errors").and_then(Value::as_array)
        && !errors.is_empty()
    {
        let code = errors[0]["extensions"]["code"]
            .as_str()
            .or_else(|| errors[0]["type"].as_str());
        return Err(match code {
            Some("RATELIMITED" | "RATE_LIMITED" | "RATE_LIMIT_EXCEEDED") => {
                Error::RateLimited(Duration::from_mins(5))
            }
            Some("FORBIDDEN") => Error::Forbidden,
            Some("UNAUTHENTICATED") => Error::Unauthorized,
            _ => Error::InvalidResponse,
        });
    }
    value
        .get("data")
        .filter(|data| data.is_object())
        .cloned()
        .ok_or(Error::InvalidResponse)
}

struct Client<'a> {
    active: &'a dyn Fn() -> bool,
    authorization: &'a str,
}

impl Client<'_> {
    fn request(&self, host: &str, path: &str, body: Option<&str>) -> Result<Value> {
        if !(self.active)() {
            return Err(Error::Unavailable);
        }
        let mut headers = vec![("User-Agent", "OpenTaskbar")];
        if !self.authorization.is_empty() {
            headers.push(("Authorization", self.authorization));
        }
        if host == GITHUB {
            headers.push(("Accept", "application/vnd.github+json"));
        }
        if body.is_some() {
            headers.push(("Content-Type", "application/json"));
        }
        checked_reply(winhttp_developer_json(host, path, &headers, body))
    }

    fn graphql(&self, host: &str, query: &str, variables: Value) -> Result<Value> {
        let payload = json!({ "query": query, "variables": variables });
        let value = self.request(host, "/graphql", Some(&payload.to_string()))?;
        graphql_data(value)
    }
}

fn parse<T: serde::de::DeserializeOwned>(value: &Value) -> Result<T> {
    T::deserialize(value).map_err(|_| Error::InvalidResponse)
}

fn parse_day(date: &str) -> Option<i64> {
    let (year, month, day) = parse_civil_date(date)?;
    Some(opentaskbar_core::days_from_civil(
        year,
        month as i64,
        day as i64,
    ))
}

/// `YYYY-MM-DDT00:00:00Z` for the contributions window edges.
fn rfc3339_day(day_number: i64) -> String {
    let (year, month, day) = opentaskbar_core::civil_from_days(day_number);
    format!("{year:04}-{month:02}-{day:02}T00:00:00Z")
}

fn parse_utc_timestamp(timestamp: &str) -> Option<i64> {
    let (date, time) = timestamp.split_once(['T', ' '])?;
    let (hours, remainder) = time.split_once(':')?;
    let (minutes, seconds) = remainder.split_once(':')?;
    // UTC ("+00", "+00:00" or "Z"), optionally with fractional seconds.
    let seconds = seconds
        .strip_suffix('Z')
        .or_else(|| seconds.strip_suffix("+00:00"))
        .or_else(|| seconds.strip_suffix("+00"))?;
    let hours: i64 = hours.parse().ok()?;
    let minutes: i64 = minutes.parse().ok()?;
    let seconds: i64 = seconds.split('.').next()?.parse().ok()?;
    if !(0..24).contains(&hours) || !(0..60).contains(&minutes) || !(0..60).contains(&seconds) {
        return None;
    }
    Some(parse_day(date)? * SECONDS_PER_DAY + hours * 3600 + minutes * 60 + seconds)
}

/// Maps daily activity counts into GitHub/LeetCode 5-step heatmap levels (`0..=4`).
pub fn quantize_heatmap_levels(counts: &[u64]) -> Vec<u8> {
    let max = counts.iter().copied().max().unwrap_or(0);
    if max == 0 {
        return vec![0; counts.len()];
    }
    let scale = max.max(4);
    counts
        .iter()
        .map(|&count| {
            if count == 0 {
                0
            } else {
                let ratio = (count as f64 / scale as f64).clamp(0.0, 1.0);
                if ratio <= 0.25 {
                    1
                } else if ratio <= 0.50 {
                    2
                } else if ratio <= 0.75 {
                    3
                } else {
                    4
                }
            }
        })
        .collect()
}

fn parse_contribution_level(level: Option<&str>) -> Option<u8> {
    match level? {
        "NONE" => Some(0),
        "FIRST_QUARTILE" => Some(1),
        "SECOND_QUARTILE" => Some(2),
        "THIRD_QUARTILE" => Some(3),
        "FOURTH_QUARTILE" => Some(4),
        _ => None,
    }
}

fn slice_dock_cells(flyout_cells: &[u8]) -> [u8; HEATMAP_DOCK_DAYS] {
    let mut dock = [0u8; HEATMAP_DOCK_DAYS];
    let take = flyout_cells.len().min(HEATMAP_DOCK_DAYS);
    let src_start = flyout_cells.len().saturating_sub(take);
    let dst_start = HEATMAP_DOCK_DAYS - take;
    dock[dst_start..].copy_from_slice(&flyout_cells[src_start..]);
    dock
}

#[derive(Deserialize)]
struct Email {
    id: String,
    created_at: String,
    last_event: String,
}

#[derive(Deserialize)]
struct EmailPage {
    data: Vec<Email>,
    has_more: bool,
}

#[derive(Default)]
struct EmailMetrics {
    sent: u64,
    delivered: u64,
    statuses: BTreeMap<String, u64>,
}

/// Client-side Resend delivery metrics bucketed for a single lookback window (1d / 7d / 30d).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResendWindowMetrics {
    pub sent: u64,
    pub delivered: u64,
    pub statuses: BTreeMap<String, u64>,
}

/// Multi-window Resend rollup produced from a single 30-day cursor fetch.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResendWindows {
    pub day_1: ResendWindowMetrics,
    pub day_7: ResendWindowMetrics,
    pub day_30: ResendWindowMetrics,
    /// True when the page cap was hit before reaching 30 days ago.
    pub truncated: bool,
}

impl EmailMetrics {
    fn add_page(&mut self, page: &EmailPage, now: i64) -> Result<bool> {
        let cutoff = now - 7 * SECONDS_PER_DAY;
        let mut reached_cutoff = false;
        for email in &page.data {
            let timestamp = parse_utc_timestamp(&email.created_at).ok_or(Error::InvalidResponse)?;
            if timestamp < cutoff {
                reached_cutoff = true;
            } else if timestamp <= now
                && !matches!(
                    email.last_event.as_str(),
                    "scheduled" | "canceled" | "failed"
                )
            {
                self.sent += 1;
                self.delivered += u64::from(matches!(
                    email.last_event.as_str(),
                    "delivered" | "opened" | "clicked" | "complained"
                ));
                *self.statuses.entry(email.last_event.clone()).or_default() += 1;
            }
        }
        Ok(reached_cutoff)
    }
}

/// Buckets pre-fetched Resend email pages into exact 1d, 7d, and 30d windows without extra
/// network calls. Marks `truncated = true` when the caller stopped before hitting the 30d cutoff.
#[cfg(test)]
fn bucket_resend_pages(
    pages: &[EmailPage],
    now: i64,
    has_more_at_end: bool,
) -> Result<ResendWindows> {
    let mut windows = ResendWindows::default();
    let mut reached_30d = false;
    let c1 = now - SECONDS_PER_DAY;
    let c7 = now - 7 * SECONDS_PER_DAY;
    let c30 = now - 30 * SECONDS_PER_DAY;
    for page in pages {
        for email in &page.data {
            let ts = parse_utc_timestamp(&email.created_at).ok_or(Error::InvalidResponse)?;
            if ts < c30 {
                reached_30d = true;
                continue;
            }
            if ts > now
                || matches!(
                    email.last_event.as_str(),
                    "scheduled" | "canceled" | "failed"
                )
            {
                continue;
            }
            let is_del = u64::from(matches!(
                email.last_event.as_str(),
                "delivered" | "opened" | "clicked" | "complained"
            ));
            for (cutoff, bucket) in [
                (c1, &mut windows.day_1),
                (c7, &mut windows.day_7),
                (c30, &mut windows.day_30),
            ] {
                if ts >= cutoff {
                    bucket.sent += 1;
                    bucket.delivered += is_del;
                    *bucket.statuses.entry(email.last_event.clone()).or_default() += 1;
                }
            }
        }
    }
    windows.truncated = has_more_at_end && !reached_30d;
    Ok(windows)
}

fn fetch_resend(client: &Client<'_>, now: i64) -> Result<DeveloperData> {
    // Listing domains is a one-off, best-effort call: restricted keys skip it silently
    // instead of failing the whole email sweep.
    let domains = optional_domains(client.request("api.resend.com", "/domains?limit=20", None));
    let mut metrics = EmailMetrics::default();
    let mut path = "/emails?limit=100".to_owned();
    for _ in 0..MAX_PAGES {
        let page: EmailPage = parse(&client.request("api.resend.com", &path, None)?)?;
        if metrics.add_page(&page, now)? || !page.has_more {
            return Ok(DeveloperData::Resend {
                sent: metrics.sent,
                delivered: metrics.delivered,
                statuses: metrics.statuses,
                domains,
            });
        }
        let id = &page.data.last().ok_or(Error::InvalidResponse)?.id;
        if !valid_developer_secret(id) {
            return Err(Error::InvalidResponse);
        }
        path = format!("/emails?limit=100&after={id}");
        // Resend's default quota is two requests per second per team.
        std::thread::sleep(Duration::from_millis(550));
    }
    Err(Error::Unavailable)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PageInfo {
    has_next_page: bool,
    end_cursor: Option<String>,
}

impl PageInfo {
    fn next(self) -> Result<Option<String>> {
        if self.has_next_page {
            self.end_cursor
                .filter(|cursor| !cursor.is_empty())
                .map(Some)
                .ok_or(Error::InvalidResponse)
        } else {
            Ok(None)
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Connection<T> {
    nodes: Vec<T>,
    page_info: PageInfo,
}

fn add_linear_page(
    page: Connection<LinearIssue>,
    assigned: &mut u64,
    started: &mut u64,
    high_priority: &mut u64,
    issues: &mut Vec<LinearIssue>,
) -> Result<Option<String>> {
    *assigned += page.nodes.len() as u64;
    *started += page
        .nodes
        .iter()
        .filter(|issue| issue.state.kind == "started")
        .count() as u64;
    *high_priority += page
        .nodes
        .iter()
        .filter(|issue| issue.is_high_priority())
        .count() as u64;
    issues.extend(
        page.nodes
            .into_iter()
            .take(DETAILS_LIMIT.saturating_sub(issues.len())),
    );
    page.page_info.next()
}

fn fetch_linear(client: &Client<'_>) -> Result<DeveloperData> {
    let (mut assigned, mut started, mut high_priority, mut issues) = (0, 0, 0, Vec::new());
    let mut after = None;
    for _ in 0..MAX_PAGES {
        let data = client.graphql(LINEAR, LINEAR_QUERY, json!({ "after": after }))?;
        let viewer = &data["viewer"];
        after = add_linear_page(
            parse(&viewer["assignedIssues"])?,
            &mut assigned,
            &mut started,
            &mut high_priority,
            &mut issues,
        )?;
        if after.is_none() {
            return Ok(DeveloperData::Linear {
                name: parse(&viewer["name"])?,
                assigned,
                started,
                high_priority,
                issues,
            });
        }
    }
    Err(Error::Unavailable)
}

/// Parsed per-service totals and timestamped buckets from Supabase `usage.api-counts`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SupabaseApiBreakdown {
    pub auth: u64,
    pub realtime: u64,
    pub rest: u64,
    pub storage: u64,
    pub buckets: Vec<(String, u64)>,
}

impl SupabaseApiBreakdown {
    #[must_use]
    pub fn total(&self) -> u64 {
        self.auth
            .saturating_add(self.realtime)
            .saturating_add(self.rest)
            .saturating_add(self.storage)
    }
}

pub(crate) fn parse_supabase_api_breakdown(response: &Value) -> Result<SupabaseApiBreakdown> {
    let rows = response["result"]
        .as_array()
        .ok_or(Error::InvalidResponse)?;
    let mut out = SupabaseApiBreakdown::default();
    for row in rows {
        let auth: u64 = parse(&row["total_auth_requests"])?;
        let realtime: u64 = parse(&row["total_realtime_requests"])?;
        let rest: u64 = parse(&row["total_rest_requests"])?;
        let storage: u64 = parse(&row["total_storage_requests"])?;
        let row_total = auth
            .checked_add(realtime)
            .and_then(|s| s.checked_add(rest))
            .and_then(|s| s.checked_add(storage))
            .ok_or(Error::InvalidResponse)?;
        out.auth = out.auth.checked_add(auth).ok_or(Error::InvalidResponse)?;
        out.realtime = out
            .realtime
            .checked_add(realtime)
            .ok_or(Error::InvalidResponse)?;
        out.rest = out.rest.checked_add(rest).ok_or(Error::InvalidResponse)?;
        out.storage = out
            .storage
            .checked_add(storage)
            .ok_or(Error::InvalidResponse)?;
        if let Some(ts) = row.get("timestamp").and_then(Value::as_str) {
            out.buckets.push((ts.to_owned(), row_total));
        }
    }
    Ok(out)
}

fn supabase_requests(response: &Value) -> Result<u64> {
    Ok(parse_supabase_api_breakdown(response)?.total())
}

fn supabase_project(
    project: &Value,
    project_ref: &str,
    requests: Option<u64>,
) -> Result<DeveloperData> {
    Ok(DeveloperData::Supabase {
        name: parse(&project["name"])?,
        status: parse(&project["status"])?,
        project_ref: project_ref.to_owned(),
        requests,
        region: project["region"]
            .as_str()
            .map(str::trim)
            .filter(|region| !region.is_empty())
            .map(str::to_owned),
    })
}

/// Number of domains on the Resend account, when the API key may list them.
fn optional_domains(response: Result<Value>) -> Option<u64> {
    response
        .ok()
        .and_then(|value| value["data"].as_array().map(|rows| rows.len() as u64))
}

fn optional_analytics(response: Result<Value>) -> Result<Option<u64>> {
    match response {
        Ok(value) => supabase_requests(&value).map(Some),
        Err(Error::Forbidden | Error::NotFound) => Ok(None),
        Err(error) => Err(error),
    }
}

fn fetch_supabase(client: &Client<'_>, project_ref: &str) -> Result<DeveloperData> {
    let path = format!("/v1/projects/{project_ref}");
    let project = client.request(SUPABASE, &path, None)?;
    let requests = optional_analytics(client.request(
        SUPABASE,
        &format!("{path}/analytics/endpoints/usage.api-counts?interval=1day"),
        None,
    ))?;
    supabase_project(&project, project_ref, requests)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawGitHubRepoRef {
    name_with_owner: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawGitHubNode {
    number: u64,
    title: String,
    url: String,
    #[serde(default)]
    updated_at: String,
    repository: RawGitHubRepoRef,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawGitHubItemConnection {
    total_count: u64,
    nodes: Vec<Option<RawGitHubNode>>,
}

fn parse_github_items(conn: &Value) -> Result<(u64, Vec<GitHubItem>)> {
    let parsed: RawGitHubItemConnection = parse(conn)?;
    let items = parsed
        .nodes
        .into_iter()
        .flatten()
        .take(8)
        .map(|node| GitHubItem {
            number: node.number,
            title: node.title,
            repo: node.repository.name_with_owner,
            url: node.url,
            updated_at: node.updated_at,
        })
        .collect();
    Ok((parsed.total_count, items))
}

fn github_pr_issues(data: &Value) -> Result<DeveloperData> {
    let viewer = &data["viewer"];
    let login: String = parse(&viewer["login"])?;
    let repository = &data["repository"];
    if repository.is_null() {
        return Err(Error::NotFound);
    }
    let (open_prs, prs) = parse_github_items(&repository["pullRequests"])?;
    let (open_issues, issues) = parse_github_items(&repository["issues"])?;
    Ok(DeveloperData::GitHubNotifications {
        login,
        open_prs,
        open_issues,
        prs,
        issues,
    })
}

fn activity(data: &Value, current_day: i64) -> Result<DeveloperData> {
    let viewer = &data["viewer"];
    let calendar = viewer
        .pointer("/contributionsCollection/contributionCalendar")
        .ok_or(Error::InvalidResponse)?;
    let weeks = calendar["weeks"].as_array().ok_or(Error::InvalidResponse)?;
    let mut days: BTreeMap<i64, (u64, Option<u8>)> = BTreeMap::new();
    for week in weeks {
        for day in week["contributionDays"]
            .as_array()
            .ok_or(Error::InvalidResponse)?
        {
            let date: String = parse(&day["date"])?;
            let number = parse_day(&date).ok_or(Error::InvalidResponse)?;
            if number <= current_day {
                let count: u64 = parse(&day["contributionCount"])?;
                let level = parse_contribution_level(day["contributionLevel"].as_str());
                days.insert(number, (count, level));
            }
        }
    }
    let today = days.get(&current_day).map_or(0, |(count, _)| *count);
    let sum_last = |span: i64| -> u64 {
        days.range((current_day - (span - 1))..=current_day)
            .map(|(_, (count, _))| *count)
            .sum()
    };
    let week = sum_last(7);
    let month = sum_last(30);
    let year = calendar
        .get("totalContributions")
        .and_then(Value::as_u64)
        .unwrap_or_else(|| sum_last(365));
    // A day with no contributions yet leaves yesterday's streak intact.
    let streak_start = current_day - i64::from(today == 0);
    let streak = (0..days.len())
        .take_while(|offset| {
            days.get(&(streak_start - *offset as i64))
                .is_some_and(|(count, _)| *count > 0)
        })
        .count() as u64;

    let island_start_day = current_day - (HEATMAP_ISLAND_DAYS as i64 - 1);
    let mut raw_counts = Vec::with_capacity(HEATMAP_ISLAND_DAYS);
    let mut explicit_levels = Vec::with_capacity(HEATMAP_ISLAND_DAYS);
    let mut any_explicit = false;
    for offset in 0..HEATMAP_ISLAND_DAYS as i64 {
        let day_num = island_start_day + offset;
        let (count, level) = days.get(&day_num).copied().unwrap_or((0, None));
        raw_counts.push(count);
        if level.is_some() {
            any_explicit = true;
        }
        explicit_levels.push(level);
    }
    let quantized = quantize_heatmap_levels(&raw_counts);
    let island_cells: Vec<u8> = if any_explicit {
        explicit_levels
            .into_iter()
            .zip(quantized)
            .map(|(explicit, fallback)| explicit.unwrap_or(fallback))
            .collect()
    } else {
        quantized
    };
    let flyout_cells = island_cells[HEATMAP_ISLAND_DAYS - HEATMAP_FLYOUT_DAYS..].to_vec();
    let dock_cells = slice_dock_cells(&flyout_cells);

    Ok(DeveloperData::GitHubActivity {
        login: parse(&viewer["login"])?,
        today,
        week,
        month,
        year,
        streak,
        dock_cells,
        flyout_cells,
        flyout_total: sum_last(HEATMAP_FLYOUT_DAYS as i64),
        island_cells,
        island_start_day,
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StarEdge {
    starred_at: String,
}

#[derive(Deserialize)]
struct StargazerEdges {
    edges: Vec<StarEdge>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StarredRepoNode {
    name_with_owner: String,
    url: String,
    stargazer_count: u64,
    #[serde(default)]
    stargazers: Option<StargazerEdges>,
}

fn cumulative_growth_series(
    timestamps: &[i64],
    now: i64,
    window_secs: i64,
    buckets: usize,
) -> (u64, Vec<u64>) {
    let start = now - window_secs;
    let mut per_bucket = vec![0u64; buckets];
    let mut total = 0u64;
    for &ts in timestamps {
        if ts > start && ts <= now {
            total += 1;
            let elapsed = (ts - start - 1).max(0);
            let idx =
                ((elapsed * buckets as i64) / window_secs).clamp(0, buckets as i64 - 1) as usize;
            per_bucket[idx] += 1;
        }
    }
    let mut running = 0u64;
    let series = per_bucket
        .into_iter()
        .map(|delta| {
            running += delta;
            running
        })
        .collect();
    (total, series)
}

#[derive(Default)]
struct StarsAccumulator {
    login: String,
    stars: u64,
    timestamps: Vec<i64>,
    repos: Vec<StarredRepo>,
}

impl StarsAccumulator {
    /// Folds the single selected repository into the accumulator: its total
    /// star count plus the recent starred-at edges for the growth series.
    fn add_repo(&mut self, data: &Value, now: i64) -> Result<()> {
        let viewer = &data["viewer"];
        self.login = parse(&viewer["login"])?;
        let node: Option<StarredRepoNode> = parse(&data["repository"])?;
        let Some(node) = node else {
            return Err(Error::NotFound);
        };
        let month_cutoff = now - 30 * SECONDS_PER_DAY;
        self.stars = node.stargazer_count;
        let mut recent_growth = 0u64;
        if let Some(stargazers) = node.stargazers {
            for edge in stargazers.edges {
                if let Some(ts) = parse_utc_timestamp(&edge.starred_at)
                    && ts <= now
                {
                    self.timestamps.push(ts);
                    if ts > month_cutoff {
                        recent_growth += 1;
                    }
                }
            }
        }
        self.repos = vec![StarredRepo {
            name: node.name_with_owner,
            url: node.url,
            stars: node.stargazer_count,
            recent_growth,
        }];
        Ok(())
    }

    fn finish(mut self, now: i64) -> DeveloperData {
        let (day_growth, day_series) =
            cumulative_growth_series(&self.timestamps, now, SECONDS_PER_DAY, 12);
        let (week_growth, week_series) =
            cumulative_growth_series(&self.timestamps, now, 7 * SECONDS_PER_DAY, 7);
        let (month_growth, month_series) =
            cumulative_growth_series(&self.timestamps, now, 30 * SECONDS_PER_DAY, 15);
        let (year_growth, year_series) =
            cumulative_growth_series(&self.timestamps, now, 365 * SECONDS_PER_DAY, 12);
        self.repos.sort_by(|a, b| {
            b.recent_growth
                .cmp(&a.recent_growth)
                .then_with(|| b.stars.cmp(&a.stars))
                .then_with(|| a.name.cmp(&b.name))
        });
        self.repos.truncate(TOP_REPOS_LIMIT);
        DeveloperData::GitHubOverview {
            login: self.login,
            stars: self.stars,
            day_growth,
            week_growth,
            month_growth,
            year_growth,
            day_series,
            week_series,
            month_series,
            year_series,
            top_repos: self.repos,
        }
    }
}

fn fetch_github_stars(
    client: &Client<'_>,
    repositories: &[String],
    now: i64,
) -> Result<DeveloperData> {
    if repositories.is_empty() {
        return Err(Error::Unconfigured);
    }
    let mut acc = StarsAccumulator::default();
    for repository in repositories {
        let (owner, name) = repository_parts(repository).ok_or(Error::NotFound)?;
        let data = client.graphql(
            GITHUB,
            STARS_REPO_QUERY,
            json!({ "owner": owner, "name": name }),
        )?;
        acc.add_repo(&data, now)?;
    }
    Ok(acc.finish(now))
}

fn fetch_github_pr_issues(client: &Client<'_>, repositories: &[String]) -> Result<DeveloperData> {
    if repositories.is_empty() {
        return Err(Error::Unconfigured);
    }
    let mut login = None;
    let mut open_prs = 0_u64;
    let mut open_issues = 0_u64;
    let mut prs = Vec::new();
    let mut issues = Vec::new();
    for repository in repositories {
        let (owner, name) = repository_parts(repository).ok_or(Error::NotFound)?;
        let data = client.graphql(
            GITHUB,
            GITHUB_PR_ISSUES_QUERY,
            json!({ "owner": owner, "name": name }),
        )?;
        let DeveloperData::GitHubNotifications {
            login: current_login,
            open_prs: current_open_prs,
            open_issues: current_open_issues,
            prs: current_prs,
            issues: current_issues,
        } = github_pr_issues(&data)?
        else {
            return Err(Error::InvalidResponse);
        };
        login.get_or_insert(current_login);
        open_prs = open_prs.saturating_add(current_open_prs);
        open_issues = open_issues.saturating_add(current_open_issues);
        prs.extend(current_prs);
        issues.extend(current_issues);
    }
    prs.sort_by(|left, right| right.updated_at.cmp(&left.updated_at));
    issues.sort_by(|left, right| right.updated_at.cmp(&left.updated_at));
    prs.truncate(8);
    issues.truncate(8);
    Ok(DeveloperData::GitHubNotifications {
        login: login.ok_or(Error::Unconfigured)?,
        open_prs,
        open_issues,
        prs,
        issues,
    })
}

fn parse_submission_calendar(value: &Value) -> BTreeMap<i64, u64> {
    let mut by_day: BTreeMap<i64, u64> = BTreeMap::new();
    let owned_map;
    let map = match value {
        Value::String(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return by_day;
            }
            let Ok(Value::Object(parsed)) = serde_json::from_str::<Value>(trimmed) else {
                return by_day;
            };
            owned_map = parsed;
            &owned_map
        }
        Value::Object(map) => map,
        _ => return by_day,
    };
    for (ts_str, count_val) in map {
        if let (Ok(ts), Some(count)) = (ts_str.parse::<i64>(), count_val.as_u64()) {
            let day = ts.div_euclid(SECONDS_PER_DAY);
            *by_day.entry(day).or_default() += count;
        }
    }
    by_day
}

fn leetcode(data: &Value, current_day: i64) -> Result<DeveloperData> {
    let profile = data.get("matchedUser").ok_or(Error::InvalidResponse)?;
    if profile.is_null() {
        return Err(Error::NotFound);
    }
    let counts = profile
        .pointer("/submitStatsGlobal/acSubmissionNum")
        .and_then(Value::as_array)
        .ok_or(Error::InvalidResponse)?;
    let get_count = |difficulty: &str| {
        counts
            .iter()
            .find(|item| item["difficulty"].as_str() == Some(difficulty))
            .map_or(Ok(0), |item| parse(&item["count"]))
    };
    let calendar = &profile["userCalendar"];
    let ranking = profile
        .pointer("/profile/ranking")
        .and_then(Value::as_u64)
        .filter(|&rank| rank > 0);
    let submissions = parse_submission_calendar(&calendar["submissionCalendar"]);
    let window_start = current_day - (HEATMAP_FLYOUT_DAYS as i64 - 1);
    let daily_counts: Vec<u64> = (0..HEATMAP_FLYOUT_DAYS as i64)
        .map(|offset| {
            submissions
                .get(&(window_start + offset))
                .copied()
                .unwrap_or(0)
        })
        .collect();
    let flyout_cells = quantize_heatmap_levels(&daily_counts);
    let dock_cells = slice_dock_cells(&flyout_cells);

    Ok(DeveloperData::LeetCode {
        username: parse(&profile["username"])?,
        solved: get_count("All")?,
        easy: get_count("Easy")?,
        medium: get_count("Medium")?,
        hard: get_count("Hard")?,
        streak: parse(&calendar["streak"])?,
        active: parse(&calendar["totalActiveDays"])?,
        ranking,
        dock_cells,
        flyout_cells,
    })
}

/// Where a provider group's credential came from, for the Settings status line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeveloperAuthSource {
    /// A user-saved DPAPI secret (personal access token or API key).
    SavedSecret,
    /// Auto-detected GitHub CLI login (`gh auth token`).
    GitHubCli,
}

/// A resolved developer credential. Never formatted: the token must not reach a log.
#[derive(Clone, PartialEq, Eq)]
pub struct DeveloperCredential {
    token: String,
    source: DeveloperAuthSource,
}

impl DeveloperCredential {
    pub fn token(&self) -> &str {
        &self.token
    }

    pub const fn source(&self) -> DeveloperAuthSource {
        self.source
    }

    pub const fn via_github_cli(&self) -> bool {
        matches!(self.source, DeveloperAuthSource::GitHubCli)
    }
}

/// A `gh auth token` probe is cached this long so UI ticks and polls never spawn `gh` in a
/// loop: at most one short-lived child process per window, independent of repaint rate.
const GH_CLI_TTL: Duration = Duration::from_mins(5);

struct GhCliProbe {
    at: Instant,
    token: Option<String>,
}

fn gh_cli_probe() -> &'static Mutex<Option<GhCliProbe>> {
    static PROBE: OnceLock<Mutex<Option<GhCliProbe>>> = OnceLock::new();
    PROBE.get_or_init(|| Mutex::new(None))
}

/// Last `gh auth token` result while it is still inside [`GH_CLI_TTL`]. Never spawns a
/// process, so Settings may call it from a render pass.
pub fn github_cli_token_cached() -> Option<String> {
    let probe = gh_cli_probe().lock().ok()?;
    probe
        .as_ref()
        .filter(|probe| probe.at.elapsed() < GH_CLI_TTL)
        .and_then(|probe| probe.token.clone())
}

/// Fresh GitHub CLI token, or `None` when no CLI login is available.
/// Identical in every channel (feature parity): the probe resolves `gh` to
/// an absolute PATH executable, is timeout-bounded, and its result is cached
/// for [`GH_CLI_TTL`] so the CLI is spawned at most once per TTL window.
fn github_cli_token() -> Option<String> {
    if let Some(cached) = github_cli_token_cached() {
        return Some(cached);
    }
    let token = super::ai::gh_cli_token();
    if let Ok(mut probe) = gh_cli_probe().lock() {
        *probe = Some(GhCliProbe {
            at: Instant::now(),
            token: token.clone(),
        });
    }
    token
}

/// Last-modified time of any saved GitHub token secret file (`dev_github_token` or
/// the legacy repository activity token), without spawning the GitHub CLI.
#[must_use]
pub fn github_saved_secret_stamp() -> Option<SystemTime> {
    let primary = DeveloperWidget::GitHubActivity
        .secret_key()
        .and_then(super::secret_file_path)
        .and_then(|path| std::fs::metadata(path).ok())
        .and_then(|metadata| metadata.modified().ok());
    primary.or_else(|| {
        super::secret_file_path(super::LEGACY_GITHUB_ACTIVITY_TOKEN_SECRET)
            .and_then(|path| std::fs::metadata(path).ok())
            .and_then(|metadata| metadata.modified().ok())
    })
}

/// True when a recent `gh auth token` probe inside [`GH_CLI_TTL`] already confirmed no CLI
/// login is available, so the UI thread can skip spawning a background refresh until TTL expiry.
#[must_use]
pub fn github_cli_probe_is_fresh_miss() -> bool {
    gh_cli_probe().lock().is_ok_and(|probe| {
        probe
            .as_ref()
            .is_some_and(|p| p.at.elapsed() < GH_CLI_TTL && p.token.is_none())
    })
}

/// Credential for one provider group: a saved secret always wins, then the GitHub CLI
/// fallback for the three GitHub widgets. `None` means the group needs configuration.
pub fn resolve_developer_credential(widget: DeveloperWidget) -> Option<DeveloperCredential> {
    // LeetCode needs no credential; every other group has a secret key.
    widget.secret_key()?;
    let github = widget.group() == DeveloperWidget::GitHubNotifications;
    let saved = widget
        .secret_key()
        .and_then(super::read_dpapi_secret)
        .or_else(|| {
            github
                .then(|| super::read_dpapi_secret(super::LEGACY_GITHUB_ACTIVITY_TOKEN_SECRET))
                .flatten()
        });
    pick_developer_credential(saved, || github.then(github_cli_token).flatten())
}

/// Applies the precedence rule: a valid saved secret wins, then the CLI fallback.
fn pick_developer_credential(
    saved: Option<String>,
    cli: impl FnOnce() -> Option<String>,
) -> Option<DeveloperCredential> {
    if let Some(token) = saved.filter(|token| valid_developer_secret(token)) {
        return Some(DeveloperCredential {
            token,
            source: DeveloperAuthSource::SavedSecret,
        });
    }
    cli()
        .filter(|token| valid_developer_secret(token))
        .map(|token| DeveloperCredential {
            token,
            source: DeveloperAuthSource::GitHubCli,
        })
}

/// Fetches one provider group, respecting a provider-wide cooldown after any rate-limited
/// response. The caller can cancel between HTTPS requests.
pub fn fetch_developer_group(
    widgets: &[DeveloperWidget],
    account: &str,
    repositories: &[String],
    active: &dyn Fn() -> bool,
) -> Vec<(DeveloperWidget, Result<DeveloperData>)> {
    use DeveloperWidget as Widget;
    let Some(&first) = widgets.first() else {
        return Vec::new();
    };
    let credential = resolve_developer_credential(first);
    if !first.valid_account(account) || (first.secret_key().is_some() && credential.is_none()) {
        return widgets
            .iter()
            .map(|&widget| (widget, Err(Error::Unconfigured)))
            .collect();
    }
    let token = credential
        .as_ref()
        .map_or("", |credential| credential.token());
    let authorization = match first {
        Widget::LeetCode => String::new(),
        Widget::Linear => token.to_owned(),
        _ => format!("Bearer {token}"),
    };
    let client = Client {
        active,
        authorization: &authorization,
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let current_day = now.div_euclid(SECONDS_PER_DAY);

    let mut cooldown: Option<Duration> = None;
    let mut results = Vec::with_capacity(widgets.len());
    for &widget in widgets {
        let result = if let Some(delay) = cooldown {
            Err(Error::RateLimited(delay))
        } else {
            match widget {
                Widget::Resend => fetch_resend(&client, now),
                Widget::Linear => fetch_linear(&client),
                Widget::Supabase => fetch_supabase(&client, account),
                Widget::GitHubNotifications => fetch_github_pr_issues(&client, repositories),
                Widget::GitHubActivity => match client.graphql(
                    GITHUB,
                    ACTIVITY_QUERY,
                    json!({
                        "from": rfc3339_day(current_day - (ACTIVITY_WINDOW_DAYS - 1)),
                        "to": rfc3339_day(current_day + 1),
                    }),
                ) {
                    Err(error) => Err(error),
                    Ok(window) => {
                        match client.graphql(
                        GITHUB,
                        ACTIVITY_TOTAL_QUERY,
                        json!({
                            "from": rfc3339_day(current_day - 364),
                            "to": rfc3339_day(current_day + 1),
                        }),
                    ) {
                        Ok(total_data) => activity(&window, current_day).map(|mut data| {
                            if let DeveloperData::GitHubActivity { year, .. } = &mut data
                                && let Some(total) = total_data
                                    .pointer("/viewer/contributionsCollection/contributionCalendar/totalContributions")
                                    .and_then(Value::as_u64)
                            {
                                *year = total;
                            }
                            data
                        }),
                            Err(_) => activity(&window, current_day),
                    }
                    }
                },
                Widget::GitHubOverview => fetch_github_stars(&client, repositories, now),
                Widget::LeetCode => client
                    .graphql(
                        "leetcode.com",
                        LEETCODE_QUERY,
                        json!({ "username": account }),
                    )
                    .and_then(|data| leetcode(&data, current_day)),
            }
        };
        if let Err(Error::RateLimited(delay)) = &result {
            cooldown = Some(*delay);
        }
        results.push((widget, result));
    }
    results
}

#[cfg(test)]
mod tests;
