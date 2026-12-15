use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::mpsc::{self, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use std::os::windows::process::CommandExt;

use super::CREATE_NO_WINDOW;
use super::spawn_named;

const MAX_GIT_STATUS_OUTPUT_BYTES: usize = 2 * 1024 * 1024;
const GIT_COMMAND_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GitStatusState {
    #[default]
    Idle,
    Unconfigured,
    Loading,
    Available,
    Stale,
    NotRepository,
    GitUnavailable,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitCommitSummary {
    pub short_sha: String,
    pub subject: String,
    pub committed_at_unix: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitStatusSnapshot {
    pub repository_name: String,
    pub branch: Option<String>,
    pub ahead: Option<u32>,
    pub behind: Option<u32>,
    pub changed_files: usize,
    pub last_commit: Option<GitCommitSummary>,
    pub retrieved_at_unix: u64,
}

#[derive(Clone, Debug)]
pub struct GitStatusCache {
    pub repo_path: String,
    pub refresh_seconds: u32,
    pub snapshot: Option<GitStatusSnapshot>,
    pub state: GitStatusState,
    pub loading: bool,
    last_success: Option<Instant>,
    retry_at: Option<Instant>,
    generation: u64,
}

impl Default for GitStatusCache {
    fn default() -> Self {
        Self {
            repo_path: String::new(),
            refresh_seconds: 30,
            snapshot: None,
            state: GitStatusState::Idle,
            loading: false,
            last_success: None,
            retry_at: None,
            generation: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GitStatusFetchError {
    NotRepository,
    GitUnavailable,
    Failed,
}

struct GitStatusRefreshRequest<'a> {
    repo_path: &'a str,
    refresh_seconds: u32,
    force: bool,
}

/// Refreshes one configured repository on a worker thread. No Git process is started until the
/// widget is enabled and a repository path has been chosen.
pub fn refresh_git_status(
    cache: &Arc<Mutex<GitStatusCache>>,
    repo_path: &str,
    refresh_seconds: u32,
    force: bool,
) {
    refresh_git_status_with(
        cache,
        GitStatusRefreshRequest {
            repo_path,
            refresh_seconds,
            force,
        },
        fetch_git_status,
        spawn_named,
    );
}

fn refresh_git_status_with<F, S>(
    cache: &Arc<Mutex<GitStatusCache>>,
    request: GitStatusRefreshRequest<'_>,
    fetch: F,
    spawn: S,
) where
    F: FnOnce(String) -> Result<GitStatusSnapshot, GitStatusFetchError> + Send + 'static,
    S: FnOnce(String, Box<dyn FnOnce() + Send + 'static>) -> std::io::Result<()>,
{
    let repo_path = request.repo_path.trim();
    if repo_path.is_empty() {
        if let Ok(mut guard) = cache.lock() {
            clear_git_status_cache(&mut guard);
            guard.state = GitStatusState::Unconfigured;
        }
        return;
    }

    let now = Instant::now();
    let generation = {
        let Ok(mut guard) = cache.lock() else {
            return;
        };
        let refresh_seconds = request.refresh_seconds.clamp(15, 300);
        if guard.repo_path != repo_path || guard.refresh_seconds != refresh_seconds {
            clear_git_status_cache(&mut guard);
            repo_path.clone_into(&mut guard.repo_path);
            guard.refresh_seconds = refresh_seconds;
        }
        let retry_blocked = guard.retry_at.is_some_and(|retry_at| now < retry_at);
        let refresh_due = guard.retry_at.is_none()
            && guard.last_success.is_none_or(|last| {
                now.duration_since(last) >= Duration::from_secs(u64::from(refresh_seconds))
            });
        if guard.loading || retry_blocked || (!request.force && !refresh_due) {
            return;
        }
        guard.loading = true;
        if guard.snapshot.is_none() {
            guard.state = GitStatusState::Loading;
        }
        guard.generation
    };

    let worker_cache = Arc::clone(cache);
    let worker_path = repo_path.to_owned();
    let work = Box::new(move || {
        let result = fetch(worker_path.clone());
        complete_git_status_refresh(
            &worker_cache,
            generation,
            &worker_path,
            result,
            Instant::now(),
        );
    });
    if spawn("opentaskbar-git-status".to_owned(), work).is_err()
        && let Ok(mut guard) = cache.lock()
        && guard.generation == generation
    {
        guard.loading = false;
        guard.state = if guard.snapshot.is_some() {
            GitStatusState::Stale
        } else {
            GitStatusState::Failed
        };
        guard.retry_at = Some(now + Duration::from_secs(u64::from(guard.refresh_seconds)));
    }
}

fn complete_git_status_refresh(
    cache: &Arc<Mutex<GitStatusCache>>,
    generation: u64,
    repo_path: &str,
    result: Result<GitStatusSnapshot, GitStatusFetchError>,
    now: Instant,
) {
    let Ok(mut guard) = cache.lock() else {
        return;
    };
    if guard.generation != generation || guard.repo_path != repo_path {
        return;
    }
    guard.loading = false;
    match result {
        Ok(snapshot) => {
            guard.snapshot = Some(snapshot);
            guard.state = GitStatusState::Available;
            guard.last_success = Some(now);
            guard.retry_at = None;
        }
        Err(error) => {
            guard.state = match error {
                GitStatusFetchError::NotRepository => GitStatusState::NotRepository,
                GitStatusFetchError::GitUnavailable => GitStatusState::GitUnavailable,
                GitStatusFetchError::Failed if guard.snapshot.is_some() => GitStatusState::Stale,
                GitStatusFetchError::Failed => GitStatusState::Failed,
            };
            guard.retry_at = Some(now + Duration::from_secs(u64::from(guard.refresh_seconds)));
        }
    }
}

pub fn clear_git_status_cache(cache: &mut GitStatusCache) {
    cache.generation = cache.generation.wrapping_add(1);
    cache.snapshot = None;
    cache.state = GitStatusState::Idle;
    cache.loading = false;
    cache.last_success = None;
    cache.retry_at = None;
}

fn fetch_git_status(repo_path: String) -> Result<GitStatusSnapshot, GitStatusFetchError> {
    let path = Path::new(&repo_path);
    if !path.is_dir() {
        return Err(GitStatusFetchError::NotRepository);
    }
    let root_output = run_git(path, &["rev-parse", "--show-toplevel"])?;
    if !root_output.status.success() {
        return Err(GitStatusFetchError::NotRepository);
    }
    let root = PathBuf::from(
        String::from_utf8_lossy(&root_output.stdout)
            .trim()
            .to_owned(),
    );
    let status_output = run_git(
        &root,
        &[
            "--no-optional-locks",
            "status",
            "--porcelain=v2",
            "--branch",
            "--untracked-files=normal",
            "-z",
        ],
    )?;
    if !status_output.status.success() || status_output.stdout.len() > MAX_GIT_STATUS_OUTPUT_BYTES {
        return Err(GitStatusFetchError::Failed);
    }
    let root_name = root
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .ok_or(GitStatusFetchError::Failed)?
        .to_owned();
    let (branch, ahead, behind, changed_files) = parse_git_status(&status_output.stdout);
    let last_commit = read_last_commit(&root)?;
    let retrieved_at_unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| GitStatusFetchError::Failed)?
        .as_secs();
    Ok(GitStatusSnapshot {
        repository_name: root_name,
        branch,
        ahead,
        behind,
        changed_files,
        last_commit,
        retrieved_at_unix,
    })
}

fn resolve_git_exe() -> &'static Path {
    static GIT_EXE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    GIT_EXE
        .get_or_init(|| {
            if let Some(path_var) = std::env::var_os("PATH") {
                for dir in std::env::split_paths(&path_var) {
                    let candidate = dir.join("git.exe");
                    if candidate.is_file() {
                        return candidate;
                    }
                }
            }
            let candidates = [
                std::env::var_os("ProgramFiles").map(|p| PathBuf::from(p).join(r"Git\cmd\git.exe")),
                std::env::var_os("ProgramFiles(x86)")
                    .map(|p| PathBuf::from(p).join(r"Git\cmd\git.exe")),
                std::env::var_os("LOCALAPPDATA")
                    .map(|p| PathBuf::from(p).join(r"Programs\Git\cmd\git.exe")),
                std::env::var_os("USERPROFILE")
                    .map(|p| PathBuf::from(p).join(r"scoop\shims\git.exe")),
            ];
            for candidate in candidates.into_iter().flatten() {
                if candidate.is_file() {
                    return candidate;
                }
            }
            PathBuf::from("git")
        })
        .as_path()
}

fn run_git(path: &Path, args: &[&str]) -> Result<Output, GitStatusFetchError> {
    let mut child = Command::new(resolve_git_exe())
        .args(["-c", "core.fsmonitor=false", "-C"])
        .arg(path)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                GitStatusFetchError::GitUnavailable
            } else {
                GitStatusFetchError::Failed
            }
        })?;
    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(GitStatusFetchError::Failed);
    };
    let (sender, receiver) = mpsc::sync_channel(1);
    if thread::Builder::new()
        .name("opentaskbar-git-output".to_owned())
        .spawn(move || {
            let mut output = Vec::new();
            let result = stdout
                .take((MAX_GIT_STATUS_OUTPUT_BYTES + 1) as u64)
                .read_to_end(&mut output)
                .map(|_| output);
            let _ = sender.send(result);
        })
        .is_err()
    {
        let _ = child.kill();
        let _ = child.wait();
        return Err(GitStatusFetchError::Failed);
    }

    let started = Instant::now();
    let mut stdout = None;
    let status = loop {
        match receiver.try_recv() {
            Ok(Ok(output)) if output.len() <= MAX_GIT_STATUS_OUTPUT_BYTES => {
                stdout = Some(output);
            }
            Ok(Ok(_) | Err(_)) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(GitStatusFetchError::Failed);
            }
            Err(TryRecvError::Disconnected) if stdout.is_none() => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(GitStatusFetchError::Failed);
            }
            Err(TryRecvError::Disconnected) => {}
            Err(TryRecvError::Empty) => {}
        }

        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(GitStatusFetchError::Failed);
            }
        }
        if started.elapsed() >= GIT_COMMAND_TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            return Err(GitStatusFetchError::Failed);
        }
        thread::sleep(Duration::from_millis(20));
    };

    let stdout = match stdout {
        Some(output) => output,
        None => receiver
            .recv_timeout(Duration::from_secs(1))
            .map_err(|_| GitStatusFetchError::Failed)?
            .map_err(|_| GitStatusFetchError::Failed)?,
    };
    if stdout.len() > MAX_GIT_STATUS_OUTPUT_BYTES {
        return Err(GitStatusFetchError::Failed);
    }
    Ok(Output {
        status,
        stdout,
        stderr: Vec::new(),
    })
}

