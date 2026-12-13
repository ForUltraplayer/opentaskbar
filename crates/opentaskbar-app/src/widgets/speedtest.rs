//! NetSpeed multi-stream throughput test: a TCP connect-latency probe, then a
//! download and an upload phase of parallel HTTP streams against Cloudflare or
//! a LibreSpeed server, with cancel / run-again and a collapsible result grid.
//! All network work runs on detached worker threads behind an `AtomicBool`
//! cancellation flag so the dock UI thread never blocks.
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
// Legacy paths assume invariants established by the caller; migration tracked separately.
#![allow(clippy::expect_used)]
// Legacy lint debt in this module; new code must satisfy the workspace lints.
#![allow(clippy::cast_lossless, clippy::single_match_else)]

use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use opentaskbar_core::{i18n as loc, log};

#[cfg(test)]
use crate::design;
use crate::platform::http;
#[cfg(test)]
use crate::ui::flyout::{FlyoutBlock, FlyoutButton};

/// `NetSpeedWidget.StreamCount`.
pub const STREAM_COUNT: usize = 6;
/// Measurement window of each phase (download, then upload).
pub const TEST_WINDOW_MS: u64 = 5_000;
/// TCP connect budget per address of the latency probe; a busy link can take seconds.
const CONNECT_TIMEOUT_MS: u64 = 3_000;
/// Resolved addresses the latency probe tries at most.
const PING_MAX_ADDRESSES: usize = 4;
/// WinHTTP resolve / connect / send / receive budget of one request. Six
/// parallel streams on a busy link can wait seconds for their first bytes.
const REQUEST_TIMEOUT_MS: u32 = 8_000;
/// Bytes asked for per download request. Cloudflare refuses requests of
/// 100 MB and more, so each stream repeats smaller requests until the window ends.
const DOWNLOAD_REQUEST_BYTES: u64 = 25_000_000;
/// Body size of one upload request, written in [`UPLOAD_CHUNK_BYTES`] pieces
/// so a stream stops on time without finishing the body.
const UPLOAD_REQUEST_BYTES: u32 = 25_000_000;
const UPLOAD_CHUNK_BYTES: usize = 64 * 1024;
/// Extra time a stream may spend connecting before it moves any data.
const SETUP_GRACE: Duration = Duration::from_secs(6);
/// Pause before a stream retries a request that got no response.
const RETRY_PAUSE: Duration = Duration::from_millis(500);
/// Widget setting holding the chosen server: absent or `null` is automatic, the
/// string [`CLOUDFLARE_SETTING`] is Cloudflare, an object is a LibreSpeed entry.
pub const NET_SPEED_TEST_SERVER_SETTING: &str = "NetSpeedTestServer";
/// Setting value that picks Cloudflare.
const CLOUDFLARE_SETTING: &str = "cloudflare";
/// Public LibreSpeed server list.
pub const LIBRESPEED_SERVER_LIST_URL: &str = "https://librespeed.org/backend-servers/servers.php";
/// The list is a few KB; anything far larger is not the list.
const SERVER_LIST_MAX_BYTES: usize = 256 * 1024;
#[cfg(test)]
/// NetSpeed flyout click ids owned by the speed test.
pub const SPEEDTEST_START_ID: u32 = 1;
#[cfg(test)]
pub const SPEEDTEST_CANCEL_ID: u32 = 2;
#[cfg(test)]
pub const SPEEDTEST_RUN_AGAIN_ID: u32 = 4;
#[cfg(test)]
pub const SPEEDTEST_SECTION_ID: u32 = 3;
#[cfg(test)]
pub const SPEEDTEST_DETAILS_ID: u32 = 6;
#[cfg(test)]
/// Servers a choice list holds at most (the public list has about two dozen).
const SERVER_PICKER_LIMIT: usize = 64;
/// Connect budget of one ranking attempt. A busy link drops connection
/// requests now and then and resends them only after seconds, so a short
/// attempt that is retried measures the route instead of that wait.
const RANKING_PING_TIMEOUT: Duration = Duration::from_millis(800);
/// Connect attempts per server when ranking the list.
const RANKING_ATTEMPTS: usize = 5;
/// Successful attempts after which a server's ranking stops early.
const RANKING_SAMPLES: usize = 2;
/// Gap between the starts of two servers' probes; a burst of connects all at
/// once loses more of them on a busy link.
const RANKING_STAGGER: Duration = Duration::from_millis(100);

/// Lifecycle of a speed test, mirroring `NetSpeedWidget.SpeedTestState`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpeedTestState {
    #[default]
    Idle,
    MeasuringPing,
    Downloading,
    Uploading,
    Finished,
    Cancelled,
    Failed,
}

