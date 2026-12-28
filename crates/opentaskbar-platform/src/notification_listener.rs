//! O5: mirrors Windows notifications into the Dynamic Island with a strict RAM budget.
//!
//! Two modes:
//! - [`NotificationMirrorMode::MsixNative`]: packaged (MSIX) builds read Action Center toasts
//!   through `Windows.UI.Notifications.Management.UserNotificationListener` on a lazily spawned,
//!   `AtomicBool`-guarded background worker (only created when
//!   `is_msix_packaged() && settings.island_notifications_enabled()`). [`NotificationMirror::poll_msix`]
//!   drains a bounded `Mutex<VecDeque<IslandNotification>>` with `try_lock` and dispatches at
//!   most one background poll every 2 s while a toast is presenting, backing off to 15 s when
//!   idle, keeping the UI thread strictly O(1) non-blocking.
//! - [`NotificationMirrorMode::ShellAlertFallback`]: portable builds have no package identity,
//!   so `UserNotificationListener` would throw; the dock feeds taskbar flashes /
//!   `EVENT_SYSTEM_ALERT` windows through [`NotificationMirror::push_shell_alert`] instead.
//!
//! Memory bounds: at most [`MAX_NOTIFICATIONS`] mirrored entries, bodies capped at
//! [`MAX_BODY_CHARS`] characters, at most [`SEEN_ID_CAP`] remembered toast IDs, a small cooldown
//! table of hashes, and no retained bitmaps or WinRT objects besides the listener itself.
//!
//! Settings come from the typed `DockSettings` accessors:
//! `island_notifications_enabled`, `island_notifications_duration_ms`,
//! `island_notifications_respect_focus` and `island_notifications_muted_apps`.
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(
    clippy::assigning_clones,
    clippy::duration_suboptimal_units,
    clippy::map_unwrap_or,
    clippy::redundant_closure_for_method_calls,
    clippy::single_match_else
)]

use std::collections::VecDeque;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use opentaskbar_core::settings::DockSettings;
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::Management::{
    UserNotificationListener, UserNotificationListenerAccessStatus,
};
use windows::UI::Notifications::{
    KnownNotificationBindings, NotificationKinds, UserNotification,
    UserNotificationChangedEventArgs,
};

/// Ring-buffer size of mirrored notifications.
pub const MAX_NOTIFICATIONS: usize = 12;
/// Body text cap in characters (including the trailing ellipsis when truncated).
pub const MAX_BODY_CHARS: usize = 200;
/// Upper bound on remembered Action Center toast IDs.
pub const SEEN_ID_CAP: usize = 64;

