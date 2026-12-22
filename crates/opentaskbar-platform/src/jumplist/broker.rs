//! Jump-list read broker: bounded cache, pending-request coalescing, and
//! the out-of-process `--jumplist-worker` reader invocation.
//!
//! Extracted from the app crate's `platform::win32` glue; the pure
//! extraction/presentation layer stays in `crate::jumplist`.
// Legacy Win32/pipe FFI glue; new code must satisfy the workspace lints.
#![allow(clippy::undocumented_unsafe_blocks)]
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(clippy::unwrap_used)]

use std::collections::{HashMap, HashSet};
use std::os::windows::io::AsRawHandle;

use opentaskbar_core::i18n as loc;
use std::io::{Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::{
    Condvar, Mutex, OnceLock,
    mpsc::{self, SyncSender},
};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::System::IO::CancelSynchronousIo;
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject,
};

/// One Jump List icon worker at a time across menus. Rapid open/close cannot keep
/// spawning threads when a shell icon lookup is temporarily blocked.
pub static JUMPLIST_ICON_WORKER_ACTIVE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
const JUMPLIST_CACHE_CAPACITY: usize = 8;
const JUMPLIST_READ_TIMEOUT: Duration = Duration::from_secs(3);
/// Maximum time a first-click menu waits for an in-flight Jump List worker
/// before falling back, preventing a cold-cache miss from showing the fallback
/// menu on the first right-click while still keeping the UI responsive.
pub const JUMPLIST_SYNC_WAIT_BUDGET: Duration = Duration::from_millis(600);
const JUMPLIST_RESPONSE_MAX_BYTES: usize = 1024 * 1024;
static JUMPLIST_PIPE_THREADS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

pub struct JumpListCacheEntry {
    list: std::sync::Arc<CachedJumpList>,
    expires_at: Instant,
    last_used: Instant,
    taskbar_generation: usize,
}

pub struct CachedJumpList {
    pub list: crate::jumplist::ApplicationJumpList,
}

impl Drop for CachedJumpList {
    fn drop(&mut self) {
        crate::jumplist::release_session(self.list.session_id);
    }
}

struct JumpListReadRequest {
    key: String,
    window_hwnd: usize,
    shortcut_path: String,
    taskbar_generation: usize,
}

static JUMPLIST_CACHE: OnceLock<Mutex<HashMap<String, JumpListCacheEntry>>> = OnceLock::new();
static JUMPLIST_READ_PENDING: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
static JUMPLIST_READY: OnceLock<Condvar> = OnceLock::new();
static JUMPLIST_READ_BROKER: OnceLock<Mutex<Option<SyncSender<JumpListReadRequest>>>> =
    OnceLock::new();
/// Join handle of the lazily started broker, taken by [`stop_read_broker`].
static JUMPLIST_BROKER_JOIN: Mutex<Option<std::thread::JoinHandle<()>>> = Mutex::new(None);

fn jump_list_cache() -> &'static Mutex<HashMap<String, JumpListCacheEntry>> {
    JUMPLIST_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn jump_list_pending() -> &'static Mutex<HashSet<String>> {
    JUMPLIST_READ_PENDING.get_or_init(|| Mutex::new(HashSet::new()))
}

fn jump_list_ready() -> &'static Condvar {
    JUMPLIST_READY.get_or_init(Condvar::new)
}

pub fn jump_list_key(window_hwnd: usize, shortcut_path: &str, taskbar_generation: usize) -> String {
    format!(
        "{taskbar_generation}:{window_hwnd:016x}:{}",
        shortcut_path.trim().to_lowercase()
    )
}

pub fn cached_jump_list(key: &str) -> Option<std::sync::Arc<CachedJumpList>> {
    let now = Instant::now();
    let (hit, evicted) = {
        let mut cache = jump_list_cache()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let evicted =
            take_stale_jump_lists(&mut cache, crate::live_tray::taskbar_generation(), now);
        let hit = cache.get_mut(key).map(|entry| {
            entry.last_used = now;
            entry.list.clone()
        });
        drop(cache);
        (hit, evicted)
    };
    // Releasing a cached list drops its shell session; do it outside the lock.
    drop(evicted);
    hit
}