impl SpeedTestState {
    pub fn label(self) -> String {
        match self {
            Self::Idle => loc::t("Idle"),
            Self::MeasuringPing => loc::t("SpeedTestTestingPing"),
            Self::Downloading => loc::t("SpeedTestTestingDownload"),
            Self::Uploading => loc::t("SpeedTestTestingUpload"),
            Self::Finished => loc::t("SpeedTestComplete"),
            Self::Cancelled => loc::t("Cancelled"),
            Self::Failed => loc::t("QuickUnavailable"),
        }
    }

    pub fn is_running(self) -> bool {
        matches!(
            self,
            Self::MeasuringPing | Self::Downloading | Self::Uploading
        )
    }

    /// Phases the worker publishes through its shared phase byte.
    fn from_phase(phase: u8) -> Self {
        match phase {
            1 => Self::Downloading,
            2 => Self::Uploading,
            _ => Self::MeasuringPing,
        }
    }
}

/// How a server sizes download requests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ServerKind {
    /// `/__down?bytes=N`.
    Cloudflare,
    /// `garbage.php?ckSize=N` with N in MiB.
    LibreSpeed,
}

/// Where a test runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpeedTestServer {
    pub name: String,
    kind: ServerKind,
    host: String,
    port: u16,
    secure: bool,
    download_path: String,
    upload_path: String,
    /// The LibreSpeed list entry this server came from, saved as the setting.
    entry: Option<serde_json::Value>,
}

impl Default for SpeedTestServer {
    fn default() -> Self {
        Self::cloudflare()
    }
}

impl SpeedTestServer {
    pub fn cloudflare() -> Self {
        Self {
            name: "Cloudflare".to_owned(),
            kind: ServerKind::Cloudflare,
            host: "speed.cloudflare.com".to_owned(),
            port: 443,
            secure: true,
            download_path: "/__down".to_owned(),
            upload_path: "/__up".to_owned(),
            entry: None,
        }
    }

    /// Reads one LibreSpeed list entry (`name`, `server`, `dlURL`, `ulURL`).
    pub fn from_librespeed_entry(entry: &serde_json::Value) -> Option<Self> {
        let text = |key: &str| entry.get(key).and_then(serde_json::Value::as_str);
        let name = text("name")?.trim();
        let base = text("server")?.trim();
        let download = text("dlURL")?.trim();
        let upload = text("ulURL")?.trim();
        if name.is_empty() || download.is_empty() || upload.is_empty() {
            return None;
        }
        // Some entries are protocol-relative (`//host/`).
        let base = if base.starts_with("//") {
            format!("https:{base}")
        } else {
            base.to_owned()
        };
        let (host, port, secure, base_path) = http::parse_url(&base)?;
        if !secure || !is_public_speedtest_host(&host) {
            return None;
        }
        let join = |path: &str| {
            format!(
                "{}/{}",
                base_path.trim_end_matches('/'),
                path.trim_start_matches('/')
            )
        };
        Some(Self {
            name: name.to_owned(),
            kind: ServerKind::LibreSpeed,
            host,
            port,
            secure,
            download_path: join(download),
            upload_path: join(upload),
            entry: Some(serde_json::json!({
                "name": name,
                "server": base,
                "dlURL": download,
                "ulURL": upload,
            })),
        })
    }

    fn download_request(&self) -> String {
        let separator = if self.download_path.contains('?') {
            '&'
        } else {
            '?'
        };
        match self.kind {
            ServerKind::Cloudflare => format!(
                "{}{separator}bytes={DOWNLOAD_REQUEST_BYTES}",
                self.download_path
            ),
            ServerKind::LibreSpeed => format!(
                "{}{separator}ckSize={}",
                self.download_path,
                DOWNLOAD_REQUEST_BYTES / 1_000_000
            ),
        }
    }

    fn http_cfg(&self) -> http::HttpCfg {
        let mut cfg = http::HttpCfg::new("OpenTaskbar/1.0");
        cfg.port = self.port;
        cfg.secure = self.secure;
        cfg.timeouts = [REQUEST_TIMEOUT_MS; 4];
        cfg
    }
}

/// Which server the speed test runs against, as the widget setting stores it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum SpeedTestChoice {
    /// The reachable LibreSpeed server with the lowest ping; Cloudflare when
    /// none of them answers.
    #[default]
    Auto,
    Server(SpeedTestServer),
}

impl SpeedTestChoice {
    #[cfg(test)]
    /// The choice saved in the widget setting; automatic when none or unreadable.
    pub fn from_setting(value: Option<&serde_json::Value>) -> Self {
        match value {
            Some(serde_json::Value::String(text)) if text == CLOUDFLARE_SETTING => {
                Self::Server(SpeedTestServer::cloudflare())
            }
            Some(value) => {
                SpeedTestServer::from_librespeed_entry(value).map_or(Self::Auto, Self::Server)
            }
            None => Self::Auto,
        }
    }

