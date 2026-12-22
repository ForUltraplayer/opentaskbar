use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::telemetry::*;

pub const GITHUB_ACTIVITY_TOKEN_SECRET: &str = "dev_github_token";
pub const LEGACY_GITHUB_ACTIVITY_TOKEN_SECRET: &str = "github:activity-token";
pub const GITHUB_MAX_ITEMS_PER_COLUMN: usize = 5;
const GITHUB_MAX_ITEM_TITLE_CHARS: usize = 120;
const GITHUB_HTML_URL_PREFIX: &str = "https://github.com/";
const MAX_GITHUB_HTML_URL_BYTES: usize = 2048;
const GITHUB_API_HOST: &str = "api.github.com";
const GITHUB_API_VERSION: &str = "2022-11-28";
const MAX_GITHUB_RESPONSE_BYTES: usize = 1024 * 1024;

/// How long a GitHub API document is shared between widget instances and docks. Each
/// consumer keeps its own refresh cycle; the window only collapses bursts.
const GITHUB_RESPONSE_SHARE_WINDOW: Duration = Duration::from_secs(30);

/// Recently fetched GitHub API documents, keyed by credential digest and request path.
type RecentResponses = Mutex<HashMap<(String, String), (Instant, Value)>>;
static RECENT_RESPONSES: OnceLock<RecentResponses> = OnceLock::new();

fn recent_responses() -> &'static RecentResponses {
    RECENT_RESPONSES.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Digest used as the cache key so one account's response is never served to another.