fn reserve_jump_list_cache_slot(key: &str) {
    let now = Instant::now();
    let mut evicted = Vec::new();
    {
        let mut cache = jump_list_cache()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        evicted.extend(take_stale_jump_lists(
            &mut cache,
            crate::live_tray::taskbar_generation(),
            now,
        ));
        if cache
            .get(key)
            .is_some_and(|entry| std::sync::Arc::strong_count(&entry.list) == 1)
            && let Some(entry) = cache.remove(key)
        {
            evicted.push(entry);
        }
        while cache.len() >= JUMPLIST_CACHE_CAPACITY {
            let oldest = cache
                .iter()
                .filter(|(_, entry)| std::sync::Arc::strong_count(&entry.list) == 1)
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(key, _)| key.clone());
            let Some(oldest) = oldest else {
                break;
            };
            if let Some(entry) = cache.remove(&oldest) {
                evicted.push(entry);
            }
        }
    }
    // Releasing a cached list drops its shell session; do it outside the lock.
    drop(evicted);
}

/// Removes entries from another taskbar generation or past their expiry and
/// returns them. `CachedJumpList::drop` releases a shell session (locking
/// `SESSIONS`), so callers must drop the returned entries only after releasing
/// the cache lock.
fn take_stale_jump_lists(
    cache: &mut HashMap<String, JumpListCacheEntry>,
    taskbar_generation: usize,
    now: Instant,
) -> Vec<JumpListCacheEntry> {
    let stale: Vec<String> = cache
        .iter()
        .filter(|(_, entry)| {
            entry.taskbar_generation != taskbar_generation || entry.expires_at <= now
        })
        .map(|(key, _)| key.clone())
        .collect();
    stale
        .into_iter()
        .filter_map(|key| cache.remove(&key))
        .collect()
}

fn cache_jump_list(
    key: String,
    taskbar_generation: usize,
    list: crate::jumplist::ApplicationJumpList,
) {
    let now = Instant::now();
    let lifetime = match list.status {
        crate::jumplist::JumpListStatus::Ready | crate::jumplist::JumpListStatus::Empty => {
            Duration::from_secs(30)
        }
        crate::jumplist::JumpListStatus::IdentityUnavailable
        | crate::jumplist::JumpListStatus::Unsupported
        | crate::jumplist::JumpListStatus::Unavailable => Duration::from_secs(5),
    };
    let mut evicted = Vec::new();
    {
        let mut cache = jump_list_cache()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        evicted.extend(take_stale_jump_lists(&mut cache, taskbar_generation, now));
        if let Some(previous) = cache.insert(
            key,
            JumpListCacheEntry {
                list: std::sync::Arc::new(CachedJumpList { list }),
                expires_at: now + lifetime,
                last_used: now,
                taskbar_generation,
            },
        ) {
            evicted.push(previous);
        }
    }
    // Releasing a cached list drops its shell session; do it outside the lock.
    drop(evicted);
}

fn spawn_jump_list_broker() -> Option<SyncSender<JumpListReadRequest>> {
    let (tx, rx) = mpsc::sync_channel::<JumpListReadRequest>(1);
    let join = std::thread::Builder::new()
        .name("opentaskbar-jumplist-broker".into())
        .spawn(move || {
            while let Ok(request) = rx.recv() {
                let _pending = JumpListPendingGuard(request.key.clone());
                let Some(response) = run_jump_list_worker(&request) else {
                    continue;
                };
                if crate::live_tray::taskbar_generation() != request.taskbar_generation {
                    continue;
                }
                if !crate::jumplist::worker_result_is_valid(&response) {
                    continue;
                }
                let mut list = crate::jumplist::adopt_worker_result(&response);
                while list.is_none() {
                    let before = jump_list_cache()
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .len();
                    reserve_jump_list_cache_slot(&request.key);
                    let after = jump_list_cache()
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .len();
                    if after >= before {
                        break;
                    }
                    list = crate::jumplist::adopt_worker_result(&response);
                }
                if let Some(list) = list {
                    reserve_jump_list_cache_slot(&request.key);
                    cache_jump_list(request.key.clone(), request.taskbar_generation, list);
                }
            }
        })
        .ok()?;
    if let Ok(mut slot) = JUMPLIST_BROKER_JOIN.lock() {
        *slot = Some(join);
    }
    Some(tx)
}