    /// The setting value that selects this choice.
    pub fn setting_value(&self) -> serde_json::Value {
        match self {
            Self::Auto => serde_json::Value::Null,
            Self::Server(server) => server
                .entry
                .clone()
                .unwrap_or_else(|| serde_json::Value::String(CLOUDFLARE_SETTING.to_owned())),
        }
    }

    /// The name the settings picker shows.
    pub fn label(&self) -> String {
        match self {
            Self::Auto => loc::t("SpeedTestServerAuto"),
            Self::Server(server) => server.name.clone(),
        }
    }

    /// [`Self::label`] with the server's ping once `ranked` has one.
    pub fn label_with_ping(&self, ranked: &[RankedServer]) -> String {
        match self {
            Self::Server(server) => match ranked_ping(ranked, server) {
                Some(ms) => format!("{} · {}", server.name, format_ping(Some(ms))),
                None => server.name.clone(),
            },
            Self::Auto => self.label(),
        }
    }

    /// The server a test runs against now; `None` while an automatic choice
    /// still waits for the ranked list.
    pub fn resolve(&self, servers: &SpeedTestServerList) -> Option<SpeedTestServer> {
        match self {
            Self::Server(server) => Some(server.clone()),
            Self::Auto => match servers {
                SpeedTestServerList::NotLoaded | SpeedTestServerList::Loading(_) => None,
                SpeedTestServerList::Loaded(_) | SpeedTestServerList::Failed => Some(
                    servers
                        .best()
                        .cloned()
                        .unwrap_or_else(SpeedTestServer::cloudflare),
                ),
            },
        }
    }
}

/// Parses the LibreSpeed server list, skipping malformed entries.
pub fn parse_librespeed_servers(json: &str) -> Vec<SpeedTestServer> {
    serde_json::from_str::<Vec<serde_json::Value>>(json)
        .map(|entries| {
            entries
                .iter()
                .filter_map(SpeedTestServer::from_librespeed_entry)
                .collect()
        })
        .unwrap_or_default()
}

/// Downloads the LibreSpeed server list. Blocking; call it off the UI thread.
pub fn fetch_librespeed_servers() -> Vec<SpeedTestServer> {
    let Some((host, port, secure, path)) = http::parse_url(LIBRESPEED_SERVER_LIST_URL) else {
        return Vec::new();
    };
    let mut cfg = http::HttpCfg::new("OpenTaskbar/1.0");
    cfg.port = port;
    cfg.secure = secure;
    cfg.timeouts = [5_000, 5_000, 10_000, 10_000];
    cfg.max_response_bytes = Some(SERVER_LIST_MAX_BYTES);
    let mut body = Vec::new();
    let status = http::request(&cfg, &host, &path, "GET", |chunk| {
        body.extend_from_slice(chunk);
    });
    if status != Some(200) {
        return Vec::new();
    }
    parse_librespeed_servers(&String::from_utf8_lossy(&body))
}

/// A LibreSpeed server and how long connecting to it took.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RankedServer {
    pub server: SpeedTestServer,
    pub ping_ms: Option<u32>,
}

/// Measures every server using a bounded worker pool and sorts them closest first;
/// unreachable ones go last. Each probe is a few TCP connects that are closed
/// right away, so ranking the whole list costs a few kilobytes.
pub fn rank_by_ping(servers: Vec<SpeedTestServer>) -> Vec<RankedServer> {
    rank_by_ping_with(servers, ranking_ping)
}

fn rank_by_ping_with(
    servers: Vec<SpeedTestServer>,
    probe: impl Fn(&SpeedTestServer, &AtomicBool) -> Option<u32> + Sync,
) -> Vec<RankedServer> {
    const MAX_PING_WORKERS: usize = 6;
    if servers.is_empty() {
        return Vec::new();
    }
    let cancel = AtomicBool::new(false);
    let next_index = std::sync::atomic::AtomicUsize::new(0);
    let results: Vec<std::sync::Mutex<Option<u32>>> = (0..servers.len())
        .map(|_| std::sync::Mutex::new(None))
        .collect();
    let worker_count = servers.len().min(MAX_PING_WORKERS);
    thread::scope(|scope| {
        for worker_idx in 0..worker_count {
            let cancel = &cancel;
            let next_index = &next_index;
            let servers = &servers;
            let results = &results;
            let probe = &probe;
            scope.spawn(move || {
                thread::sleep(RANKING_STAGGER * worker_idx as u32);
                loop {
                    let idx = next_index.fetch_add(1, Ordering::AcqRel);
                    if idx >= servers.len() {
                        break;
                    }
                    let ping = probe(&servers[idx], cancel);
                    if let Ok(mut slot) = results[idx].lock() {
                        *slot = ping;
                    }
                }
            });
        }
    });
    let mut ranked: Vec<RankedServer> = servers
        .into_iter()
        .zip(results)
        .map(|(server, slot)| RankedServer {
            server,
            ping_ms: slot.into_inner().ok().flatten(),
        })
        .collect();
    ranked.sort_by_key(|entry| entry.ping_ms.unwrap_or(u32::MAX));
    ranked
}

