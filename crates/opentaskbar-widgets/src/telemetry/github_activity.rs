use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::telemetry::*;

pub const GITHUB_ACTIVITY_TOKEN_SECRET: &str = "dev_github_token";
pub const LEGACY_GITHUB_ACTIVITY_TOKEN_SECRET: &str = "github:activity-token";
const GITHUB_API_HOST: &str = "api.github.com";
const GITHUB_API_VERSION: &str = "2022-11-28";
const MAX_GITHUB_RESPONSE_BYTES: usize = 1024 * 1024;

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
pub struct GitHubActivitySnapshot {
    pub repository: String,
    pub account_login: String,
    pub open_pull_requests: u32,
    pub open_issues: u32,
    pub reviews_requested: u32,
    pub latest_workflow: Option<GitHubWorkflowSummary>,
    pub retrieved_at_unix: u64,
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
        |name, work| {
            std::thread::Builder::new()
                .name(name)
                .spawn(work)
                .map(|_| ())
        },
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
    if std::thread::Builder::new()
        .name("opentaskbar-github-activity-user".to_owned())
        .spawn(work)
        .is_err()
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
    for repository in &repositories {
        open_pull_requests =
            open_pull_requests.saturating_add(request_search_count(repository, "is:pr", &token)?);
        open_issues =
            open_issues.saturating_add(request_search_count(repository, "is:issue", &token)?);
        reviews_requested = reviews_requested.saturating_add(request_search_count(
            repository,
            "is:pr+user-review-requested:@me",
            &token,
        )?);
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
    let open_pull_requests = request_user_search_count(&login, "is:pr+author", &token)?;
    let open_issues = request_user_search_count(&login, "is:issue+author", &token)?;
    let reviews_requested = request_user_search_count(&login, "is:pr+reviewed-by", &token)?;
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
        latest_workflow: None,
        retrieved_at_unix,
    })
}

fn request_user_search_count(
    login: &str,
    qualifier: &str,
    token: &str,
) -> Result<u32, GitHubFetchError> {
    // `qualifier` is one of the fixed `is:pr+author` / `is:issue+author` /
    // `is:pr+reviewed-by` spellings built by the caller above.
    let (kind, who) = qualifier.split_once('+').ok_or(GitHubFetchError::Failed)?;
    let path = format!("/search/issues?q={who}:{login}+is:open+{kind}&per_page=1");
    let value = request_github_json(&path, token)?;
    parse_search_count(&value)
}

fn request_search_count(
    repository: &str,
    qualifiers: &str,
    token: &str,
) -> Result<u32, GitHubFetchError> {
    let path = format!("/search/issues?q=repo:{repository}+is:open+{qualifiers}&per_page=1");
    let value = request_github_json(&path, token)?;
    parse_search_count(&value)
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
    let authorization = format!("Bearer {token}");
    let (status, body) = winhttp_get(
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
}