fn submit_jump_list_request(request: JumpListReadRequest) -> bool {
    let state = JUMPLIST_READ_BROKER.get_or_init(|| Mutex::new(None));
    let mut broker = state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut request = request;
    for _ in 0..2 {
        if broker.is_none() {
            *broker = spawn_jump_list_broker();
        }
        let Some(sender) = broker.as_ref() else {
            return false;
        };
        match sender.try_send(request) {
            Ok(()) => return true,
            Err(mpsc::TrySendError::Full(_)) => return false,
            Err(mpsc::TrySendError::Disconnected(returned)) => {
                request = returned;
                *broker = None;
            }
        }
    }
    false
}

/// Drops the broker's request sender and joins it within `timeout`. The broker
/// finishes its current request and exits on the closed queue. Idempotent; a
/// later request starts a fresh broker.
pub fn stop_read_broker(timeout: std::time::Duration) -> bool {
    let sender = JUMPLIST_READ_BROKER
        .get()
        .and_then(|state| state.lock().ok().and_then(|mut slot| slot.take()));
    drop(sender);
    let handle = JUMPLIST_BROKER_JOIN
        .lock()
        .ok()
        .and_then(|mut slot| slot.take());
    handle.is_none_or(|handle| opentaskbar_core::threads::join_with_deadline(handle, timeout))
}

struct JumpListPendingGuard(String);

impl Drop for JumpListPendingGuard {
    fn drop(&mut self) {
        jump_list_pending()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.0);
        jump_list_ready().notify_all();
    }
}

fn request_jump_list(
    key: String,
    window_hwnd: usize,
    shortcut_path: &str,
    taskbar_generation: usize,
) {
    if shortcut_path.trim().is_empty() || cached_jump_list(&key).is_some() {
        return;
    }
    {
        let mut pending = jump_list_pending()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !pending.insert(key.clone()) {
            return;
        }
    }
    if !submit_jump_list_request(JumpListReadRequest {
        key: key.clone(),
        window_hwnd,
        shortcut_path: shortcut_path.to_owned(),
        taskbar_generation,
    }) {
        jump_list_pending()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&key);
        jump_list_ready().notify_all();
    }
}

fn wait_for_pending_jump_list(key: &str, budget: Duration) {
    if budget.is_zero() {
        return;
    }
    let deadline = Instant::now() + budget;
    let mut pending = jump_list_pending()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    while pending.contains(key) {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        let (guard, timeout) = jump_list_ready()
            .wait_timeout(pending, remaining)
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        pending = guard;
        if timeout.timed_out() {
            break;
        }
    }
    drop(pending);
}

pub fn resolve_jump_list_bounded(
    key: &str,
    window_hwnd: usize,
    shortcut_path: &str,
    taskbar_generation: usize,
    budget: Duration,
) -> Option<std::sync::Arc<CachedJumpList>> {
    if let Some(list) = cached_jump_list(key) {
        return Some(list);
    }
    if shortcut_path.trim().is_empty() {
        return None;
    }
    request_jump_list(
        key.to_owned(),
        window_hwnd,
        shortcut_path,
        taskbar_generation,
    );
    wait_for_pending_jump_list(key, budget);
    cached_jump_list(key)
}

struct KillOnCloseJob(windows_sys::Win32::Foundation::HANDLE);

impl Drop for KillOnCloseJob {
    fn drop(&mut self) {
        // SAFETY: this job handle was returned by CreateJobObjectW and is owned here.
        unsafe { CloseHandle(self.0) };
    }
}