/// Rejects loopback, private, link-local, multicast, unspecified, and local-domain
/// hosts so an untrusted LibreSpeed list or tampered setting cannot trigger SSRF.
fn is_public_speedtest_host(host: &str) -> bool {
    let trimmed = host.trim().trim_matches(|c| c == '[' || c == ']');
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower == "localhost"
        || lower.ends_with(".localhost")
        || lower.strip_suffix(".local").is_some()
        || lower.ends_with(".internal")
        || lower.ends_with(".home.arpa")
    {
        return false;
    }
    if let Ok(ip) = trimmed.parse::<std::net::IpAddr>() {
        return match ip {
            std::net::IpAddr::V4(v4) => {
                !v4.is_private()
                    && !v4.is_loopback()
                    && !v4.is_link_local()
                    && !v4.is_broadcast()
                    && !v4.is_documentation()
                    && !v4.is_unspecified()
                    && !v4.is_multicast()
                    // Reject Carrier-Grade NAT (100.64.0.0/10) as well.
                    && !(v4.octets()[0] == 100 && (v4.octets()[1] & 0b1100_0000) == 64)
            }
            std::net::IpAddr::V6(v6) => {
                !v6.is_loopback()
                    && !v6.is_unspecified()
                    && !v6.is_multicast()
                    // Reject Unique Local (fc00::/7) and Link-Local (fe80::/10).
                    && (v6.segments()[0] & 0xfe00) != 0xfc00
                    && (v6.segments()[0] & 0xffc0) != 0xfe80
            }
        };
    }
    lower.contains('.')
}

/// Fetches the LibreSpeed list and ranks it together with Cloudflare, so every
/// choice can show its ping. Empty when the list could not be fetched.
pub fn fetch_ranked_servers() -> Vec<RankedServer> {
    let mut servers = fetch_librespeed_servers();
    if servers.is_empty() {
        return Vec::new();
    }
    servers.push(SpeedTestServer::cloudflare());
    rank_by_ping(servers)
}

/// The ping of `server` in a ranked list, if it answered.
pub fn ranked_ping(ranked: &[RankedServer], server: &SpeedTestServer) -> Option<u32> {
    ranked
        .iter()
        .find(|entry| entry.server == *server)
        .and_then(|entry| entry.ping_ms)
}

/// The lowest of a few short connect attempts, so one dropped attempt
/// neither hides a server nor ranks it seconds too far.
fn ranking_ping(server: &SpeedTestServer, cancel: &AtomicBool) -> Option<u32> {
    let samples: Vec<u32> = (0..RANKING_ATTEMPTS)
        .filter_map(|_| measure_ping(server, cancel, RANKING_PING_TIMEOUT))
        .take(RANKING_SAMPLES)
        .collect();
    samples.into_iter().min()
}

/// The LibreSpeed servers offered in the NetSpeed flyout, fetched and ranked
/// on a worker the first time they are shown and again after a failure.
#[derive(Default)]
pub enum SpeedTestServerList {
    #[default]
    NotLoaded,
    Loading(Receiver<Vec<RankedServer>>),
    Loaded(Vec<RankedServer>),
    Failed,
}

impl SpeedTestServerList {
    /// Starts fetching unless a list is on its way or loaded with at least
    /// one server that answered; a list where none did is ranked again.
    pub fn request(&mut self) {
        if matches!(self, Self::Loading(_)) || self.best().is_some() {
            return;
        }
        let (sender, receiver) = mpsc::channel();
        let spawned = thread::Builder::new()
            .name("otb-speedtest-servers".to_owned())
            .spawn(move || {
                // A dropped receiver means nobody waits for the list any more.
                let _: Result<(), _> = sender.send(fetch_ranked_servers());
            });
        *self = match spawned {
            Ok(_) => Self::Loading(receiver),
            Err(error) => {
                log::warn(format!(
                    "Speed test server list worker did not start: {error}"
                ));
                Self::Failed
            }
        };
    }

    /// Picks up a finished fetch; returns `true` when the list changed.
    pub fn poll(&mut self) -> bool {
        let Self::Loading(receiver) = self else {
            return false;
        };
        *self = match receiver.try_recv() {
            Ok(servers) if servers.is_empty() => Self::Failed,
            Ok(servers) => Self::Loaded(servers),
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => Self::Failed,
        };
        true
    }

    fn ranked(&self) -> &[RankedServer] {
        match self {
            Self::Loaded(servers) => servers,
            _ => &[],
        }
    }

