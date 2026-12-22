//! Dock side of the per-application network monitor: checks whether the
//! elevated helper is installed, starts it through its task, reads its
//! snapshots and turns them into per-application traffic for the NetSpeed
//! flyout. Every call that may block (task scheduler, UAC prompt) runs on a
//! short-lived worker thread; the poll itself only reads shared memory.

use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use opentaskbar_core::log;
use opentaskbar_platform::net_monitor::setup::{self, SetupAction};
use opentaskbar_platform::net_monitor::{SnapshotReader, build_id};

use opentaskbar_widgets::telemetry::{
    AppIdentity, AppTrafficRow, AppTrafficTracker, TrafficWindow, identify_traffic_process,
};

/// Widget setting that turns the per-application list on.
pub const NET_SPEED_PER_APP_SETTING: &str = "NetSpeedPerAppUsage";
/// How long a started helper may take to publish its first snapshot.
const START_TIMEOUT: Duration = Duration::from_secs(15);
/// Restarts of a helper that went away while the dock was reading it.
const MAX_RESTARTS: u8 = 3;
/// Two polls closer than this (a live flyout tick right after the widget
/// tick) would see the same snapshot and report a zero rate.
const MIN_READ_INTERVAL: Duration = Duration::from_millis(900);

/// What the per-application section of the NetSpeed flyout shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetMonitorStatus {
    /// Not looked at since the widget was enabled.
    Idle,
    /// Looking up the installed helper.
    Checking,
    NotInstalled,
    /// Asked the helper to start; waiting for its first snapshot.
    Starting,
    Running,
    /// The running helper belongs to another OpenTaskbar version.
    NeedsUpdate,
    /// The elevated setup is open (UAC prompt or copying files).
    Configuring(SetupAction),
    /// Installing or starting failed, or the prompt was declined.
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Job {
    Check,
    Start,
    Setup(SetupAction),
    /// Stops the helper and removes it when it is installed; prompts only then.
    Remove,
}

impl Job {
    fn status(self) -> NetMonitorStatus {
        match self {
            Self::Check => NetMonitorStatus::Checking,
            Self::Start => NetMonitorStatus::Starting,
            Self::Setup(action) => NetMonitorStatus::Configuring(action),
            Self::Remove => NetMonitorStatus::Configuring(SetupAction::Uninstall),
        }
    }