fn attach_kill_on_close_job(child: &Child) -> Option<KillOnCloseJob> {
    let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    if job.is_null() {
        return None;
    }
    let job = KillOnCloseJob(job);
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    let set = unsafe {
        SetInformationJobObject(
            job.0,
            JobObjectExtendedLimitInformation,
            (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    };
    if set == 0 {
        return None;
    }
    let assigned = unsafe { AssignProcessToJobObject(job.0, child.as_raw_handle().cast()) };
    (assigned != 0).then_some(job)
}

fn stop_child(child: &mut Child, job: KillOnCloseJob) {
    // SAFETY: the job owns this one internal helper process; terminating it does
    // not affect the application or any external process.
    let terminated = unsafe { TerminateJobObject(job.0, 1) } != 0;
    let exited = wait_for_child_exit(child, Duration::from_millis(500));
    // Closing the kill-on-close job terminates any remaining worker descendants,
    // which closes their inherited anonymous-pipe handles before pipe threads stop.
    drop(job);
    if !exited && !wait_for_child_exit(child, Duration::from_millis(500)) {
        opentaskbar_core::log::warn(format!(
            "Jump List helper did not exit after job termination (TerminateJobObject={terminated})"
        ));
    }
}

fn wait_for_child_exit(child: &mut Child, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return true,
            Err(_) => return false,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Ok(None) => return false,
        }
    }
}

fn finish_pipe_thread(thread: std::thread::JoinHandle<()>) {
    if thread.is_finished() {
        let _ = thread.join();
        return;
    }
    // SAFETY: the handle is a live Windows thread handle owned by JoinHandle.
    let cancelled = unsafe { CancelSynchronousIo(thread.as_raw_handle().cast()) } != 0;
    let deadline = Instant::now() + Duration::from_millis(250);
    while !thread.is_finished() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    if thread.is_finished() {
        let _ = thread.join();
    } else {
        opentaskbar_core::log::warn(format!(
            "Jump List pipe worker did not stop after cancellation (CancelSynchronousIo={cancelled})"
        ));
        drop(thread);
    }
}

struct JumpListPipeThreadGuard;

impl Drop for JumpListPipeThreadGuard {
    fn drop(&mut self) {
        JUMPLIST_PIPE_THREADS.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
    }
}

fn run_jump_list_worker(request: &JumpListReadRequest) -> Option<Vec<u8>> {
    let deadline = Instant::now() + JUMPLIST_READ_TIMEOUT;
    let exe = std::env::current_exe().ok()?;
    run_jump_list_worker_at(&exe, request, deadline)
}