    /// The closest reachable LibreSpeed server with its ping (Cloudflare is
    /// ranked only to show its ping).
    pub fn best_ranked(&self) -> Option<&RankedServer> {
        self.ranked()
            .iter()
            .find(|entry| entry.ping_ms.is_some() && entry.server.entry.is_some())
    }

    /// The closest reachable server.
    pub fn best(&self) -> Option<&SpeedTestServer> {
        self.best_ranked().map(|entry| &entry.server)
    }
}

#[cfg(test)]
/// Automatic, Cloudflare, the saved server, then `fetched`, each once (the
/// settings picker).
pub fn server_choices(
    current: &SpeedTestChoice,
    fetched: &[SpeedTestServer],
) -> Vec<SpeedTestChoice> {
    let mut choices = vec![
        SpeedTestChoice::Auto,
        SpeedTestChoice::Server(SpeedTestServer::cloudflare()),
    ];
    let fetched = fetched.iter().cloned().map(SpeedTestChoice::Server);
    for choice in std::iter::once(current.clone()).chain(fetched) {
        if !choices.contains(&choice) {
            choices.push(choice);
        }
    }
    choices.truncate(SERVER_PICKER_LIMIT);
    choices
}

#[cfg(test)]
/// How the user has unfolded the speed-test section of an open flyout.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SpeedTestPanel {
    pub open: bool,
    pub details_open: bool,
}

#[cfg(test)]
/// What the NetSpeed flyout shows of the test besides its state and result.
pub struct SpeedTestView<'a> {
    pub panel: SpeedTestPanel,
    /// The saved choice; it is changed in the widget settings.
    pub choice: &'a SpeedTestChoice,
    pub servers: &'a SpeedTestServerList,
    /// A test was asked for and waits for automatic to rank the servers.
    pub waiting: bool,
    pub is_dark: bool,
}

#[cfg(test)]
impl SpeedTestView<'_> {
    /// The server the test uses, as the flyout names it: an automatic choice
    /// names the server it picked once the servers are ranked.
    fn server_text(&self) -> String {
        match (self.choice, self.servers.best_ranked()) {
            (SpeedTestChoice::Auto, Some(best)) => loc::t_fmt(
                "SpeedTestServerAutoPicked",
                &[&format!(
                    "{} · {}",
                    best.server.name,
                    format_ping(best.ping_ms)
                )],
            ),
            (choice, _) => choice.label_with_ping(self.servers.ranked()),
        }
    }
}

/// Result of one completed test run.
#[derive(Clone, Debug, Default)]
pub struct SpeedTestResult {
    pub ping_ms: Option<u32>,
    pub down_bps: u64,
    pub up_bps: u64,
    pub elapsed_ms: u64,
    pub server: String,
}

impl SpeedTestResult {
    pub fn is_success(&self) -> bool {
        self.down_bps > 0
    }
}

struct RunningTest {
    cancel: Arc<AtomicBool>,
    phase: Arc<AtomicU8>,
    handle: JoinHandle<SpeedTestResult>,
}

/// Owns a single in-flight test. `poll()` joins a finished worker and publishes its result.
#[derive(Default)]
pub struct SpeedTestController {
    state: SpeedTestState,
    running: Option<RunningTest>,
    /// Cancelled workers are kept here until `poll()` can reap them; dropping a
    /// `JoinHandle` detaches the thread instead of joining it.
    reaper: Vec<JoinHandle<SpeedTestResult>>,
    result: Option<SpeedTestResult>,
}

impl SpeedTestController {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn state(&self) -> SpeedTestState {
        self.state
    }

    pub fn result(&self) -> Option<&SpeedTestResult> {
        self.result.as_ref()
    }

    /// Starts a fresh test against `server`, cancelling one in flight.
    pub fn start(&mut self, server: SpeedTestServer) {
        self.cancel();
        let cancel = Arc::new(AtomicBool::new(false));
        let phase = Arc::new(AtomicU8::new(0));
        let worker_cancel = Arc::clone(&cancel);
        let worker_phase = Arc::clone(&phase);
        let handle = thread::Builder::new()
            .name("otb-speedtest".to_owned())
            .spawn(move || run_speed_test(&server, &worker_cancel, &worker_phase));
        match handle {
            Ok(handle) => {
                self.running = Some(RunningTest {
                    cancel,
                    phase,
                    handle,
                });
                self.state = SpeedTestState::MeasuringPing;
            }
            Err(_) => {
                // No worker exists, so `poll()` would return early forever.
                self.running = None;
                self.state = SpeedTestState::Failed;
            }
        }
    }