fn read_last_commit(root: &Path) -> Result<Option<GitCommitSummary>, GitStatusFetchError> {
    let head = run_git(root, &["rev-parse", "--verify", "HEAD"])?;
    if !head.status.success() {
        return Ok(None);
    }
    let output = run_git(root, &["log", "-1", "--format=%h%x00%s%x00%ct"])?;
    if !output.status.success() || output.stdout.len() > 4096 {
        return Err(GitStatusFetchError::Failed);
    }
    parse_last_commit(&output.stdout)
        .map(Some)
        .ok_or(GitStatusFetchError::Failed)
}

fn parse_git_status(bytes: &[u8]) -> (Option<String>, Option<u32>, Option<u32>, usize) {
    let mut branch = None;
    let mut ahead = None;
    let mut behind = None;
    let mut changed_files = 0;
    for record in bytes.split(|byte| *byte == 0) {
        if record.starts_with(b"# branch.head ") {
            branch = std::str::from_utf8(&record[b"# branch.head ".len()..])
                .ok()
                .filter(|value| !value.is_empty() && *value != "(detached)")
                .map(str::to_owned);
        } else if record.starts_with(b"# branch.ab ") {
            let mut counts = record[b"# branch.ab ".len()..].split(|byte| *byte == b' ');
            ahead = counts
                .next()
                .and_then(|value| std::str::from_utf8(value).ok())
                .and_then(|value| value.strip_prefix('+'))
                .and_then(|value| value.parse().ok());
            behind = counts
                .next()
                .and_then(|value| std::str::from_utf8(value).ok())
                .and_then(|value| value.strip_prefix('-'))
                .and_then(|value| value.parse().ok());
        } else if matches!(record.first(), Some(b'1' | b'2' | b'u' | b'?')) {
            changed_files += 1;
        }
    }
    (branch, ahead, behind, changed_files)
}