fn run_jump_list_worker_at(
    exe: &std::path::Path,
    request: &JumpListReadRequest,
    deadline: Instant,
) -> Option<Vec<u8>> {
    use std::os::windows::process::CommandExt;

    let mut child = Command::new(exe)
        .arg(crate::jumplist::WORKER_ARG)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(0x0800_0000)
        .spawn()
        .ok()?;
    // The worker blocks reading stdin before dispatching shell work, so it
    // cannot create shell descendants before this job assignment completes.
    let Some(job) = attach_kill_on_close_job(&child) else {
        let killed = child.kill().is_ok();
        let reaped = wait_for_child_exit(&mut child, Duration::from_millis(500));
        if !reaped {
            opentaskbar_core::log::warn(format!(
                "Jump List helper could not be assigned to a kill-on-close job (direct kill={killed})"
            ));
        }
        return None;
    };
    let input = if let Ok(input) = serde_json::to_vec(&serde_json::json!({
        "window_hwnd": request.window_hwnd,
        "shortcut_path": request.shortcut_path,
        "language": loc::language(),
    })) {
        input
    } else {
        stop_child(&mut child, job);
        return None;
    };
    let Some(mut stdin) = child.stdin.take() else {
        stop_child(&mut child, job);
        return None;
    };
    let Some(stdout) = child.stdout.take() else {
        stop_child(&mut child, job);
        return None;
    };
    if JUMPLIST_PIPE_THREADS
        .compare_exchange(
            0,
            2,
            std::sync::atomic::Ordering::AcqRel,
            std::sync::atomic::Ordering::Acquire,
        )
        .is_err()
    {
        stop_child(&mut child, job);
        return None;
    }
    let (stdout_tx, stdout_rx) = mpsc::sync_channel(1);
    let reader = std::thread::Builder::new()
        .name("opentaskbar-jumplist-reader".into())
        .spawn(move || {
            let _guard = JumpListPipeThreadGuard;
            let mut bytes = Vec::new();
            let result = stdout
                .take((JUMPLIST_RESPONSE_MAX_BYTES + 1) as u64)
                .read_to_end(&mut bytes)
                .map(|_| bytes);
            let _ = stdout_tx.send(result);
        });
    let Ok(reader) = reader else {
        JUMPLIST_PIPE_THREADS.store(0, std::sync::atomic::Ordering::Release);
        stop_child(&mut child, job);
        return None;
    };
    let (stdin_tx, stdin_rx) = mpsc::sync_channel(1);
    let writer = std::thread::Builder::new()
        .name("opentaskbar-jumplist-writer".into())
        .spawn(move || {
            let _guard = JumpListPipeThreadGuard;
            let result = stdin.write_all(&input).and_then(|()| stdin.flush());
            drop(stdin);
            let _ = stdin_tx.send(result);
        });
    let Ok(writer) = writer else {
        JUMPLIST_PIPE_THREADS.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
        stop_child(&mut child, job);
        finish_pipe_thread(reader);
        return None;
    };
    let remaining = deadline.saturating_duration_since(Instant::now());
    let response = match stdout_rx.recv_timeout(remaining) {
        Ok(Ok(bytes)) if bytes.len() <= JUMPLIST_RESPONSE_MAX_BYTES => Some(bytes),
        _ => None,
    };
    let mut job = Some(job);
    if response.is_none()
        && let Some(job) = job.take()
    {
        stop_child(&mut child, job);
    }
    let mut succeeded = false;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                succeeded = status.success();
                break;
            }
            Err(_) => {
                if let Some(job) = job.take() {
                    stop_child(&mut child, job);
                }
                break;
            }
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Ok(None) => {
                if let Some(job) = job.take() {
                    stop_child(&mut child, job);
                }
                break;
            }
        }
    }
    drop(job);
    finish_pipe_thread(writer);
    let writer_ok = matches!(stdin_rx.try_recv(), Ok(Ok(())));
    finish_pipe_thread(reader);
    response.filter(|_| succeeded && writer_ok)
}