    /// `CancelSpeedTest`: flips the flag; workers check it between chunks and requests.
    pub fn cancel(&mut self) {
        if let Some(run) = self.running.take() {
            run.cancel.store(true, Ordering::Release);
            // Do not join here — the worker may be mid-connect. Keep the handle
            // so `poll()` can reap it without blocking the UI thread.
            self.reaper.push(run.handle);
        }
        if self.state.is_running() {
            self.state = SpeedTestState::Cancelled;
        }
    }

    /// Advances the state machine; returns `true` when a run just ended.
    /// Must be called from the flyout's live tick / timer.
    pub fn poll(&mut self) -> bool {
        // Reap cancelled workers. `is_finished()` guarantees the join cannot block.
        if !self.reaper.is_empty() {
            let mut pending = Vec::with_capacity(self.reaper.len());
            for handle in std::mem::take(&mut self.reaper) {
                if handle.is_finished() {
                    let _ = handle.join();
                } else {
                    pending.push(handle);
                }
            }
            self.reaper = pending;
        }
        let Some(run) = self.running.as_ref() else {
            return false;
        };
        if !run.handle.is_finished() {
            self.state = SpeedTestState::from_phase(run.phase.load(Ordering::Acquire));
            return false;
        }
        let done = self.running.take().expect("checked above");
        self.state = match done.handle.join() {
            _ if done.cancel.load(Ordering::Acquire) => SpeedTestState::Cancelled,
            Ok(result) if result.is_success() => {
                self.result = Some(result);
                SpeedTestState::Finished
            }
            _ => SpeedTestState::Failed,
        };
        true
    }
}

fn run_speed_test(
    server: &SpeedTestServer,
    cancel: &Arc<AtomicBool>,
    phase: &AtomicU8,
) -> SpeedTestResult {
    let started = Instant::now();
    let ping_ms = measure_ping(server, cancel, Duration::from_millis(CONNECT_TIMEOUT_MS));
    let mut result = SpeedTestResult {
        ping_ms,
        server: server.name.clone(),
        ..Default::default()
    };
    if cancel.load(Ordering::Acquire) {
        return result;
    }
    phase.store(1, Ordering::Release);
    result.down_bps = run_phase(server, cancel, download_stream);
    if result.down_bps == 0 || cancel.load(Ordering::Acquire) {
        return result;
    }
    phase.store(2, Ordering::Release);
    result.up_bps = run_phase(server, cancel, upload_stream);
    result.elapsed_ms = (started.elapsed().as_millis() as u64).max(1);
    result
}

/// What one stream moved: bytes between its first data and its end.
#[derive(Clone, Copy, Debug)]
struct StreamSample {
    bytes: u64,
    first: Option<Instant>,
    end: Instant,
}

/// Throughput of streams that ran side by side: all their bytes over the
/// span from the earliest first data to the latest end. Adding per-stream
/// rates instead would count the link twice for streams that ran one after
/// another.
fn combined_rate(samples: &[StreamSample]) -> u64 {
    let moving = samples.iter().filter(|sample| sample.first.is_some());
    let first = moving.clone().filter_map(|sample| sample.first).min();
    let Some(end) = moving.clone().map(|sample| sample.end).max() else {
        return 0;
    };
    stream_rate(moving.map(|sample| sample.bytes).sum(), first, end)
}

/// Runs `stream` on [`STREAM_COUNT`] parallel connections, which together
/// fill a fast link one connection could not, and returns their combined
/// throughput in bytes per second.
fn run_phase(
    server: &SpeedTestServer,
    cancel: &Arc<AtomicBool>,
    stream: fn(&SpeedTestServer, &AtomicBool, Instant) -> StreamSample,
) -> u64 {
    let started = Instant::now();
    let handles: Vec<_> = (0..STREAM_COUNT)
        .filter_map(|idx| {
            let server = server.clone();
            let flag = Arc::clone(cancel);
            thread::Builder::new()
                .name(format!("otb-speed-stream-{idx}"))
                .spawn(move || stream(&server, &flag, started))
                .ok()
        })
        .collect();
    let samples: Vec<StreamSample> = handles
        .into_iter()
        .filter_map(|handle| handle.join().ok())
        .collect();
    combined_rate(&samples)
}

/// When a stream that started moving data at `first` stops: one measurement
/// window later, or at the phase's hard stop when setting up took long.
fn stream_end(phase_start: Instant, first: Option<Instant>) -> Instant {
    let window = Duration::from_millis(TEST_WINDOW_MS);
    let hard_stop = phase_start + window + SETUP_GRACE;
    first.map_or(hard_stop, |first| (first + window).min(hard_stop))
}

/// Bytes per second between a stream's first data and `end`.
fn stream_rate(bytes: u64, first: Option<Instant>, end: Instant) -> u64 {
    let Some(first) = first else {
        return 0;
    };
    let secs = end.saturating_duration_since(first).as_secs_f64().max(0.1);
    (bytes as f64 / secs) as u64
}