const MAX_TITLE_CHARS: usize = 120;
const MAX_APP_CHARS: usize = 64;
/// Only the newest toasts of the Action Center list are inspected per poll.
const SCAN_WINDOW: u32 = 32;
/// Text elements read per toast (title + body lines).
const MAX_TEXT_ELEMENTS: u32 = 4;
/// `GetNotificationsAsync` is a cross-process call; never run it more often than this
/// while the island is actively presenting a mirrored toast.
const MSIX_POLL_INTERVAL: Duration = Duration::from_millis(2000);
/// Idle/collapsed backoff: with nothing to present, the island only needs a slow
/// liveness poll, cutting idle WinRT traffic from 30/min to 4/min.
const MSIX_POLL_IDLE_INTERVAL: Duration = Duration::from_secs(15);
/// Idle backoff once `NotificationChanged` drives detection: the event wakes a poll
/// immediately, so the timer is only a safety net for a missed event.
const MSIX_POLL_EVENT_FALLBACK: Duration = Duration::from_secs(60);
/// How old a toast may be on resume and still be shown as a pill.
const RESUME_PILL_WINDOW_SECS: u64 = 5;
/// Identical `(app, title, body)` alerts inside this window are dropped.
const DUPLICATE_COOLDOWN: Duration = Duration::from_secs(10);
const MAX_COOLDOWN_ENTRIES: usize = 16;
/// Seconds between 1601-01-01 (FILETIME epoch) and 1970-01-01.
const FILETIME_UNIX_OFFSET_SECS: i64 = 11_644_473_600;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotificationMirrorMode {
    MsixNative,
    ShellAlertFallback,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IslandNotification {
    pub prayer_reminder: bool,
    /// Mirror-local, monotonically increasing ID.
    pub id: u64,
    pub app_name: String,
    pub title: String,
    pub body: String,
    pub timestamp_unix: u64,
    /// Window to activate on click (`0` for Action Center toasts).
    pub target_hwnd: isize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AccessState {
    Unknown,
    Requested,
    Allowed,
}

/// Raw notification text before filtering and truncation.
#[derive(Debug, Clone, Default)]
struct Candidate {
    app_name: String,
    title: String,
    body: String,
    timestamp_unix: u64,
    target_hwnd: isize,
}

/// Shared lock-free / bounded hand-off state between the UI thread and the lazy MSIX worker.
struct MsixWorkerShared {
    in_flight: AtomicBool,
    fallback_to_shell: AtomicBool,
    /// `NotificationChanged` is registered, so polls are driven by the event.
    event_driven: AtomicBool,
    pending: Mutex<VecDeque<IslandNotification>>,
}

struct MsixWorker {
    tx: Option<Arc<SyncSender<()>>>,
    shared: Arc<MsixWorkerShared>,
    join: Option<std::thread::JoinHandle<()>>,
}

/// Upper bound for confirming the MSIX worker exited when the mirror drops.
/// The worker leaves as soon as its request sender closes; the deadline only
/// covers an in-flight WinRT call.
const MSIX_WORKER_JOIN_TIMEOUT: Duration = Duration::from_millis(500);

impl MsixWorker {
    fn spawn() -> Option<Self> {
        let (tx, rx) = sync_channel::<()>(1);
        let tx = Arc::new(tx);
        let shared = Arc::new(MsixWorkerShared {
            in_flight: AtomicBool::new(false),
            fallback_to_shell: AtomicBool::new(false),
            event_driven: AtomicBool::new(false),
            pending: Mutex::new(VecDeque::new()),
        });
        let worker_shared = Arc::clone(&shared);
        // The event handler only holds a weak sender: dropping the mirror closes the
        // channel and lets the worker exit instead of being kept alive by the handler.
        let wake = Arc::downgrade(&tx);
        let join = std::thread::Builder::new()
            .name("island-notif-msix".to_owned())
            .spawn(move || msix_worker_loop(rx, worker_shared, wake))
            .ok()?;
        Some(Self {
            tx: Some(tx),
            shared,
            join: Some(join),
        })
    }

    /// Dispatches one non-blocking MSIX poll if none is already in flight.
    fn request_poll(&self) {
        if self
            .shared
            .in_flight
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        if self.tx.as_ref().is_none_or(|tx| tx.try_send(()).is_err()) {
            self.shared.in_flight.store(false, Ordering::Release);
        }
    }
}

impl Drop for MsixWorker {
    fn drop(&mut self) {
        // Closing the request sender makes the worker leave its loop.
        drop(self.tx.take());
        if let Some(join) = self.join.take()
            && !opentaskbar_core::threads::join_with_deadline(join, MSIX_WORKER_JOIN_TIMEOUT)
        {
            opentaskbar_core::log::warn(
                "MSIX notification worker did not stop within the teardown deadline; detaching.",
            );
        }
    }
}

pub struct NotificationMirror {
    mode: NotificationMirrorMode,
    worker: Option<MsixWorker>,
    last_msix_poll: Option<Instant>,
    /// When the last toast was accepted; keeps the fast poll cadence while the island
    /// is still presenting it, then backs off to the idle interval.
    last_accept: Option<Instant>,
    /// Toasts created before this go to the history without a pill (set on resume).
    overlay_cutoff_unix: u64,
    recent: VecDeque<IslandNotification>,
    cooldowns: VecDeque<(u64, Instant)>,
    next_id: u64,
}

impl Default for NotificationMirror {
    fn default() -> Self {
        Self::new()
    }
}

impl NotificationMirror {
    /// Cheap constructor: only checks package identity, never touches WinRT or spawns threads.
    pub fn new() -> Self {
        let mode = if Self::is_msix_packaged() {
            NotificationMirrorMode::MsixNative
        } else {
            NotificationMirrorMode::ShellAlertFallback
        };
        Self::with_mode(mode)
    }

    fn with_mode(mode: NotificationMirrorMode) -> Self {
        Self {
            mode,
            worker: None,
            last_msix_poll: None,
            last_accept: None,
            overlay_cutoff_unix: 0,
            recent: VecDeque::new(),
            cooldowns: VecDeque::new(),
            next_id: 1,
        }
    }

    pub fn mode(&self) -> NotificationMirrorMode {
        self.mode
    }

    /// How long a mirrored notification pill stays in the island (`IslandNotificationsDurationMs`).
    pub fn display_duration(settings: &DockSettings) -> Duration {
        Duration::from_millis(u64::from(settings.island_notifications_duration_ms()))
    }

    /// Adaptive `GetNotificationsAsync` cadence: the fast 2 s interval while the
    /// island is actively presenting a mirrored toast, the idle backoff otherwise
    /// (event-driven polls only need the slower safety net).
    pub fn msix_poll_interval(active: bool, event_driven: bool) -> Duration {
        if active {
            MSIX_POLL_INTERVAL
        } else if event_driven {
            MSIX_POLL_EVENT_FALLBACK
        } else {
            MSIX_POLL_IDLE_INTERVAL
        }
    }

    /// True while a mirrored toast is still inside the island's display window.
    fn is_presenting(&self, settings: &DockSettings, now: Instant) -> bool {
        self.last_accept
            .is_some_and(|at| now.saturating_duration_since(at) < Self::display_duration(settings))
    }

    /// True when the process has MSIX package identity (`GetCurrentPackageFullName`).
    pub fn is_msix_packaged() -> bool {
        super::app_identity::is_packaged()
    }

    /// Non-blocking O(1) poll for Action Center toasts (packaged builds only).
    ///
    /// Drains any toasts already collected by the background worker and dispatches at most one
    /// background `GetNotificationsAsync` poll every `MSIX_POLL_INTERVAL`. Never blocks the UI
    /// thread on WinRT `.join()`, and only spawns the worker when
    /// `is_msix_packaged() && settings.island_notifications_enabled()`.
    pub fn poll_msix(
        &mut self,
        settings: &DockSettings,
        focus_active: bool,
    ) -> Option<IslandNotification> {
        if !notifications_enabled(settings) {
            self.release_listener();
            return None;
        }
        if focus_active && respect_focus(settings) {
            // Discard notifications queued during Focus so they do not burst once Focus ends.
            self.discard_worker_pending();
            return None;
        }
        if self.mode != NotificationMirrorMode::MsixNative || !Self::is_msix_packaged() {
            return None;
        }

        let now = Instant::now();
        let newest = self.drain_worker_pending(settings, now);
        if self.mode != NotificationMirrorMode::MsixNative {
            return None;
        }

        // Fast cadence while the island is presenting a toast; idle backoff otherwise.
        let event_driven = self
            .worker
            .as_ref()
            .is_some_and(|worker| worker.shared.event_driven.load(Ordering::Acquire));
        let interval = Self::msix_poll_interval(self.is_presenting(settings, now), event_driven);
        let due = self
            .last_msix_poll
            .is_none_or(|last| now.saturating_duration_since(last) >= interval);
        if due {
            self.last_msix_poll = Some(now);
            if self.worker.is_none() {
                self.worker = MsixWorker::spawn();
            }
            if let Some(worker) = &self.worker {
                worker.request_poll();
            }
        }
        newest
    }

    fn discard_worker_pending(&mut self) {
        if let Some(worker) = &self.worker {
            if worker.shared.fallback_to_shell.load(Ordering::Acquire) {
                self.worker = None;
                self.mode = NotificationMirrorMode::ShellAlertFallback;
                return;
            }
            if let Some(mut queue) = try_lock_pending(&worker.shared.pending) {
                queue.clear();
            }
        }
    }

    fn drain_worker_pending(
        &mut self,
        settings: &DockSettings,
        now: Instant,
    ) -> Option<IslandNotification> {
        let mut fallback = false;
        let mut drained: Vec<IslandNotification> = Vec::new();
        if let Some(worker) = &self.worker {
            if worker.shared.fallback_to_shell.load(Ordering::Acquire) {
                fallback = true;
            } else if let Some(mut queue) = try_lock_pending(&worker.shared.pending) {
                drained.extend(queue.drain(..));
            }
        }
        if fallback {
            self.worker = None;
            self.mode = NotificationMirrorMode::ShellAlertFallback;
            return None;
        }
        let mut newest = None;
        for item in drained {
            let candidate = Candidate {
                app_name: item.app_name,
                title: item.title,
                body: item.body,
                timestamp_unix: item.timestamp_unix,
                target_hwnd: item.target_hwnd,
            };
            let history_only = candidate.timestamp_unix < self.overlay_cutoff_unix;
            let last_accept = self.last_accept;
            if let Some(accepted) = self.accept(candidate, settings, now) {
                if history_only {
                    // Nothing is presented, so the fast poll cadence does not start either.
                    self.last_accept = last_accept;
                } else {
                    newest = Some(accepted);
                }
            }
        }
        newest
    }

    /// Mirrors a flashing / alerting background window (portable mode, or any non-toast alert).
    pub fn push_shell_alert(
        &mut self,
        app_name: String,
        title: String,
        target_hwnd: isize,
        settings: &DockSettings,
        focus_active: bool,
    ) -> Option<IslandNotification> {
        self.push_shell_alert_at(
            app_name,
            title,
            target_hwnd,
            settings,
            focus_active,
            Instant::now(),
        )
    }

    fn push_shell_alert_at(
        &mut self,
        app_name: String,
        title: String,
        target_hwnd: isize,
        settings: &DockSettings,
        focus_active: bool,
        now: Instant,
    ) -> Option<IslandNotification> {
        if !notifications_enabled(settings) || (focus_active && respect_focus(settings)) {
            return None;
        }
        self.accept(
            Candidate {
                app_name,
                title,
                body: String::new(),
                timestamp_unix: unix_now(),
                target_hwnd,
            },
            settings,
            now,
        )
    }

    pub fn recent(&self) -> &VecDeque<IslandNotification> {
        &self.recent
    }

    /// Clears mirrored entries and cooldowns. Seen toast IDs are kept so cleared toasts do not
    /// come back on the next poll.
    pub fn clear(&mut self) {
        self.recent = VecDeque::new();
        self.cooldowns = VecDeque::new();
    }

    /// Session lock / display off. The idle worker and its seen toast IDs stay, so the first
    /// poll after resuming reports what arrived meanwhile instead of taking it as baseline.
    pub fn suspend(&mut self) {
        self.recent = VecDeque::new();
        self.last_msix_poll = None;
    }

    /// Session unlock / display on. Of the toasts that arrived meanwhile, only those from the
    /// last few seconds still get a pill; older ones go to the history alone.
    pub fn resume(&mut self) {
        self.resume_at(unix_now());
    }

    fn resume_at(&mut self, now_unix: u64) {
        self.overlay_cutoff_unix = now_unix.saturating_sub(RESUME_PILL_WINDOW_SECS);
    }

    fn release_listener(&mut self) {
        if self.worker.is_some() || self.last_msix_poll.is_some() || !self.recent.is_empty() {
            let mode = self.mode;
            *self = Self::with_mode(mode);
        }
    }

    /// Shared filter + ring-buffer insert for both modes.
    fn accept(
        &mut self,
        candidate: Candidate,
        settings: &DockSettings,
        now: Instant,
    ) -> Option<IslandNotification> {
        let app_name = truncate_chars(&candidate.app_name, MAX_APP_CHARS);
        let mut title = truncate_chars(&candidate.title, MAX_TITLE_CHARS);
        let body = truncate_chars(&candidate.body, MAX_BODY_CHARS);
        if title.is_empty() {
            if app_name.is_empty() {
                return None;
            }
            title = app_name.clone();
        }
        if is_muted(settings, &app_name) {
            return None;
        }

        self.cooldowns
            .retain(|(_, at)| now.saturating_duration_since(*at) < DUPLICATE_COOLDOWN);
        let key = cooldown_key(&app_name, &title, &body);
        if self.cooldowns.iter().any(|(hash, _)| *hash == key) {
            return None;
        }
        if self.cooldowns.len() >= MAX_COOLDOWN_ENTRIES {
            self.cooldowns.pop_front();
        }
        self.cooldowns.push_back((key, now));

        let notification = IslandNotification {
            prayer_reminder: false,
            id: self.next_id,
            app_name,
            title,
            body,
            timestamp_unix: candidate.timestamp_unix,
            target_hwnd: candidate.target_hwnd,
        };
        self.next_id = self.next_id.wrapping_add(1).max(1);
        self.last_accept = Some(now);
        while self.recent.len() >= MAX_NOTIFICATIONS {
            self.recent.pop_front();
        }
        self.recent.push_back(notification.clone());
        Some(notification)
    }
}

/// Background worker that owns `UserNotificationListener` and runs WinRT `GetNotificationsAsync`
/// strictly off the UI thread. `NotificationChanged` wakes it as toasts arrive; `wake` is weak so
/// the registration can never keep the channel (and this loop) alive. Exits automatically when
/// `NotificationMirror` drops its `SyncSender`.
fn msix_worker_loop(
    rx: Receiver<()>,
    shared: Arc<MsixWorkerShared>,
    wake: std::sync::Weak<SyncSender<()>>,
) {
    struct InFlightReset<'a>(&'a AtomicBool);
    impl Drop for InFlightReset<'_> {
        fn drop(&mut self) {
            self.0.store(false, Ordering::Release);
        }
    }

    // This is a plain std thread, so it starts without a COM apartment. WinRT
    // activation (`UserNotificationListener::Current`) fails with
    // CO_E_NOTINITIALIZED without one, which used to trip the permanent shell
    // fallback before a single toast could be read.
    let Some(_apartment) = crate::com::ComApartment::mta() else {
        shared.fallback_to_shell.store(true, Ordering::Release);
        return;
    };

    let mut listener: Option<UserNotificationListener> = None;
    let mut access = AccessState::Unknown;
    let mut seen_ids: VecDeque<u32> = VecDeque::new();
    let mut msix_seeded = false;

    while rx.recv().is_ok() {
        let _guard = InFlightReset(&shared.in_flight);

        if listener.is_none() {
            match UserNotificationListener::Current() {
                Ok(current) => listener = Some(current),
                Err(_) => {
                    shared.fallback_to_shell.store(true, Ordering::Release);
                    return;
                }
            }
        }
        let Some(active_listener) = listener.as_ref() else {
            return;
        };

        if access != AccessState::Allowed {
            match active_listener.GetAccessStatus() {
                Ok(status) if status == UserNotificationListenerAccessStatus::Allowed => {
                    access = AccessState::Allowed;
                }
                Ok(status) if status == UserNotificationListenerAccessStatus::Unspecified => {
                    if access == AccessState::Unknown {
                        access = AccessState::Requested;
                        let _ = active_listener.RequestAccessAsync();
                    }
                    continue;
                }
                _ => {
                    shared.fallback_to_shell.store(true, Ordering::Release);
                    return;
                }
            }
        }

        // The listener reports new toasts; the handler only wakes this loop. One
        // registration is kept for the listener's lifetime (the token is not needed).
        if !shared.event_driven.load(Ordering::Acquire) {
            let wake = wake.clone();
            let handler = TypedEventHandler::<
                UserNotificationListener,
                UserNotificationChangedEventArgs,
            >::new(move |_, _| {
                if let Some(tx) = wake.upgrade() {
                    // A full queue already has a poll waiting.
                    let _ = tx.try_send(());
                }
                Ok(())
            });
            if active_listener.NotificationChanged(&handler).is_ok() {
                shared.event_driven.store(true, Ordering::Release);
            }
        }

        let Ok(op) = active_listener.GetNotificationsAsync(NotificationKinds::Toast) else {
            continue;
        };
        let Ok(list) = op.join() else {
            continue;
        };
        let Ok(size) = list.Size() else {
            continue;
        };

        let mut window: Vec<(u32, UserNotification)> = Vec::new();
        for index in size.saturating_sub(SCAN_WINDOW)..size {
            if let Ok(item) = list.GetAt(index)
                && let Ok(id) = item.Id()
            {
                window.push((id, item));
            }
        }
        drop(list);

        seen_ids.retain(|seen| window.iter().any(|(id, _)| id == seen));
        if !msix_seeded {
            msix_seeded = true;
            for (id, _) in &window {
                remember_seen_id(&mut seen_ids, *id);
            }
            continue;
        }

        let mut fresh: Vec<Candidate> = Vec::new();
        for (id, item) in &window {
            if seen_ids.contains(id) {
                continue;
            }
            remember_seen_id(&mut seen_ids, *id);
            if let Some(candidate) = read_toast(item) {
                fresh.push(candidate);
            }
        }
        if fresh.is_empty() {
            continue;
        }
        fresh.sort_by_key(|candidate| candidate.timestamp_unix);

        let mut queue = shared
            .pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for candidate in fresh {
            while queue.len() >= MAX_NOTIFICATIONS {
                queue.pop_front();
            }
            queue.push_back(IslandNotification {
                prayer_reminder: false,
                id: 0,
                app_name: candidate.app_name,
                title: candidate.title,
                body: candidate.body,
                timestamp_unix: candidate.timestamp_unix,
                target_hwnd: 0,
            });
        }
    }
}