fn credential_digest(token: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(token.as_bytes());
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in &digest {
        use std::fmt::Write;
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

/// Runs `fetch` once per credential and path within the share window and returns the parsed
/// document. Failures are never memoized.
fn cached_github_json(
    path: &str,
    token: &str,
    now: Instant,
    fetch: impl FnOnce() -> Result<Value, GitHubFetchError>,
) -> Result<Value, GitHubFetchError> {
    let key = (credential_digest(token), path.to_owned());
    if let Ok(mut cache) = recent_responses().lock() {
        if let Some((fetched_at, value)) = cache.get(&key)
            && now.saturating_duration_since(*fetched_at) < GITHUB_RESPONSE_SHARE_WINDOW
        {
            let value = value.clone();
            drop(cache);
            return Ok(value);
        }
        cache.retain(|_, (fetched_at, _)| {
            now.saturating_duration_since(*fetched_at) < GITHUB_RESPONSE_SHARE_WINDOW
        });
    }
    let value = fetch()?;
    if let Ok(mut cache) = recent_responses().lock() {
        cache.insert(key, (now, value.clone()));
    }
    Ok(value)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GitHubActivityState {
    #[default]
    Idle,
    Unconfigured,
    Loading,
    Available,
    InvalidToken,
    PermissionDenied,
    RepositoryUnavailable,
    RateLimited,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitHubWorkflowSummary {
    pub title: String,
    pub status_key: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitHubItemSummary {
    pub number: u32,
    pub title: String,
    pub html_url: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitHubActivitySnapshot {
    pub repository: String,
    pub account_login: String,
    pub open_pull_requests: u32,
    pub open_issues: u32,
    pub reviews_requested: u32,
    pub pull_requests: Vec<GitHubItemSummary>,
    pub issues: Vec<GitHubItemSummary>,
    pub reviews: Vec<GitHubItemSummary>,
    pub latest_workflow: Option<GitHubWorkflowSummary>,
    pub retrieved_at_unix: u64,
}

/// Validates a GitHub HTML URL before storing it or passing it to `pins::launch`.
/// Only `https://github.com/...` URLs with a non-empty path and no control,
/// whitespace, or backslash characters are accepted.
#[must_use]
pub fn is_safe_github_html_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix(GITHUB_HTML_URL_PREFIX) else {
        return false;
    };
    if rest.is_empty() || url.len() > MAX_GITHUB_HTML_URL_BYTES {
        return false;
    }
    !url.chars()
        .any(|ch| ch.is_control() || ch.is_whitespace() || ch == '\\')
}

#[derive(Clone, Debug)]
pub struct GitHubActivityCache {
    pub repositories: Vec<String>,
    pub refresh_minutes: u32,
    pub credential_revision: u32,
    pub snapshot: Option<GitHubActivitySnapshot>,
    pub state: GitHubActivityState,
    pub loading: bool,
    last_success: Option<Instant>,
    retry_at: Option<Instant>,
    failures: u8,
    generation: u64,
}

impl Default for GitHubActivityCache {
    fn default() -> Self {
        Self {
            repositories: Vec::new(),
            refresh_minutes: 5,
            credential_revision: 0,
            snapshot: None,
            state: GitHubActivityState::Idle,
            loading: false,
            last_success: None,
            retry_at: None,
            failures: 0,
            generation: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GitHubFetchError {
    Unconfigured,
    InvalidToken,
    PermissionDenied,
    RepositoryUnavailable,
    RateLimited,
    Failed,
}

struct GitHubActivityRefreshRequest<'a> {
    repositories: &'a [String],
    credential_revision: u32,
    refresh_minutes: u32,
    force: bool,
}

/// Refreshes the configured repositories on a worker thread. The token is read from DPAPI inside
/// the worker and sent only in the Authorization header to api.github.com.
pub fn refresh_github_activity(
    cache: &Arc<Mutex<GitHubActivityCache>>,
    repositories: &[String],
    credential_revision: u32,
    refresh_minutes: u32,
    force: bool,
) {
    refresh_github_activity_with(
        cache,
        GitHubActivityRefreshRequest {
            repositories,
            credential_revision,
            refresh_minutes,
            force,
        },
        fetch_github_activity,
        spawn_named,
    );
}

/// Refreshes one additional username's public activity on a worker thread,
/// reusing this cache's interval/back-off guards so each instance keeps the
/// configured per-user refresh rate. The cache key is the synthetic
/// `user:<login>` entry (never a repository), replaced whenever it changes.
pub fn refresh_github_activity_user(
    cache: &Arc<Mutex<GitHubActivityCache>>,
    username: &str,
    credential_revision: u32,
    refresh_minutes: u32,
    force: bool,
) {
    let Some(username) = opentaskbar_core::settings::normalized_github_username(username) else {
        if let Ok(mut guard) = cache.lock() {
            clear_github_activity_cache(&mut guard);
            guard.state = GitHubActivityState::Unconfigured;
        }
        return;
    };
    let key = vec![format!("user:{username}")];
    let now = Instant::now();
    let generation = {
        let Ok(mut guard) = cache.lock() else {
            return;
        };
        let refresh_minutes = refresh_minutes.clamp(5, 60);
        if guard.repositories != key
            || guard.credential_revision != credential_revision
            || guard.refresh_minutes != refresh_minutes
        {
            clear_github_activity_cache(&mut guard);
            guard.repositories.clone_from(&key);
            guard.credential_revision = credential_revision;
            guard.refresh_minutes = refresh_minutes;
        }
        let retry_due = guard.retry_at.is_some_and(|retry_at| now >= retry_at);
        let retry_blocked = guard.retry_at.is_some_and(|retry_at| now < retry_at);
        let refresh_due = guard.retry_at.is_none()
            && guard.last_success.is_none_or(|last| {
                now.duration_since(last) >= Duration::from_secs(u64::from(refresh_minutes) * 60)
            });
        if guard.loading || retry_blocked || (!force && !retry_due && !refresh_due) {
            return;
        }
        guard.loading = true;
        if guard.snapshot.is_none() {
            guard.state = GitHubActivityState::Loading;
        }
        guard.generation
    };
    let worker_cache = Arc::clone(cache);
    let work = Box::new(move || {
        let result = fetch_github_activity_for_user(&username);
        complete_github_activity_refresh(&worker_cache, generation, &key, result, Instant::now());
    });
    if spawn_named("opentaskbar-github-activity-user".to_owned(), work).is_err()
        && let Ok(mut guard) = cache.lock()
        && guard.generation == generation
    {
        guard.loading = false;
        guard.state = GitHubActivityState::Failed;
        guard.retry_at = Some(now + Duration::from_mins(1));
        guard.failures = guard.failures.saturating_add(1);
    }
}

fn refresh_github_activity_with<F, S>(
    cache: &Arc<Mutex<GitHubActivityCache>>,
    request: GitHubActivityRefreshRequest<'_>,
    fetch: F,
    spawn: S,
) where
    F: FnOnce(Vec<String>) -> Result<GitHubActivitySnapshot, GitHubFetchError> + Send + 'static,
    S: FnOnce(String, Box<dyn FnOnce() + Send + 'static>) -> std::io::Result<()>,
{
    let repositories =
        opentaskbar_core::settings::normalized_github_repositories(request.repositories);
    if repositories.is_empty() {
        if let Ok(mut guard) = cache.lock() {
            clear_github_activity_cache(&mut guard);
            guard.state = if request.repositories.is_empty() {
                GitHubActivityState::Unconfigured
            } else {
                GitHubActivityState::RepositoryUnavailable
            };
        }
        return;
    }

    let now = Instant::now();
    let generation = {
        let Ok(mut guard) = cache.lock() else {
            return;
        };
        let refresh_minutes = request.refresh_minutes.clamp(5, 60);
        if guard.repositories != repositories
            || guard.credential_revision != request.credential_revision
            || guard.refresh_minutes != refresh_minutes
        {
            clear_github_activity_cache(&mut guard);
            guard.repositories.clone_from(&repositories);
            guard.credential_revision = request.credential_revision;
            guard.refresh_minutes = refresh_minutes;
        }
        let retry_due = guard.retry_at.is_some_and(|retry_at| now >= retry_at);
        let retry_blocked = guard.retry_at.is_some_and(|retry_at| now < retry_at);
        let refresh_due = guard.retry_at.is_none()
            && guard.last_success.is_none_or(|last| {
                now.duration_since(last) >= Duration::from_secs(u64::from(refresh_minutes) * 60)
            });
        if guard.loading || retry_blocked || (!request.force && !retry_due && !refresh_due) {
            return;
        }
        guard.loading = true;
        if guard.snapshot.is_none() {
            guard.state = GitHubActivityState::Loading;
        }
        guard.generation
    };

    let worker_cache = Arc::clone(cache);
    let worker_repositories = repositories;
    let work = Box::new(move || {
        let result = fetch(worker_repositories.clone());
        complete_github_activity_refresh(
            &worker_cache,
            generation,
            &worker_repositories,
            result,
            Instant::now(),
        );
    });
    if spawn("opentaskbar-github-activity".to_owned(), work).is_err()
        && let Ok(mut guard) = cache.lock()
        && guard.generation == generation
    {
        guard.loading = false;
        guard.state = GitHubActivityState::Failed;
        guard.retry_at = Some(now + Duration::from_mins(1));
        guard.failures = guard.failures.saturating_add(1);
    }
}

fn complete_github_activity_refresh(
    cache: &Arc<Mutex<GitHubActivityCache>>,
    generation: u64,
    repositories: &[String],
    result: Result<GitHubActivitySnapshot, GitHubFetchError>,
    now: Instant,
) {
    let Ok(mut guard) = cache.lock() else {
        return;
    };
    if guard.generation != generation || guard.repositories != repositories {
        return;
    }
    guard.loading = false;
    match result {
        Ok(snapshot) => {
            guard.snapshot = Some(snapshot);
            guard.state = GitHubActivityState::Available;
            guard.last_success = Some(now);
            guard.retry_at = None;
            guard.failures = 0;
        }
        Err(error) => {
            guard.state = match error {
                GitHubFetchError::Unconfigured => GitHubActivityState::Unconfigured,
                GitHubFetchError::InvalidToken => GitHubActivityState::InvalidToken,
                GitHubFetchError::PermissionDenied => GitHubActivityState::PermissionDenied,
                GitHubFetchError::RepositoryUnavailable => {
                    GitHubActivityState::RepositoryUnavailable
                }
                GitHubFetchError::RateLimited => GitHubActivityState::RateLimited,
                GitHubFetchError::Failed => GitHubActivityState::Failed,
            };
            guard.failures = guard.failures.saturating_add(1);
            let retry_seconds = if error == GitHubFetchError::RateLimited {
                900
            } else {
                30_u64
                    .saturating_mul(2_u64.pow(u32::from(guard.failures.min(5))))
                    .min(900)
            };
            guard.retry_at = Some(now + Duration::from_secs(retry_seconds));
        }
    }
}

pub fn clear_github_activity_cache(cache: &mut GitHubActivityCache) {
    cache.generation = cache.generation.wrapping_add(1);
    cache.snapshot = None;
    cache.state = GitHubActivityState::Idle;
    cache.loading = false;
    cache.last_success = None;
    cache.retry_at = None;
    cache.failures = 0;
}

fn fetch_github_activity(
    repositories: Vec<String>,
) -> Result<GitHubActivitySnapshot, GitHubFetchError> {
    let token = read_dpapi_secret(GITHUB_ACTIVITY_TOKEN_SECRET)
        .or_else(|| read_dpapi_secret(LEGACY_GITHUB_ACTIVITY_TOKEN_SECRET))
        .filter(|token| !token.trim().is_empty())
        .ok_or(GitHubFetchError::Unconfigured)?;
    if token.len() > 4096 || token.chars().any(char::is_control) {
        return Err(GitHubFetchError::InvalidToken);
    }
    let repositories = opentaskbar_core::settings::normalized_github_repositories(&repositories);
    if repositories.is_empty() {
        return Err(GitHubFetchError::RepositoryUnavailable);
    }
    let user = request_github_json("/user", &token)?;
    let account_login = user
        .get("login")
        .and_then(Value::as_str)
        .filter(|login| !login.is_empty() && login.len() <= 39)
        .ok_or(GitHubFetchError::Failed)?
        .to_owned();
    let mut open_pull_requests = 0_u32;
    let mut open_issues = 0_u32;
    let mut reviews_requested = 0_u32;
    let mut pull_requests = Vec::new();
    let mut issues = Vec::new();
    let mut reviews = Vec::new();
    for repository in &repositories {
        let (pr_count, pr_items) = request_search_page(repository, "is:pr", &token)?;
        open_pull_requests = open_pull_requests.saturating_add(pr_count);
        extend_bounded(&mut pull_requests, pr_items, GITHUB_MAX_ITEMS_PER_COLUMN);

        let (issue_count, issue_items) = request_search_page(repository, "is:issue", &token)?;
        open_issues = open_issues.saturating_add(issue_count);
        extend_bounded(&mut issues, issue_items, GITHUB_MAX_ITEMS_PER_COLUMN);

        let (review_count, review_items) =
            request_search_page(repository, "is:pr+user-review-requested:@me", &token)?;
        reviews_requested = reviews_requested.saturating_add(review_count);
        extend_bounded(&mut reviews, review_items, GITHUB_MAX_ITEMS_PER_COLUMN);
    }
    let repository = repositories
        .first()
        .cloned()
        .ok_or(GitHubFetchError::RepositoryUnavailable)?;
    let latest_workflow = request_github_json(
        &format!("/repos/{repository}/actions/runs?per_page=1"),
        &token,
    )
    .and_then(|value| parse_latest_workflow(&value))?;
    let retrieved_at_unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| GitHubFetchError::Failed)?
        .as_secs();
    Ok(GitHubActivitySnapshot {
        repository,
        account_login,
        open_pull_requests,
        open_issues,
        reviews_requested,
        pull_requests,
        issues,
        reviews,
        latest_workflow,
        retrieved_at_unix,
    })
}

/// Per-username snapshot for an additional chip, using the same saved token:
/// open PRs/issues authored by the user and open PRs they have reviewed.
/// There is no single repository (or workflow) for a user, so `repository`
/// carries the login and `latest_workflow` stays `None`.
fn fetch_github_activity_for_user(
    username: &str,
) -> Result<GitHubActivitySnapshot, GitHubFetchError> {
    let token = read_dpapi_secret(GITHUB_ACTIVITY_TOKEN_SECRET)
        .or_else(|| read_dpapi_secret(LEGACY_GITHUB_ACTIVITY_TOKEN_SECRET))
        .filter(|token| !token.trim().is_empty())
        .ok_or(GitHubFetchError::Unconfigured)?;
    if token.len() > 4096 || token.chars().any(char::is_control) {
        return Err(GitHubFetchError::InvalidToken);
    }
    let Some(login) = opentaskbar_core::settings::normalized_github_username(username) else {
        return Err(GitHubFetchError::Unconfigured);
    };
    let (open_pull_requests, pull_requests) =
        request_user_search_page(&login, "is:pr+author", &token)?;
    let (open_issues, issues) = request_user_search_page(&login, "is:issue+author", &token)?;
    let (reviews_requested, reviews) =
        request_user_search_page(&login, "is:pr+reviewed-by", &token)?;
    let retrieved_at_unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| GitHubFetchError::Failed)?
        .as_secs();
    Ok(GitHubActivitySnapshot {
        repository: login.clone(),
        account_login: login,
        open_pull_requests,
        open_issues,
        reviews_requested,
        pull_requests,
        issues,
        reviews,
        latest_workflow: None,
        retrieved_at_unix,
    })
}

fn extend_bounded(target: &mut Vec<GitHubItemSummary>, items: Vec<GitHubItemSummary>, max: usize) {
    let remaining = max.saturating_sub(target.len());
    if remaining > 0 {
        target.extend(items.into_iter().take(remaining));
    }
}

fn request_user_search_page(
    login: &str,
    qualifier: &str,
    token: &str,
) -> Result<(u32, Vec<GitHubItemSummary>), GitHubFetchError> {
    // `qualifier` is one of the fixed `is:pr+author` / `is:issue+author` /
    // `is:pr+reviewed-by` spellings built by the caller above.
    let (kind, who) = qualifier.split_once('+').ok_or(GitHubFetchError::Failed)?;
    let path = format!(
        "/search/issues?q={who}:{login}+is:open+{kind}&per_page={GITHUB_MAX_ITEMS_PER_COLUMN}"
    );
    let value = request_github_json(&path, token)?;
    let count = parse_search_count(&value)?;
    let items = parse_search_items(&value, GITHUB_MAX_ITEMS_PER_COLUMN);
    Ok((count, items))
}

fn request_search_page(
    repository: &str,
    qualifiers: &str,
    token: &str,
) -> Result<(u32, Vec<GitHubItemSummary>), GitHubFetchError> {
    let path = format!(
        "/search/issues?q=repo:{repository}+is:open+{qualifiers}&per_page={GITHUB_MAX_ITEMS_PER_COLUMN}"
    );
    let value = request_github_json(&path, token)?;
    let count = parse_search_count(&value)?;
    let items = parse_search_items(&value, GITHUB_MAX_ITEMS_PER_COLUMN);
    Ok((count, items))
}

fn sanitize_item_title(raw: &str) -> Option<String> {
    let mut out = String::new();
    let mut chars = 0usize;
    let mut prev_space = false;
    for ch in raw.trim().chars() {
        if chars >= GITHUB_MAX_ITEM_TITLE_CHARS {
            break;
        }
        if ch.is_control() || ch.is_whitespace() {
            if !out.is_empty() && !prev_space {
                out.push(' ');
                chars += 1;
                prev_space = true;
            }
        } else {
            out.push(ch);
            chars += 1;
            prev_space = false;
        }
    }
    while out.ends_with(' ') {
        out.pop();
    }
    (!out.is_empty()).then_some(out)
}

fn parse_search_items(value: &Value, max_items: usize) -> Vec<GitHubItemSummary> {
    let Some(items) = value.get("items").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut parsed = Vec::with_capacity(items.len().min(max_items));
    for item in items {
        if parsed.len() >= max_items {
            break;
        }
        let Some(number) = item
            .get("number")
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
        else {
            continue;
        };
        let Some(title) = item
            .get("title")
            .and_then(Value::as_str)
            .and_then(sanitize_item_title)
        else {
            continue;
        };
        let Some(html_url) = item
            .get("html_url")
            .and_then(Value::as_str)
            .filter(|url| is_safe_github_html_url(url))
        else {
            continue;
        };
        parsed.push(GitHubItemSummary {
            number,
            title,
            html_url: html_url.to_owned(),
        });
    }
    parsed
}

fn parse_search_count(value: &Value) -> Result<u32, GitHubFetchError> {
    if value
        .get("incomplete_results")
        .and_then(Value::as_bool)
        .unwrap_or(true)
    {
        return Err(GitHubFetchError::Failed);
    }
    value
        .get("total_count")
        .and_then(Value::as_u64)
        .and_then(|count| u32::try_from(count).ok())
        .ok_or(GitHubFetchError::Failed)
}

fn request_github_json(path: &str, token: &str) -> Result<Value, GitHubFetchError> {
    cached_github_json(path, token, Instant::now(), || {
        request_github_json_uncached(path, token)
    })
}

fn request_github_json_uncached(path: &str, token: &str) -> Result<Value, GitHubFetchError> {
    let authorization = format!("Bearer {token}");
    let (status, body) = super::http::winhttp_auth_get(
        GITHUB_API_HOST,
        path,
        &[
            ("Authorization", authorization.as_str()),
            ("Accept", "application/vnd.github+json"),
            ("X-GitHub-Api-Version", GITHUB_API_VERSION),
        ],
    )
    .ok_or(GitHubFetchError::Failed)?;
    if body.len() > MAX_GITHUB_RESPONSE_BYTES {
        return Err(GitHubFetchError::Failed);
    }
    match status {
        200..=299 => serde_json::from_str(&body).map_err(|_| GitHubFetchError::Failed),
        401 => Err(GitHubFetchError::InvalidToken),
        403 | 429 => {
            let message = serde_json::from_str::<Value>(&body)
                .ok()
                .and_then(|value| {
                    value
                        .get("message")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                })
                .unwrap_or_default()
                .to_ascii_lowercase();
            if status == 429 || message.contains("rate limit") {
                Err(GitHubFetchError::RateLimited)
            } else {
                Err(GitHubFetchError::PermissionDenied)
            }
        }
        404 => Err(GitHubFetchError::RepositoryUnavailable),
        _ => Err(GitHubFetchError::Failed),
    }
}

fn parse_latest_workflow(value: &Value) -> Result<Option<GitHubWorkflowSummary>, GitHubFetchError> {
    let runs = value
        .get("workflow_runs")
        .and_then(Value::as_array)
        .ok_or(GitHubFetchError::Failed)?;
    let Some(run) = runs.first() else {
        return Ok(None);
    };
    let title = run
        .get("display_title")
        .and_then(Value::as_str)
        .filter(|title| !title.trim().is_empty())
        .or_else(|| run.get("name").and_then(Value::as_str))
        .filter(|title| !title.trim().is_empty())
        .ok_or(GitHubFetchError::Failed)?
        .to_owned();
    let status = run.get("status").and_then(Value::as_str);
    let conclusion = run.get("conclusion").and_then(Value::as_str);
    let status_key = match (status, conclusion) {
        (Some("completed"), Some("success")) => "GitHubActivityWorkflowPassed",
        (Some("completed"), Some("failure" | "timed_out" | "action_required")) => {
            "GitHubActivityWorkflowFailed"
        }
        (Some("completed"), Some("cancelled" | "skipped" | "neutral")) => {
            "GitHubActivityWorkflowCancelled"
        }
        (Some("queued" | "in_progress" | "waiting" | "requested" | "pending"), _) => {
            "GitHubActivityWorkflowRunning"
        }
        _ => "GitHubActivityWorkflowUnknown",
    };
    Ok(Some(GitHubWorkflowSummary { title, status_key }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_counts_require_a_complete_valid_response() {
        let complete: Value =
            serde_json::from_str(r#"{"total_count":12,"incomplete_results":false,"items":[]}"#)
                .unwrap();
        assert_eq!(parse_search_count(&complete), Ok(12));
        let incomplete: Value =
            serde_json::from_str(r#"{"total_count":12,"incomplete_results":true,"items":[]}"#)
                .unwrap();
        assert_eq!(
            parse_search_count(&incomplete),
            Err(GitHubFetchError::Failed)
        );
        let overflow: Value =
            serde_json::from_str(r#"{"total_count":4294967296,"incomplete_results":false}"#)
                .unwrap();
        assert_eq!(parse_search_count(&overflow), Err(GitHubFetchError::Failed));
    }

    #[test]
    fn forced_refresh_cannot_bypass_a_provider_retry_delay() {
        use std::sync::atomic::{AtomicBool, Ordering};

        let cache = Arc::new(Mutex::new(GitHubActivityCache {
            repositories: vec!["owner/repo".to_owned()],
            retry_at: Some(Instant::now() + Duration::from_mins(5)),
            state: GitHubActivityState::RateLimited,
            ..GitHubActivityCache::default()
        }));
        let fetch_called = Arc::new(AtomicBool::new(false));
        let spawn_called = Arc::new(AtomicBool::new(false));
        let fetch_called_by_worker = Arc::clone(&fetch_called);
        let spawn_called_by_worker = Arc::clone(&spawn_called);

        refresh_github_activity_with(
            &cache,
            GitHubActivityRefreshRequest {
                repositories: &["owner/repo".to_owned()],
                credential_revision: 0,
                refresh_minutes: 5,
                force: true,
            },
            move |_| {
                fetch_called_by_worker.store(true, Ordering::SeqCst);
                Err(GitHubFetchError::Failed)
            },
            move |_, _| {
                spawn_called_by_worker.store(true, Ordering::SeqCst);
                Ok(())
            },
        );

        assert!(!fetch_called.load(Ordering::SeqCst));
        assert!(!spawn_called.load(Ordering::SeqCst));
        assert!(!cache.lock().unwrap().loading);
    }

    #[test]
    fn latest_workflow_maps_only_known_github_states() {
        let passed: Value = serde_json::from_str(
            r#"{"workflow_runs":[{"display_title":"build / windows","status":"completed","conclusion":"success"}]}"#,
        )
        .unwrap();
        let failed: Value = serde_json::from_str(
            r#"{"workflow_runs":[{"name":"Build","status":"completed","conclusion":"failure"}]}"#,
        )
        .unwrap();
        assert_eq!(
            parse_latest_workflow(&passed).unwrap().unwrap().status_key,
            "GitHubActivityWorkflowPassed"
        );
        assert_eq!(
            parse_latest_workflow(&failed).unwrap().unwrap().status_key,
            "GitHubActivityWorkflowFailed"
        );
        let empty: Value = serde_json::from_str(r#"{"workflow_runs":[]}"#).unwrap();
        assert!(parse_latest_workflow(&empty).unwrap().is_none());
    }

    #[test]
    fn invalidating_the_repository_ignores_a_late_worker_result() {
        let mut cache = GitHubActivityCache {
            repositories: vec!["owner/repo".to_owned()],
            loading: true,
            ..GitHubActivityCache::default()
        };
        let generation = cache.generation;
        clear_github_activity_cache(&mut cache);
        let shared = Arc::new(Mutex::new(cache));
        complete_github_activity_refresh(
            &shared,
            generation,
            &["owner/repo".to_owned()],
            Ok(GitHubActivitySnapshot {
                repository: "owner/repo".to_owned(),
                account_login: "user".to_owned(),
                open_pull_requests: 1,
                open_issues: 2,
                reviews_requested: 0,
                pull_requests: Vec::new(),
                issues: Vec::new(),
                reviews: Vec::new(),
                latest_workflow: None,
                retrieved_at_unix: 0,
            }),
            Instant::now(),
        );
        let guard = shared.lock().unwrap();
        assert!(guard.snapshot.is_none());
        assert_eq!(guard.state, GitHubActivityState::Idle);
        assert!(!guard.loading);
        drop(guard);
    }

    #[test]
    fn safe_github_html_url_accepts_only_https_github_paths() {
        assert!(is_safe_github_html_url(
            "https://github.com/alztrk/opentaskbar/pull/412"
        ));
        assert!(is_safe_github_html_url(
            "https://github.com/alztrk/opentaskbar/issues/99"
        ));
        assert!(!is_safe_github_html_url("https://github.com/"));
        assert!(!is_safe_github_html_url(
            "http://github.com/owner/repo/pull/1"
        ));
        assert!(!is_safe_github_html_url(
            "https://evil.example.com/github.com/owner/repo/pull/1"
        ));
        assert!(!is_safe_github_html_url(
            "https://github.com/owner/repo/pull/1 --arg"
        ));
        assert!(!is_safe_github_html_url(
            "https://github.com/owner/repo/pull/1\nhttps://evil.example"
        ));
        assert!(!is_safe_github_html_url(
            "https://github.com/owner/repo\\pull\\1"
        ));
        assert!(!is_safe_github_html_url("javascript:alert(1)"));
    }

    #[test]
    fn parse_search_items_bounds_count_title_length_and_filters_unsafe_urls() {
        let long_title = format!("  {}\n\t{}  ", "a".repeat(80), "b".repeat(80));
        let payload = serde_json::json!({
            "total_count": 7,
            "incomplete_results": false,
            "items": [
                {"number": 101, "title": long_title, "html_url": "https://github.com/alztrk/opentaskbar/pull/101"},
                {"number": 102, "title": "Bad host", "html_url": "https://evil.example/alztrk/opentaskbar/pull/102"},
                {"number": 103, "title": "Whitespace url", "html_url": "https://github.com/alztrk/opentaskbar/pull/103 extra"},
                {"number": 104, "title": "Valid two", "html_url": "https://github.com/alztrk/opentaskbar/pull/104"},
                {"number": 105, "title": "Valid three", "html_url": "https://github.com/alztrk/opentaskbar/pull/105"},
                {"number": 106, "title": "Valid four", "html_url": "https://github.com/alztrk/opentaskbar/pull/106"},
                {"number": 107, "title": "Valid five", "html_url": "https://github.com/alztrk/opentaskbar/pull/107"},
                {"number": 108, "title": "Valid six overflow", "html_url": "https://github.com/alztrk/opentaskbar/pull/108"}
            ]
        });
        assert_eq!(parse_search_count(&payload), Ok(7));
        let items = parse_search_items(&payload, GITHUB_MAX_ITEMS_PER_COLUMN);
        assert_eq!(items.len(), GITHUB_MAX_ITEMS_PER_COLUMN);
        assert_eq!(items[0].number, 101);
        assert_eq!(items[0].title.chars().count(), GITHUB_MAX_ITEM_TITLE_CHARS);
        assert!(!items[0].title.contains('\n'));
        assert_eq!(
            items.iter().map(|i| i.number).collect::<Vec<_>>(),
            vec![101, 104, 105, 106, 107]
        );
    }

    #[test]
    fn responses_are_shared_per_credential_and_path_until_the_window_expires() {
        let now = Instant::now();
        let fetches = std::cell::Cell::new(0);
        let fetch = |value: &str| {
            cached_github_json("share-test-path", "share-test-token", now, || {
                fetches.set(fetches.get() + 1);
                Ok(serde_json::json!({ "value": value }))
            })
        };
        assert_eq!(
            fetch("first").unwrap(),
            serde_json::json!({ "value": "first" })
        );
        // Same credential and path inside the window: no second request.
        assert_eq!(
            fetch("second").unwrap(),
            serde_json::json!({ "value": "first" })
        );
        assert_eq!(fetches.get(), 1);
        // A different path never reuses the entry.
        let other = cached_github_json("share-test-other", "share-test-token", now, || {
            Ok(serde_json::json!({ "value": "other" }))
        })
        .unwrap();
        assert_eq!(other["value"], "other");
        // After the window the document is fetched again.
        let later = cached_github_json(
            "share-test-path",
            "share-test-token",
            now + GITHUB_RESPONSE_SHARE_WINDOW,
            || {
                fetches.set(fetches.get() + 1);
                Ok(serde_json::json!({ "value": "third" }))
            },
        )
        .unwrap();
        assert_eq!(later["value"], "third");
        assert_eq!(fetches.get(), 2);
        // Failures are never memoized.
        assert_eq!(
            cached_github_json("share-test-fail", "share-test-token", now, || {
                Err(GitHubFetchError::Failed)
            })
            .err(),
            Some(GitHubFetchError::Failed)
        );
        let retried = cached_github_json("share-test-fail", "share-test-token", now, || {
            Ok(serde_json::json!({ "value": "retry" }))
        })
        .unwrap();
        assert_eq!(retried["value"], "retry");
    }
}