/// TCP connect latency in milliseconds (`NetSpeedWidget.MeasurePing`).
/// IPv4 addresses are tried first: on a network whose IPv6 route is broken
/// the first resolved address may never connect while HTTP falls back fine.
fn measure_ping(server: &SpeedTestServer, cancel: &AtomicBool, timeout: Duration) -> Option<u32> {
    let mut addrs: Vec<_> = (server.host.as_str(), server.port)
        .to_socket_addrs()
        .ok()?
        .collect();
    addrs.sort_by_key(std::net::SocketAddr::is_ipv6);
    addrs.into_iter().take(PING_MAX_ADDRESSES).find_map(|addr| {
        if cancel.load(Ordering::Acquire) {
            return None;
        }
        let started = Instant::now();
        let stream = TcpStream::connect_timeout(&addr, timeout).ok()?;
        let ms = started.elapsed().as_millis().min(u32::MAX as u128) as u32;
        drop(stream);
        Some(ms)
    })
}

/// Bytes one stream downloads, timed from its first received byte so a slow
/// connection setup on a busy link does not count as slow transfer.
fn download_stream(
    server: &SpeedTestServer,
    cancel: &AtomicBool,
    phase_start: Instant,
) -> StreamSample {
    let cfg = server.http_cfg();
    let path = server.download_request();
    let mut total = 0u64;
    let mut first = None;
    let mut logged = false;
    while Instant::now() < stream_end(phase_start, first) && !cancel.load(Ordering::Acquire) {
        // An error page's body is not test data: bytes and the start time only
        // count once the request turned out to succeed.
        let mut received = 0u64;
        let mut request_first = first;
        let status = http::request_with_meta(&cfg, &server.host, &path, "GET", false, |chunk| {
            let now = Instant::now();
            let started = *request_first.get_or_insert(now);
            if now >= stream_end(phase_start, Some(started)) || cancel.load(Ordering::Acquire) {
                return false;
            }
            received = received.saturating_add(chunk.len() as u64);
            true
        })
        .map(|(status, _)| status);
        if status.is_some_and(|status| (200..300).contains(&status)) {
            total = total.saturating_add(received);
            first = request_first;
        } else if total > 0 || !retry_after_failure(server, "download", status, &mut logged) {
            break;
        }
    }
    StreamSample {
        bytes: total,
        first,
        end: stream_end(phase_start, first).min(Instant::now()),
    }
}

/// Bytes one stream uploads: request bodies are written in chunks over an
/// open connection, timed from the first chunk.
fn upload_stream(
    server: &SpeedTestServer,
    cancel: &AtomicBool,
    phase_start: Instant,
) -> StreamSample {
    let mut cfg = server.http_cfg();
    cfg.headers.push((
        "Content-Type".to_owned(),
        "application/octet-stream".to_owned(),
    ));
    let chunk = vec![0u8; UPLOAD_CHUNK_BYTES];
    let mut total = 0u64;
    let mut first = None;
    let mut logged = false;
    while Instant::now() < stream_end(phase_start, first) && !cancel.load(Ordering::Acquire) {
        let (written, status) = http::send_streaming(
            &cfg,
            &server.host,
            &server.upload_path,
            "POST",
            UPLOAD_REQUEST_BYTES,
            &chunk,
            || {
                let now = Instant::now();
                let started = *first.get_or_insert(now);
                now < stream_end(phase_start, Some(started)) && !cancel.load(Ordering::Acquire)
            },
        );
        total = total.saturating_add(written);
        if total == 0 {
            if !retry_after_failure(server, "upload", status, &mut logged) {
                break;
            }
            first = None;
            continue;
        }
        // A body cut short at the window's end is the normal way a stream stops.
        if written < u64::from(UPLOAD_REQUEST_BYTES)
            || !status.is_some_and(|status| (200..300).contains(&status))
        {
            break;
        }
    }
    StreamSample {
        bytes: total,
        first,
        end: stream_end(phase_start, first).min(Instant::now()),
    }
}

/// A stream that has not moved data yet tries again after a short pause:
/// on a busy link a first connection can time out while a second gets
/// through. Refusals (HTTP errors) end the stream. The first failure of each
/// stream is logged, so a failed test leaves its reason in the log.
fn retry_after_failure(
    server: &SpeedTestServer,
    phase: &str,
    status: Option<u32>,
    logged: &mut bool,
) -> bool {
    if !*logged {
        *logged = true;
        let reason = status.map_or_else(|| "no response".to_owned(), |code| format!("HTTP {code}"));
        log::warn(format!(
            "Speed test {phase} request to {} failed: {reason}",
            server.host
        ));
    }
    if status.is_some() {
        return false;
    }
    thread::sleep(RETRY_PAUSE);
    true
}