    fn run(self) -> JobResult {
        match self {
            Self::Check => JobResult::Installed(setup::is_installed()),
            Self::Start => JobResult::Started(setup::start()),
            Self::Setup(action) => JobResult::Configured(action, setup::request(action)),
            Self::Remove => JobResult::Configured(
                SetupAction::Uninstall,
                !setup::is_installed() || setup::request(SetupAction::Uninstall),
            ),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum JobResult {
    Installed(bool),
    Started(bool),
    Configured(SetupAction, bool),
}

/// What follows a finished job.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Run(Job),
    Settle(NetMonitorStatus),
}

/// `install_if_missing` is set right after the user turned the list on: a
/// missing helper is then installed, which is the one prompt they expect.
fn after_job(result: JobResult, install_if_missing: bool) -> Step {
    match result {
        JobResult::Installed(true) | JobResult::Configured(SetupAction::Install, true) => {
            Step::Run(Job::Start)
        }
        JobResult::Installed(false) | JobResult::Configured(SetupAction::Uninstall, true)
            if install_if_missing =>
        {
            Step::Run(Job::Setup(SetupAction::Install))
        }
        JobResult::Installed(false) | JobResult::Configured(SetupAction::Uninstall, true) => {
            Step::Settle(NetMonitorStatus::NotInstalled)
        }
        // The helper still has to publish its first snapshot.
        JobResult::Started(true) => Step::Settle(NetMonitorStatus::Starting),
        JobResult::Started(false) | JobResult::Configured(SetupAction::Install, false) => {
            Step::Settle(NetMonitorStatus::Failed)
        }
        // Removal was declined or failed: whatever was installed still is.
        JobResult::Configured(SetupAction::Uninstall, false) => Step::Run(Job::Check),
    }
}

/// One completed background read of the helper's section.
struct ReadDone {
    /// False when the helper's instance mutex or its section is gone.
    running: bool,
    /// Build of the decoded snapshot; `None` when no consistent snapshot was read.
    build: Option<u64>,
    samples: Vec<(u32, u64, u64)>,
    /// `identities[i]` belongs to `samples[i]`.
    identities: Vec<AppIdentity>,
}

impl ReadDone {
    fn not_running() -> Self {
        Self {
            running: false,
            build: None,
            samples: Vec::new(),
            identities: Vec::new(),
        }
    }
}

/// Reads the helper's snapshot and resolves every process identity; runs on a
/// short-lived worker so the UI thread never does the per-process
/// `OpenProcess`/`QueryFullProcessImageNameW` lookups. The section is opened
/// per read, so a restarted helper is picked up without a stale mapping.
fn read_helper() -> ReadDone {
    if !setup::is_running() {
        return ReadDone::not_running();
    }
    let Some(mut reader) = SnapshotReader::open() else {
        return ReadDone::not_running();
    };
    let Some(snapshot) = reader.read() else {
        return ReadDone {
            running: true,
            build: None,
            samples: Vec::new(),
            identities: Vec::new(),
        };
    };
    let samples: Vec<(u32, u64, u64)> = snapshot
        .processes
        .iter()
        .map(|process| (process.pid, process.received, process.sent))
        .collect();
    let identities = samples
        .iter()
        .map(|&(pid, _, _)| identify_traffic_process(pid))
        .collect();
    ReadDone {
        running: true,
        build: Some(snapshot.build),
        samples,
        identities,
    }
}

/// Per-application traffic for the NetSpeed flyout.
pub struct NetMonitorClient {
    status: NetMonitorStatus,
    job: Option<Receiver<JobResult>>,
    /// In-flight background read; the tracker is updated when it lands.
    read_job: Option<Receiver<ReadDone>>,
    tracker: AppTrafficTracker,
    start_deadline: Option<Instant>,
    last_read: Option<Instant>,
    restarts: u8,
    window: TrafficWindow,
    /// The per-application setting as of the previous sync; `None` before the
    /// first one, so a setting that was already on never prompts by itself.
    wanted: Option<bool>,
    install_if_missing: bool,
    /// True while a user-initiated `turn_off` uninstall is in flight.
    removing: bool,
}

impl Default for NetMonitorClient {
    fn default() -> Self {
        Self {
            status: NetMonitorStatus::Idle,
            job: None,
            read_job: None,
            tracker: AppTrafficTracker::default(),
            start_deadline: None,
            last_read: None,
            restarts: 0,
            window: TrafficWindow::default(),
            wanted: None,
            install_if_missing: false,
            removing: false,
        }
    }
}

impl NetMonitorClient {
    pub fn status(&self) -> NetMonitorStatus {
        self.status
    }

    pub fn window(&self) -> TrafficWindow {
        self.window
    }

    /// The `limit` busiest applications in the selected window.
    pub fn rows(&self, limit: usize) -> Vec<AppTrafficRow> {
        self.tracker.rows(self.window, limit)
    }

    /// Follows the per-application setting; called on every poll while
    /// NetSpeed is enabled. Turning it on installs a missing helper (one UAC
    /// prompt); turning it off stops the helper and removes it (one more).
    pub fn sync(&mut self, now: Instant, wanted: bool) {
        match (self.wanted.replace(wanted), wanted) {
            (Some(false), true) => self.install_if_missing = true,
            (Some(true), false) => self.turn_off(now),
            _ => {}
        }
        if wanted {
            self.poll(now);
        } else {
            self.finish_job(now);
        }
    }

    /// Advances a monitor the user wants (or inspects from the open NetSpeed
    /// flyout): reads the helper, or follows the background job that installs or starts it.
    pub fn poll(&mut self, now: Instant) {
        self.removing = false;
        if self.status == NetMonitorStatus::Idle {
            self.run(Job::Check, now);
        }
        self.finish_job(now);
        self.finish_read(now);
        if matches!(
            self.status,
            NetMonitorStatus::Starting | NetMonitorStatus::Running
        ) && self
            .last_read
            .is_none_or(|last| now.saturating_duration_since(last) >= MIN_READ_INTERVAL)
        {
            self.read(now);
        }
    }

    /// Installs the helper (one UAC prompt) and starts it.
    pub fn enable(&mut self, now: Instant) {
        self.removing = false;
        if self.job.is_none() {
            self.restarts = 0;
            self.run(Job::Setup(SetupAction::Install), now);
        }
    }

    /// A job still in flight is abandoned: its result no longer matters.
    fn turn_off(&mut self, now: Instant) {
        setup::stop();
        self.job = None;
        self.install_if_missing = false;
        self.removing = true;
        self.restarts = 0;
        self.forget_helper();
        self.run(Job::Remove, now);
    }

    /// The NetSpeed widget was disabled: stop the helper and drop every reading.
    /// A worker that is still running finishes on its own and its result is
    /// discarded with the dropped receiver.
    pub fn release(&mut self) {
        if self.status != NetMonitorStatus::Idle {
            setup::stop();
        }
        *self = Self::default();
    }

    fn forget_helper(&mut self) {
        // A read still in flight is abandoned: its worker drops the snapshot
        // when the receiver is gone.
        self.read_job = None;
        self.tracker = AppTrafficTracker::default();
        self.start_deadline = None;
        self.last_read = None;
    }

    fn run(&mut self, job: Job, now: Instant) {
        let (sender, receiver) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("opentaskbar-net-monitor".to_owned())
            .spawn(move || {
                // A dropped receiver means the widget was disabled meanwhile.
                let _: Result<(), _> = sender.send(job.run());
            });
        if let Err(error) = spawned {
            log::warn(format!("Network monitor worker did not start: {error}"));
            self.status = NetMonitorStatus::Failed;
            return;
        }
        self.job = Some(receiver);
        self.status = job.status();
        if job == Job::Start {
            self.start_deadline = Some(now + START_TIMEOUT);
        }
    }

    fn finish_job(&mut self, now: Instant) {
        let Some(job) = &self.job else {
            return;
        };
        let result = match job.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                self.job = None;
                self.status = NetMonitorStatus::Failed;
                return;
            }
        };
        self.job = None;
        if self.removing {
            // The removal finished; whatever it did, nothing is shown or read.
            self.removing = false;
            self.status = NetMonitorStatus::Idle;
            return;
        }
        let step = after_job(result, self.install_if_missing);
        if step != Step::Run(Job::Check) {
            self.install_if_missing = false;
        }
        match step {
            Step::Run(next) => self.run(next, now),
            Step::Settle(status) => self.status = status,
        }
    }