/// Non-blocking lock of the hand-off queue that recovers from a poisoned mutex (the queue only
/// ever holds whole items, so the data is still consistent); `None` only when contended.
fn try_lock_pending(
    pending: &Mutex<VecDeque<IslandNotification>>,
) -> Option<std::sync::MutexGuard<'_, VecDeque<IslandNotification>>> {
    match pending.try_lock() {
        Ok(guard) => Some(guard),
        Err(std::sync::TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
        Err(std::sync::TryLockError::WouldBlock) => None,
    }
}

fn remember_seen_id(seen_ids: &mut VecDeque<u32>, id: u32) {
    if seen_ids.contains(&id) {
        return;
    }
    // Evict oldest-first: clearing wholesale would make every toast still
    // in the Action Center window look new again on the next poll.
    while seen_ids.len() >= SEEN_ID_CAP {
        seen_ids.pop_front();
    }
    seen_ids.push_back(id);
}

fn notifications_enabled(settings: &DockSettings) -> bool {
    settings.island_notifications_enabled()
}

fn respect_focus(settings: &DockSettings) -> bool {
    settings.island_notifications_respect_focus()
}

/// Case-insensitive match against `IslandNotificationsMutedApps`.
fn is_muted(settings: &DockSettings, app_name: &str) -> bool {
    let app = app_name.trim();
    if app.is_empty() {
        return false;
    }
    let app = app.to_lowercase();
    settings
        .island_notifications_muted_apps()
        .iter()
        .any(|entry| entry.to_lowercase() == app)
}