/// Formats throughput in reference style (`Mbit/s` above 1 Mbit, else `kbit/s`).
pub fn format_throughput(bps: u64) -> String {
    let mbit = bps as f64 * 8.0 / 1_000_000.0;
    if mbit >= 1.0 {
        format!(
            "{} Mbit/s",
            crate::widgets::telemetry::culture_number(mbit, 1)
        )
    } else {
        format!(
            "{} kbit/s",
            crate::widgets::telemetry::culture_number(mbit * 1000.0, 0)
        )
    }
}

pub fn format_ping(ping_ms: Option<u32>) -> String {
    ping_ms.map_or("—".to_owned(), |ms| {
        format!("{ms}{}", loc::t("MillisecondsSuffix"))
    })
}

#[cfg(test)]
/// Speed-test section of the NetSpeed flyout. Folded it is one row with the
/// state or the last result; unfolded it adds the server in use, the result
/// with its details, and the start / cancel / run-again button.
pub fn speedtest_blocks(
    state: SpeedTestState,
    result: Option<&SpeedTestResult>,
    view: &SpeedTestView<'_>,
) -> Vec<FlyoutBlock> {
    let pal = design::palette(view.is_dark);
    let summary = match (state, result) {
        (SpeedTestState::Finished, Some(result)) => loc::t_fmt(
            "NetworkAppTraffic",
            &[
                &format_throughput(result.down_bps),
                &format_throughput(result.up_bps),
            ],
        ),
        _ if view.waiting => loc::t("SpeedTestServersLoading"),
        (SpeedTestState::Idle | SpeedTestState::Cancelled, _) => view.server_text(),
        _ => state.label(),
    };
    let mut blocks = vec![FlyoutBlock::GlyphActionRow {
        id: SPEEDTEST_SECTION_ID,
        glyph: 0xEC4A,
        glyph_color: if state == SpeedTestState::Failed {
            pal.danger
        } else {
            pal.accent
        },
        title: loc::t("SpeedTestTitle"),
        subtitle: Some(summary),
        badge: None,
    }];
    if !view.panel.open {
        return blocks;
    }
    // The server is picked in the widget settings; the flyout only names it.
    blocks.push(FlyoutBlock::Note(loc::t_fmt(
        "SpeedTestServerLine",
        &[&view.server_text()],
    )));
    if state == SpeedTestState::Failed {
        blocks.push(FlyoutBlock::Note(loc::t("SpeedTestFailedHint")));
    }
    if let Some(result) = result {
        let throughput = FlyoutBlock::MetricTiles(vec![
            (
                loc::t("SpeedTestDownload"),
                format_throughput(result.down_bps),
            ),
            (loc::t("SpeedTestUpload"), format_throughput(result.up_bps)),
        ]);
        // A finished run already shows both rates in the section's subtitle,
        // so the large tiles wait in the details.
        let finished = state == SpeedTestState::Finished;
        if !finished {
            blocks.push(throughput.clone());
        }
        blocks.push(FlyoutBlock::GlyphActionRow {
            id: SPEEDTEST_DETAILS_ID,
            // Chevron up / down.
            glyph: if view.panel.details_open {
                0xE70E
            } else {
                0xE70D
            },
            glyph_color: pal.text_secondary,
            title: loc::t("SpeedTestDetails"),
            subtitle: None,
            badge: None,
        });
        if view.panel.details_open {
            if finished {
                blocks.push(throughput);
            }
            blocks.push(result_details(result));
        }
    }
    let (action_id, action_key) = match state {
        _ if view.waiting => (SPEEDTEST_CANCEL_ID, "SpeedTestCancel"),
        SpeedTestState::Idle => (SPEEDTEST_START_ID, "Start"),
        SpeedTestState::MeasuringPing | SpeedTestState::Downloading | SpeedTestState::Uploading => {
            (SPEEDTEST_CANCEL_ID, "SpeedTestCancel")
        }
        SpeedTestState::Finished | SpeedTestState::Cancelled | SpeedTestState::Failed => {
            (SPEEDTEST_RUN_AGAIN_ID, "SpeedTestRunAgain")
        }
    };
    blocks.push(FlyoutBlock::ButtonBar(vec![FlyoutButton::new(
        action_id,
        loc::t(action_key),
        true,
    )]));
    blocks
}

#[cfg(test)]
/// Latency and duration of the run.
fn result_details(result: &SpeedTestResult) -> FlyoutBlock {
    FlyoutBlock::MetricTiles(vec![
        (loc::t("SpeedTestPing"), format_ping(result.ping_ms)),
        (
            loc::t("SeekDuration"),
            format!("{:.1}s", result.elapsed_ms as f64 / 1000.0),
        ),
    ])
}

#[cfg(test)]
mod tests;