fn parse_last_commit(bytes: &[u8]) -> Option<GitCommitSummary> {
    let mut fields = bytes.split(|byte| *byte == 0);
    let short_sha = std::str::from_utf8(fields.next()?).ok()?.trim().to_owned();
    let subject = std::str::from_utf8(fields.next()?).ok()?.trim().to_owned();
    let committed_at_unix = std::str::from_utf8(fields.next()?)
        .ok()?
        .trim()
        .parse()
        .ok()?;
    (!short_sha.is_empty() && !subject.is_empty()).then_some(GitCommitSummary {
        short_sha,
        subject,
        committed_at_unix,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn porcelain_v2_counts_changed_entries_and_reads_branch_sync() {
        let output = b"# branch.oid abcdef\0# branch.head main\0# branch.upstream origin/main\0# branch.ab +2 -1\x001 .M N... 100644 100644 100644 a b file one.rs\x002 R. N... 100644 100644 100644 c d old.rs\0new.rs\0? untracked.txt\0";
        let (branch, ahead, behind, changed) = parse_git_status(output);
        assert_eq!(branch.as_deref(), Some("main"));
        assert_eq!(ahead, Some(2));
        assert_eq!(behind, Some(1));
        assert_eq!(changed, 3);
    }

    #[test]
    fn detached_and_unpublished_branches_have_no_synthetic_tracking_counts() {
        let output = b"# branch.oid abcdef\0# branch.head (detached)\0";
        let (branch, ahead, behind, changed) = parse_git_status(output);
        assert_eq!(branch, None);
        assert_eq!(ahead, None);
        assert_eq!(behind, None);
        assert_eq!(changed, 0);
    }

    #[test]
    fn commit_parser_rejects_missing_or_invalid_fields() {
        assert!(parse_last_commit(b"abcdef\0A commit subject\0not-a-timestamp\n").is_none());
        let commit = parse_last_commit(b"abcdef\0A commit subject\x001700000000").unwrap();
        assert_eq!(commit.short_sha, "abcdef");
        assert_eq!(commit.subject, "A commit subject");
        assert_eq!(commit.committed_at_unix, 1_700_000_000);
    }

    #[test]
    fn invalidating_the_repository_ignores_a_late_worker_result() {
        let mut cache = GitStatusCache {
            repo_path: "C:\\repo".to_owned(),
            loading: true,
            ..GitStatusCache::default()
        };
        let generation = cache.generation;
        clear_git_status_cache(&mut cache);
        let shared = Arc::new(Mutex::new(cache));
        complete_git_status_refresh(
            &shared,
            generation,
            "C:\\repo",
            Ok(GitStatusSnapshot {
                repository_name: "repo".to_owned(),
                branch: Some("main".to_owned()),
                ahead: None,
                behind: None,
                changed_files: 0,
                last_commit: None,
                retrieved_at_unix: 0,
            }),
            Instant::now(),
        );
        let guard = shared.lock().unwrap();
        assert!(guard.snapshot.is_none());
        assert_eq!(guard.state, GitStatusState::Idle);
        assert!(!guard.loading);
        drop(guard);
    }
}