fn cooldown_key(app: &str, title: &str, body: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    app.to_lowercase().hash(&mut hasher);
    title.to_lowercase().hash(&mut hasher);
    body.hash(&mut hasher);
    hasher.finish()
}

fn truncate_chars(text: &str, max: usize) -> String {
    let text = text.trim();
    if opentaskbar_core::text::grapheme_count(text) <= max {
        return text.to_owned();
    }
    let mut out =
        opentaskbar_core::text::truncate_graphemes(text, max.saturating_sub(1)).to_owned();
    out.push('\u{2026}');
    out
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// WinRT `DateTime` (100 ns ticks since 1601) to Unix seconds.
fn filetime_ticks_to_unix(ticks: i64) -> u64 {
    let secs = ticks / 10_000_000 - FILETIME_UNIX_OFFSET_SECS;
    u64::try_from(secs).unwrap_or(0)
}

/// Reads app name and `ToastGeneric` text lines; never touches images or logos.
fn read_toast(item: &UserNotification) -> Option<Candidate> {
    let app_name = item
        .AppInfo()
        .and_then(|info| info.DisplayInfo())
        .and_then(|display| display.DisplayName())
        .map(|name| truncate_chars(&name.to_string_lossy(), MAX_APP_CHARS))
        .unwrap_or_default();
    let timestamp_unix = item
        .CreationTime()
        .map(|time| filetime_ticks_to_unix(time.UniversalTime))
        .unwrap_or_else(|_| unix_now());
    let binding = item
        .Notification()
        .ok()?
        .Visual()
        .ok()?
        .GetBinding(&KnownNotificationBindings::ToastGeneric().ok()?)
        .ok()?;
    let texts = binding.GetTextElements().ok()?;
    let count = texts.Size().unwrap_or(0).min(MAX_TEXT_ELEMENTS);
    let mut title = String::new();
    let mut body = String::new();
    for index in 0..count {
        let Some(line) = texts
            .GetAt(index)
            .and_then(|element| element.Text())
            .ok()
            .map(|text| truncate_chars(&text.to_string_lossy(), MAX_BODY_CHARS))
        else {
            continue;
        };
        if line.is_empty() {
            continue;
        }
        if title.is_empty() {
            title = line;
        } else if body.chars().count() < MAX_BODY_CHARS {
            if !body.is_empty() {
                body.push(' ');
            }
            body.push_str(&line);
        }
    }
    Some(Candidate {
        app_name,
        title,
        body,
        timestamp_unix,
        target_hwnd: 0,
    })
}

#[cfg(test)]
#[path = "../tests/unit/notification_listener_tests.rs"]
mod tests;