    /// Starts one background read unless one is already in flight.
    fn read(&mut self, now: Instant) {
        if self.read_job.is_some() {
            return;
        }
        let (sender, receiver) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("opentaskbar-net-read".to_owned())
            .spawn(move || {
                // A dropped receiver means the helper was forgotten meanwhile.
                let _: Result<(), _> = sender.send(read_helper());
            });
        match spawned {
            Ok(_) => self.read_job = Some(receiver),
            Err(error) => {
                log::warn(format!(
                    "Network monitor read worker did not start: {error}"
                ));
                // Keep the widget updating: read on this thread as before.
                let done = read_helper();
                self.apply_read(now, done);
            }
        }
    }

    /// Applies a background read that has landed, if any.
    fn finish_read(&mut self, now: Instant) {
        let Some(job) = &self.read_job else {
            return;
        };
        let done = match job.try_recv() {
            Ok(done) => done,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                self.read_job = None;
                log::warn("Network monitor read worker exited without a result.");
                return;
            }
        };
        self.read_job = None;
        self.apply_read(now, done);
    }

    fn apply_read(&mut self, now: Instant, done: ReadDone) {
        if !done.running {
            self.helper_missing(now);
            return;
        }
        // A section that never decodes was written by a helper speaking another
        // protocol; one that decodes may still come from another version.
        let foreign = match done.build {
            Some(build) => build != build_id(),
            None => self.start_deadline.is_some_and(|at| now >= at),
        };
        if foreign {
            // The outdated helper is of no use; installing the update replaces it.
            setup::stop();
            self.forget_helper();
            self.status = NetMonitorStatus::NeedsUpdate;
            return;
        }
        if done.build.is_none() {
            return;
        }
        self.status = NetMonitorStatus::Running;
        self.start_deadline = None;
        self.last_read = Some(now);
        self.tracker
            .update_with_identities(now, &done.samples, &done.identities);
    }

    fn helper_missing(&mut self, now: Instant) {
        match self.status {
            NetMonitorStatus::Starting
                if self.job.is_none() && self.start_deadline.is_some_and(|at| now >= at) =>
            {
                log::warn("Network monitor did not publish after starting.");
                self.forget_helper();
                self.status = NetMonitorStatus::Failed;
            }
            NetMonitorStatus::Starting => {}
            NetMonitorStatus::Running if self.restarts < MAX_RESTARTS => {
                self.restarts += 1;
                self.run(Job::Start, now);
            }
            NetMonitorStatus::Running => {
                log::warn("Network monitor keeps exiting; not restarting it again.");
                self.forget_helper();
                self.status = NetMonitorStatus::Failed;
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests;