pub fn run_jump_list_worker_for_test(
    exe: &std::path::Path,
    window_hwnd: usize,
    shortcut_path: &str,
) -> Option<Vec<u8>> {
    run_jump_list_worker_at(
        exe,
        &JumpListReadRequest {
            key: String::new(),
            window_hwnd,
            shortcut_path: shortcut_path.to_owned(),
            taskbar_generation: 0,
        },
        Instant::now() + JUMPLIST_READ_TIMEOUT,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jump_list_cache_keys_use_one_captured_taskbar_generation() {
        let first_generation = jump_list_key(42, r"C:\Apps\Browser.lnk", 7);
        let same_generation = jump_list_key(42, r"C:\Apps\Browser.lnk", 7);
        let after_explorer_restart = jump_list_key(42, r"C:\Apps\Browser.lnk", 8);

        assert_eq!(first_generation, same_generation);
        assert_ne!(first_generation, after_explorer_restart);
    }

    #[test]
    fn jump_list_cache_discards_entries_from_an_old_taskbar_generation() {
        use super::{CachedJumpList, JumpListCacheEntry};
        use crate::jumplist::{ApplicationJumpList, JumpListStatus};
        use std::collections::HashMap;
        use std::sync::Arc;
        use std::time::Instant;

        let list = ApplicationJumpList {
            session_id: i64::MAX,
            status: JumpListStatus::Empty,
            groups: Vec::new(),
        };
        let mut cache = HashMap::from([(
            "old-generation".to_owned(),
            JumpListCacheEntry {
                list: Arc::new(CachedJumpList { list }),
                expires_at: Instant::now() + std::time::Duration::from_secs(30),
                last_used: Instant::now(),
                taskbar_generation: 7,
            },
        )]);

        let evicted = take_stale_jump_lists(&mut cache, 8, Instant::now());

        assert!(cache.is_empty());
        assert_eq!(evicted.len(), 1);
        assert_eq!(evicted[0].taskbar_generation, 7);
    }

    #[test]
    fn evicted_jump_lists_drop_after_the_cache_lock_is_released() {
        use crate::jumplist::{ApplicationJumpList, JumpListStatus, lock_sessions};
        use std::sync::mpsc;
        use std::time::{Duration, Instant};

        fn empty_list() -> ApplicationJumpList {
            ApplicationJumpList {
                session_id: i64::MAX,
                status: JumpListStatus::Empty,
                groups: Vec::new(),
            }
        }

        let stale_key = "test-evict-drop-stale".to_owned();
        let fresh_key = "test-evict-drop-fresh".to_owned();
        // Warm the cache with an entry from an older taskbar generation.
        cache_jump_list(stale_key.clone(), 1, empty_list());

        // Hold SESSIONS so the evicted entry's Drop blocks inside release_session.
        let sessions = lock_sessions();
        let (done_tx, done_rx) = mpsc::channel();
        let worker_fresh_key = fresh_key.clone();
        let worker = std::thread::spawn(move || {
            cache_jump_list(worker_fresh_key, 2, empty_list());
            let _ = done_tx.send(());
        });

        // While the evicted entry is still dropping on the worker thread, the
        // cache lock must already be free and the fresh entry visible.
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if let Ok(cache) = jump_list_cache().try_lock()
                && cache.contains_key(&fresh_key)
                && !cache.contains_key(&stale_key)
            {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "the cache lock is still held while an evicted entry is dropping"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(
            done_rx.recv_timeout(Duration::from_millis(50)).is_err(),
            "the worker should still be blocked dropping the evicted entry"
        );

        drop(sessions);
        done_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("worker finishes once SESSIONS is released");
        worker.join().unwrap();
        let fresh = jump_list_cache()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&fresh_key);
        drop(fresh);
    }

    #[test]
    fn wait_for_pending_jump_list_wakes_immediately_when_guard_drops() {
        use super::{JumpListPendingGuard, jump_list_pending, wait_for_pending_jump_list};
        use std::time::{Duration, Instant};

        let key = "test-pending-wake-immediate".to_owned();
        jump_list_pending()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(key.clone());

        let guard_key = key.clone();
        let releaser = std::thread::spawn(move || {
            let _guard = JumpListPendingGuard(guard_key);
            std::thread::sleep(Duration::from_millis(25));
        });

        let started = Instant::now();
        wait_for_pending_jump_list(&key, Duration::from_secs(2));
        let elapsed = started.elapsed();
        let _ = releaser.join();

        assert!(
            elapsed < Duration::from_millis(500),
            "wait_for_pending_jump_list should wake on guard drop, took {elapsed:?}"
        );
        assert!(
            !jump_list_pending()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .contains(&key)
        );
    }

    #[test]
    fn wait_for_pending_jump_list_respects_budget_when_worker_is_slow() {
        use super::{JumpListPendingGuard, jump_list_pending, wait_for_pending_jump_list};
        use std::time::{Duration, Instant};

        let key = "test-pending-budget-cap".to_owned();
        jump_list_pending()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(key.clone());
        let _guard = JumpListPendingGuard(key.clone());

        let started = Instant::now();
        wait_for_pending_jump_list(&key, Duration::from_millis(30));
        let elapsed = started.elapsed();

        assert!(
            elapsed < Duration::from_millis(300),
            "wait_for_pending_jump_list should return promptly when budget expires, took {elapsed:?}"
        );
    }
}
