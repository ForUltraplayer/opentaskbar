//! Single WinHTTP request core shared by update, geolocation and OAuth flows.
//!
//! Callers used to hand-write the same open → connect → request → send → read
//! chain with subtly different proxy/timeout/User-Agent/body-limit settings.
//! [`HttpCfg`] carries those differences as explicit parameters so behaviour
//! stays exactly as before while the unsafe handle plumbing lives in one place.
#![allow(clippy::ref_as_ptr)]
#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(clippy::format_collect, clippy::semicolon_if_nothing_returned)]

use std::collections::HashMap;
use std::io::{Read, Write};
use std::mem::size_of;
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::{LazyLock, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use windows_sys::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
    WINHTTP_ADDREQ_FLAG_ADD, WINHTTP_ADDREQ_FLAG_REPLACE, WINHTTP_DECOMPRESSION_FLAG_GZIP,
    WINHTTP_FLAG_SECURE, WINHTTP_OPTION_DECOMPRESSION, WINHTTP_OPTION_REDIRECT_POLICY,
    WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP, WINHTTP_OPTION_REDIRECT_POLICY_NEVER,
    WINHTTP_QUERY_ETAG, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_LAST_MODIFIED,
    WINHTTP_QUERY_LOCATION, WINHTTP_QUERY_RETRY_AFTER, WINHTTP_QUERY_STATUS_CODE,
    WinHttpAddRequestHeaders, WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
    WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
    WinHttpSendRequest, WinHttpSetOption, WinHttpSetTimeouts,
};

use super::win32_helpers::wide;

/// WinHTTP proxy mode. Different callers historically used different modes;
/// keep the choice visible instead of hard-coding one in the core.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Proxy {
    Automatic,
    Default,
}

/// Configuration for one HTTPS request.
#[derive(Clone, Debug)]
pub struct HttpCfg {
    pub agent: String,
    pub proxy: Proxy,
    /// resolve, connect, send, receive timeouts in milliseconds
    pub timeouts: [u32; 4],
    pub port: u16,
    pub secure: bool,
    pub follow_redirects: bool,
    /// `name: value` headers added with `WinHttpAddRequestHeaders`
    pub headers: Vec<(String, String)>,
    /// raw request body (POST/PUT), empty for GET
    pub body: Vec<u8>,
    /// stops reading after this many response bytes; `None` means unbounded
    pub max_response_bytes: Option<usize>,
}

impl HttpCfg {
    /// Sensible defaults for an HTTPS GET with the shared User-Agent.
    pub fn new(agent: impl AsRef<str>) -> Self {
        Self {
            agent: agent.as_ref().to_owned(),
            proxy: Proxy::Automatic,
            timeouts: [5_000, 5_000, 300_000, 300_000],
            port: 443,
            secure: true,
            follow_redirects: true,
            headers: Vec::new(),
            body: Vec::new(),
            max_response_bytes: None,
        }
    }

    /// Five-minute send/receive budget used by the update downloader.
    pub fn download() -> Self {
        Self::new(concat!("OpenTaskbar/", env!("CARGO_PKG_VERSION")))
    }
}

// --- Conditional requests -------------------------------------------------

/// The revalidation store is bounded: at most this many entries, this many
/// bytes per body and this many bytes in total.
const CONDITIONAL_MAX_ENTRIES: usize = 32;
const CONDITIONAL_MAX_BODY_BYTES: usize = 1024 * 1024;
const CONDITIONAL_MAX_TOTAL_BYTES: usize = 4 * 1024 * 1024;

/// Validators and full body remembered for one request key.
struct ConditionalEntry {
    etag: Option<String>,
    last_modified: Option<String>,
    body: Vec<u8>,
    /// Recency stamp used to evict the least recently used entry.
    used: u64,
}

/// Process-wide `(request key -> last full response)` store, shared by every
/// caller so repeated polls of the same resource can be answered with
/// `304 Not Modified` instead of a fresh body.
#[derive(Default)]
struct ConditionalCache {
    entries: HashMap<String, ConditionalEntry>,
    total_bytes: usize,
    tick: u64,
}

static CONDITIONAL_CACHE: LazyLock<Mutex<ConditionalCache>> =
    LazyLock::new(|| Mutex::new(ConditionalCache::default()));

fn conditional_cache() -> MutexGuard<'static, ConditionalCache> {
    CONDITIONAL_CACHE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

impl ConditionalCache {
    /// Validators stored for `key`, refreshing its recency.
    fn validators(&mut self, key: &str) -> Option<(Option<String>, Option<String>)> {
        self.tick += 1;
        let tick = self.tick;
        let entry = self.entries.get_mut(key)?;
        entry.used = tick;
        Some((entry.etag.clone(), entry.last_modified.clone()))
    }

    /// Body stored for `key`, refreshing its recency.
    fn body(&mut self, key: &str) -> Option<Vec<u8>> {
        self.tick += 1;
        let tick = self.tick;
        let entry = self.entries.get_mut(key)?;
        entry.used = tick;
        Some(entry.body.clone())
    }

    /// Replaces the entry for `key` with a fresh 200 response. A response
    /// without a validator or larger than the body limit only drops the old
    /// entry: stale validators must never revalidate a body we no longer keep.
    fn store(
        &mut self,
        key: String,
        etag: Option<String>,
        last_modified: Option<String>,
        body: Vec<u8>,
    ) {
        self.remove(&key);
        if (etag.is_none() && last_modified.is_none()) || body.len() > CONDITIONAL_MAX_BODY_BYTES {
            return;
        }
        self.tick += 1;
        self.total_bytes += body.len();
        self.entries.insert(
            key,
            ConditionalEntry {
                etag,
                last_modified,
                body,
                used: self.tick,
            },
        );
        while self.entries.len() > CONDITIONAL_MAX_ENTRIES
            || self.total_bytes > CONDITIONAL_MAX_TOTAL_BYTES
        {
            let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.used)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            self.remove(&oldest);
        }
    }

    fn remove(&mut self, key: &str) {
        if let Some(entry) = self.entries.remove(key) {
            self.total_bytes = self.total_bytes.saturating_sub(entry.body.len());
        }
    }
}

fn fnv1a(mut hash: u64, bytes: &[u8]) -> u64 {
    for &byte in bytes {
        hash = (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Cache key of a request that may be conditionally revalidated: only
/// body-less GETs qualify. The URL is combined with a fingerprint of the
/// agent and caller headers, so requests carrying different credentials never
/// share a cached body.
fn conditional_key(cfg: &HttpCfg, host: &str, path: &str, method: &str) -> Option<String> {
    if !method.eq_ignore_ascii_case("GET") || !cfg.body.is_empty() {
        return None;
    }
    let mut fingerprint = fnv1a(0xcbf2_9ce4_8422_2325, cfg.agent.as_bytes());
    for (name, value) in &cfg.headers {
        fingerprint = fnv1a(fingerprint, name.as_bytes());
        fingerprint = fnv1a(fingerprint, b": ");
        fingerprint = fnv1a(fingerprint, value.as_bytes());
        fingerprint = fnv1a(fingerprint, b"\n");
    }
    let scheme = if cfg.secure { "https" } else { "http" };
    Some(format!(
        "{scheme}://{host}:{}{path} {fingerprint:016x}",
        cfg.port
    ))
}

/// `If-None-Match` / `If-Modified-Since` headers for a cached request key.
fn conditional_headers(key: &str) -> Vec<(String, String)> {
    let Some((etag, last_modified)) = conditional_cache().validators(key) else {
        return Vec::new();
    };
    let mut headers = Vec::new();
    if let Some(etag) = etag {
        headers.push(("If-None-Match".to_owned(), etag));
    }
    if let Some(last_modified) = last_modified {
        headers.push(("If-Modified-Since".to_owned(), last_modified));
    }
    headers
}

/// Streams the cached body for `key` into `sink`, honouring the caller's byte
/// cap. Returns `false` when no body is cached, so the caller can keep the
/// original `304` status.
fn replay_cached_body<F: FnMut(&[u8]) -> bool>(
    key: &str,
    limit: Option<usize>,
    sink: &mut F,
) -> bool {
    let Some(body) = conditional_cache().body(key) else {
        return false;
    };
    if let Some(limit) = limit
        && body.len() > limit
    {
        return false;
    }
    for chunk in body.chunks(64 * 1024) {
        if !sink(chunk) {
            break;
        }
    }
    true
}

/// Splits an absolute URL into `(host, port, secure, resource)`.
/// A bare `https://host` maps to resource `"/"`.
pub fn parse_url(url: &str) -> Option<(String, u16, bool, String)> {
    let (scheme, rest) = url.split_once("://")?;
    let secure = scheme.eq_ignore_ascii_case("https");
    let (authority, resource) = rest
        .split_once('/')
        .map(|(host, path)| (host, format!("/{path}")))
        .unwrap_or((rest, "/".to_owned()));
    let (host, explicit_port) = match authority.rsplit_once(':') {
        Some((host, port)) => (host, port.parse::<u16>().ok()),
        None => (authority, None),
    };
    if host.is_empty() {
        return None;
    }
    Some((
        host.to_owned(),
        explicit_port.unwrap_or(if secure { 443 } else { 80 }),
        secure,
        resource,
    ))
}

/// Performs one synchronous request, feeding every received chunk to `sink`.
/// Returns the HTTP status code when the request was sent successfully.
pub fn request<F: FnMut(&[u8])>(
    cfg: &HttpCfg,
    host: &str,
    path: &str,
    method: &str,
    mut sink: F,
) -> Option<u32> {
    request_with_meta(cfg, host, path, method, false, |chunk| {
        sink(chunk);
        true
    })
    .map(|(status, _)| status)
}

/// Parses a textual `Retry-After` header value in seconds.
pub fn parse_retry_after(value: &str) -> Option<u32> {
    let value = value.trim();
    if value.is_empty() || value.len() > 10 {
        return None;
    }
    value.parse::<u32>().ok().filter(|&secs| secs > 0)
}

/// Synchronous WinHTTP request with optional `Retry-After` reading and early-stop streaming
/// (returning `false` from `sink` stops reading immediately).
///
/// Body-less GETs are revalidated against a bounded process-wide cache: the last
/// `ETag`/`Last-Modified` is sent back as `If-None-Match`/`If-Modified-Since`, and a
/// `304 Not Modified` replays the cached body and is reported as `200 OK`, so callers
/// keep their data instead of treating the poll as a failure.
pub fn request_with_meta<F: FnMut(&[u8]) -> bool>(
    cfg: &HttpCfg,
    host: &str,
    path: &str,
    method: &str,
    read_retry_after: bool,
    sink: F,
) -> Option<(u32, Option<u32>)> {
    request_inner(cfg, host, path, method, read_retry_after, false, sink)
        .map(|(status, retry, _)| (status, retry))
}

/// Read a redirect location without following it or caching its signed URL.
pub fn request_with_location<F: FnMut(&[u8]) -> bool>(
    cfg: &HttpCfg,
    host: &str,
    path: &str,
    sink: F,
) -> Option<(u32, Option<String>)> {
    if cfg.follow_redirects {
        return None;
    }
    request_inner(cfg, host, path, "GET", false, true, sink)
        .map(|(status, _, location)| (status, location))
}

fn request_inner<F: FnMut(&[u8]) -> bool>(
    cfg: &HttpCfg,
    host: &str,
    path: &str,
    method: &str,
    read_retry_after: bool,
    read_location: bool,
    mut sink: F,
) -> Option<(u32, Option<u32>, Option<String>)> {
    let cache_key = if read_location {
        None
    } else {
        conditional_key(cfg, host, path, method)
    };
    let conditional = cache_key
        .as_deref()
        .map(conditional_headers)
        .unwrap_or_default();
    let handles = open_request(cfg, host, path, method, &conditional)?;
    let request = handles.request;
    unsafe {
        let body_ptr = if cfg.body.is_empty() {
            std::ptr::null()
        } else {
            cfg.body.as_ptr().cast()
        };
        let body_len = cfg.body.len() as u32;
        let sent = WinHttpSendRequest(
            request,
            std::ptr::null(),
            0,
            body_ptr,
            body_len,
            body_len,
            0,
        ) != 0
            && WinHttpReceiveResponse(request, std::ptr::null_mut()) != 0;
        if sent {
            let mut status = 0u32;
            let mut status_size = size_of::<u32>() as u32;
            WinHttpQueryHeaders(
                request,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                std::ptr::null(),
                (&mut status as *mut u32).cast(),
                &mut status_size,
                std::ptr::null_mut(),
            );
            if read_location && (300..400).contains(&status) {
                return Some((status, None, response_location(&handles)));
            }
            let retry_after = if read_retry_after {
                let mut retry = 0u32;
                let mut retry_sz = size_of::<u32>() as u32;
                if WinHttpQueryHeaders(
                    request,
                    WINHTTP_QUERY_RETRY_AFTER | WINHTTP_QUERY_FLAG_NUMBER,
                    std::ptr::null(),
                    (&mut retry as *mut u32).cast(),
                    &mut retry_sz,
                    std::ptr::null_mut(),
                ) != 0
                    && retry > 0
                {
                    Some(retry)
                } else {
                    let mut text = [0u16; 32];
                    let mut text_sz = std::mem::size_of_val(&text) as u32;
                    (WinHttpQueryHeaders(
                        request,
                        WINHTTP_QUERY_RETRY_AFTER,
                        std::ptr::null(),
                        text.as_mut_ptr().cast(),
                        &mut text_sz,
                        std::ptr::null_mut(),
                    ) != 0)
                        .then(|| {
                            let len = ((text_sz as usize) / size_of::<u16>()).min(text.len());
                            String::from_utf16_lossy(&text[..len])
                        })
                        .and_then(|value| parse_retry_after(&value))
                }
            } else {
                None
            };
            let received_status = status;
            let (etag, last_modified) = if cache_key.is_some() {
                (
                    response_header_text(&handles, WINHTTP_QUERY_ETAG),
                    response_header_text(&handles, WINHTTP_QUERY_LAST_MODIFIED),
                )
            } else {
                (None, None)
            };
            let mut total = 0usize;
            let mut read_failed = false;
            let mut buffer = Vec::new();
            let mut captured = cache_key.as_ref().map(|_| Vec::new());
            'read: loop {
                let mut available = 0u32;
                if WinHttpQueryDataAvailable(request, &mut available) == 0 {
                    read_failed = true;
                    captured = None;
                    break 'read;
                }
                if available == 0 {
                    break;
                }
                let to_read = (available as usize).min(64 * 1024);
                if let Some(limit) = cfg.max_response_bytes
                    && total.saturating_add(to_read) > limit
                {
                    // The cap exists so callers never parse a partial body: a
                    // response that does not fit is a transport failure, not
                    // data that happens to miss its tail.
                    read_failed = true;
                    captured = None;
                    break 'read;
                }
                buffer.resize(to_read, 0);
                let mut read = 0u32;
                if WinHttpReadData(
                    request,
                    buffer.as_mut_ptr().cast(),
                    to_read as u32,
                    &mut read,
                ) == 0
                {
                    read_failed = true;
                    captured = None;
                    break 'read;
                }
                if read == 0 {
                    break;
                }
                total = total.saturating_add(read as usize);
                if let Some(body) = &mut captured {
                    if body.len().saturating_add(read as usize) > CONDITIONAL_MAX_BODY_BYTES {
                        captured = None;
                    } else {
                        body.extend_from_slice(&buffer[..read as usize]);
                    }
                }
                if !sink(&buffer[..read as usize]) {
                    captured = None;
                    break 'read;
                }
            }
            if read_failed {
                // Report read failure or truncation instead of a status the
                // body cannot satisfy: callers turn `None` into their failure
                // state rather than parsing bytes that stopped mid-document.
                return None;
            }
            if received_status == 304
                && let Some(key) = cache_key.as_deref()
                && replay_cached_body(key, cfg.max_response_bytes, &mut sink)
            {
                status = 200;
            }
            if received_status == 200
                && let Some(key) = cache_key
            {
                match captured {
                    Some(body) => conditional_cache().store(key, etag, last_modified, body),
                    None => conditional_cache().remove(&key),
                }
            }
            Some((status, retry_after, None))
        } else {
            None
        }
    }
}

fn response_location(handles: &RequestHandles) -> Option<String> {
    // Signed GitHub asset URLs can exceed the small cache-header buffer.
    // Bound the header to 16 KiB and require valid UTF-16.
    let mut text = vec![0u16; 8192];
    let mut size = (text.len() * size_of::<u16>()) as u32;
    // SAFETY: the request is live and the buffer covers the supplied byte count.
    let found = unsafe {
        WinHttpQueryHeaders(
            handles.request,
            WINHTTP_QUERY_LOCATION,
            std::ptr::null(),
            text.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
        )
    };
    if found == 0 || size as usize > text.len() * size_of::<u16>() || !size.is_multiple_of(2) {
        return None;
    }
    let units = &text[..size as usize / size_of::<u16>()];
    let units = units.strip_suffix(&[0]).unwrap_or(units);
    String::from_utf16(units)
        .ok()
        .filter(|value| !value.is_empty())
}

/// How long an idle session/connection pair is kept for reuse. Long enough to
/// cover the sequential requests one refresh makes, short enough that a proxy
/// or route change is picked up by the next poll.
const SESSION_IDLE_TTL: Duration = Duration::from_secs(90);
/// Idle pairs kept per key; concurrent requests to one host need one each.
const SESSION_MAX_IDLE_PER_KEY: usize = 2;
/// Idle pairs kept across every key, bounding handles and their sockets.
const SESSION_MAX_IDLE_TOTAL: usize = 16;

/// Everything `WinHttpOpen`/`WinHttpConnect` are configured with for one
/// request. Requests that share a key can reuse each other's handles.
#[derive(Clone, PartialEq, Eq, Hash)]
struct SessionKey {
    agent: String,
    proxy: Proxy,
    timeouts: [u32; 4],
    host: String,
    port: u16,
}

/// One keep-alive session and its connection to `host`, owned by the pool
/// while idle and closed when evicted or expired.
struct IdleSession {
    session: *mut core::ffi::c_void,
    connect: *mut core::ffi::c_void,
    idle_since: Instant,
}

// SAFETY: WinHTTP handles are process-wide objects without thread affinity;
// the pool mutex serializes access and a pair is leased to one request at a time.
unsafe impl Send for IdleSession {}

impl IdleSession {
    /// Gives up ownership without closing the handles.
    fn into_handles(self) -> (*mut core::ffi::c_void, *mut core::ffi::c_void) {
        let this = std::mem::ManuallyDrop::new(self);
        (this.session, this.connect)
    }
}

impl Drop for IdleSession {
    fn drop(&mut self) {
        // SAFETY: both handles were opened by `open_connection` and are closed once here.
        unsafe {
            if !self.connect.is_null() {
                WinHttpCloseHandle(self.connect);
            }
            if !self.session.is_null() {
                WinHttpCloseHandle(self.session);
            }
        }
    }
}

/// Bounded cache of idle WinHTTP sessions: WinHTTP keeps its connection pool
/// and DNS/proxy state per session, so reusing one turns sequential requests to
/// the same host into keep-alive requests instead of fresh TCP+TLS handshakes.
struct SessionPool {
    idle: Mutex<HashMap<SessionKey, Vec<IdleSession>>>,
}

impl SessionPool {
    fn new() -> Self {
        Self {
            idle: Mutex::new(HashMap::new()),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<SessionKey, Vec<IdleSession>>> {
        self.idle
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Leases an idle pair for `key`, dropping expired entries first.
    fn take(&self, key: &SessionKey, now: Instant) -> Option<IdleSession> {
        let mut idle = self.lock();
        prune_sessions(&mut idle, now);
        let entry = idle.get_mut(key)?.pop()?;
        if idle.get(key).is_some_and(Vec::is_empty) {
            idle.remove(key);
        }
        drop(idle);
        Some(entry)
    }

    /// Returns a pair for reuse, or closes it when the pool is full.
    fn put(
        &self,
        key: SessionKey,
        session: *mut core::ffi::c_void,
        connect: *mut core::ffi::c_void,
        now: Instant,
    ) {
        let mut idle = self.lock();
        let has_room = idle
            .get(&key)
            .is_none_or(|list| list.len() < SESSION_MAX_IDLE_PER_KEY);
        if has_room {
            idle.entry(key).or_default().push(IdleSession {
                session,
                connect,
                idle_since: now,
            });
        } else {
            drop(IdleSession {
                session,
                connect,
                idle_since: now,
            });
        }
        prune_sessions(&mut idle, now);
        drop(idle);
    }
}

/// Closes expired idle pairs and enforces the global cap, oldest first.
fn prune_sessions(idle: &mut HashMap<SessionKey, Vec<IdleSession>>, now: Instant) {
    idle.retain(|_, list| {
        list.retain(|entry| now.saturating_duration_since(entry.idle_since) < SESSION_IDLE_TTL);
        !list.is_empty()
    });
    let mut total: usize = idle.values().map(Vec::len).sum();
    while total > SESSION_MAX_IDLE_TOTAL {
        let oldest = idle
            .iter()
            .filter_map(|(key, list)| list.first().map(|entry| (entry.idle_since, key.clone())))
            .min_by_key(|(idle_since, _)| *idle_since);
        let Some((_, key)) = oldest else {
            break;
        };
        if let Some(list) = idle.get_mut(&key) {
            list.remove(0);
            if list.is_empty() {
                idle.remove(&key);
            }
        }
        total -= 1;
    }
}

fn session_pool() -> &'static SessionPool {
    static POOL: OnceLock<SessionPool> = OnceLock::new();
    POOL.get_or_init(SessionPool::new)
}

/// Opens one WinHTTP session and a connection handle to `host` with `cfg`'s
/// agent, proxy mode and timeouts. No request is sent.
fn open_connection(
    cfg: &HttpCfg,
    host: &str,
) -> Option<(*mut core::ffi::c_void, *mut core::ffi::c_void)> {
    let agent = wide(&cfg.agent);
    let host_w = wide(host);
    let proxy = if cfg.proxy == Proxy::Automatic {
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY
    } else {
        WINHTTP_ACCESS_TYPE_DEFAULT_PROXY
    };
    let [resolve, connect_timeout, send, receive] = cfg.timeouts;
    // SAFETY: both strings outlive the calls; the session is closed on every
    // failure path and handed to the caller (or its pool) on success.
    unsafe {
        let session = WinHttpOpen(agent.as_ptr(), proxy, std::ptr::null(), std::ptr::null(), 0);
        if session.is_null() {
            return None;
        }
        WinHttpSetTimeouts(
            session,
            resolve as i32,
            connect_timeout as i32,
            send as i32,
            receive as i32,
        );
        let connect = WinHttpConnect(session, host_w.as_ptr(), cfg.port, 0);
        if connect.is_null() {
            WinHttpCloseHandle(session);
            return None;
        }
        Some((session, connect))
    }
}

/// Request handle plus the session/connection it was opened on. A request that
/// was set up successfully returns its session and connection to the pool when
/// it is dropped, so the next request to the same host reuses the connection.
struct RequestHandles {
    session: *mut core::ffi::c_void,
    connect: *mut core::ffi::c_void,
    request: *mut core::ffi::c_void,
    key: SessionKey,
    reusable: bool,
}

impl Drop for RequestHandles {
    fn drop(&mut self) {
        // SAFETY: each non-null handle was opened for this request and is
        // closed or handed to the pool exactly once.
        unsafe {
            if !self.request.is_null() {
                WinHttpCloseHandle(self.request);
            }
        }
        if self.reusable && !self.session.is_null() && !self.connect.is_null() {
            session_pool().put(self.key.clone(), self.session, self.connect, Instant::now());
            return;
        }
        // SAFETY: failed requests close their own handles.
        unsafe {
            if !self.connect.is_null() {
                WinHttpCloseHandle(self.connect);
            }
            if !self.session.is_null() {
                WinHttpCloseHandle(self.session);
            }
        }
    }
}

/// Opens (or reuses) a session and connection and opens a request for `method`
/// on `host`/`path` with `cfg`'s proxy, timeouts and headers.
fn open_request(
    cfg: &HttpCfg,
    host: &str,
    path: &str,
    method: &str,
    extra_headers: &[(String, String)],
) -> Option<RequestHandles> {
    if super::connectivity::blocks(host) {
        return None;
    }
    let path_w = wide(path);
    let verb_w = wide(method);
    let key = SessionKey {
        agent: cfg.agent.clone(),
        proxy: cfg.proxy,
        timeouts: cfg.timeouts,
        host: host.to_owned(),
        port: cfg.port,
    };
    let (session, connect) = match session_pool().take(&key, Instant::now()) {
        Some(idle) => idle.into_handles(),
        None => open_connection(cfg, host)?,
    };
    let mut handles = RequestHandles {
        session,
        connect,
        request: std::ptr::null_mut(),
        key,
        reusable: false,
    };
    // SAFETY: every pointer passed is a NUL-terminated UTF-16 buffer that
    // outlives the call; handles are owned by `handles` and closed on drop.
    unsafe {
        let flags = if cfg.secure { WINHTTP_FLAG_SECURE } else { 0 };
        handles.request = WinHttpOpenRequest(
            handles.connect,
            verb_w.as_ptr(),
            path_w.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            flags,
        );
        if handles.request.is_null() {
            return None;
        }
        if !cfg.follow_redirects || cfg.secure {
            let policy = if !cfg.follow_redirects {
                WINHTTP_OPTION_REDIRECT_POLICY_NEVER
            } else {
                WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP
            };
            // SAFETY: the open request and DWORD policy buffer stay live for this call.
            if WinHttpSetOption(
                handles.request,
                WINHTTP_OPTION_REDIRECT_POLICY,
                std::ptr::from_ref(&policy).cast(),
                size_of::<u32>() as u32,
            ) == 0
            {
                return None;
            }
        }
        // Ask for compressed responses (JSON/CSV bodies compress several-fold)
        // and let WinHTTP decompress them transparently. A caller that already
        // set the header keeps its choice; the option is harmless for identity.
        let header_text = request_header_text(cfg, extra_headers);
        let header_wide: Vec<u16> = header_text.encode_utf16().collect();
        WinHttpAddRequestHeaders(
            handles.request,
            header_wide.as_ptr(),
            header_wide.len() as u32,
            WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE,
        );
        let mut decompression: u32 = WINHTTP_DECOMPRESSION_FLAG_GZIP;
        if WinHttpSetOption(
            handles.request,
            WINHTTP_OPTION_DECOMPRESSION,
            std::ptr::from_mut(&mut decompression).cast(),
            size_of::<u32>() as u32,
        ) == 0
        {
            return None;
        }
    }
    handles.reusable = true;
    Some(handles)
}

/// Header block for one request: the caller's headers plus `Accept-Encoding:
/// gzip` when the caller did not choose one. Kept separate from the WinHTTP
/// plumbing so the policy is testable without a network.
/// Reads a textual response header such as `ETag` or `Last-Modified`.
fn response_header_text(handles: &RequestHandles, query: u32) -> Option<String> {
    let request = handles.request;
    let mut text = [0u16; 128];
    let mut text_size = std::mem::size_of_val(&text) as u32;
    // SAFETY: `handles` owns a live request handle and `text` is valid for `text_size` bytes.
    let found = unsafe {
        WinHttpQueryHeaders(
            request,
            query,
            std::ptr::null(),
            text.as_mut_ptr().cast(),
            &mut text_size,
            std::ptr::null_mut(),
        )
    } != 0;
    found
        .then(|| {
            let len = ((text_size as usize) / size_of::<u16>()).min(text.len());
            String::from_utf16_lossy(&text[..len]).trim().to_owned()
        })
        .filter(|value| !value.is_empty() && !value.contains(['\r', '\n']))
}

/// RFC 9110 token check for a header field name. A name outside the token
/// alphabet cannot appear in a well-formed request line, so keeping it would
/// only enable malformed requests.
fn valid_header_name(name: &str) -> bool {
    name.bytes().all(|byte| {
        byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'!' | b'#'
                    | b'$'
                    | b'%'
                    | b'&'
                    | b'\''
                    | b'*'
                    | b'+'
                    | b'-'
                    | b'.'
                    | b'^'
                    | b'_'
                    | b'`'
                    | b'|'
                    | b'~'
            )
    })
}

/// A field value stays on one line: any run containing CR or LF collapses to
/// a single space, so injected header text becomes part of the value instead
/// of a new header. Leading and trailing whitespace go away with the fold.
fn sanitize_header_value(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut pending_space = false;
    for ch in value.chars() {
        if ch == '\r' || ch == '\n' {
            // A fold hides the injected header text behind one space.
            pending_space = true;
            continue;
        }
        if ch.is_whitespace() {
            pending_space = true;
            continue;
        }
        if pending_space && !out.is_empty() {
            out.push(' ');
        }
        pending_space = false;
        out.push(ch);
    }
    out
}

fn request_header_text(cfg: &HttpCfg, extra_headers: &[(String, String)]) -> String {
    let mut text = cfg
        .headers
        .iter()
        .chain(extra_headers)
        .filter(|(key, _)| valid_header_name(key))
        .map(|(key, value)| format!("{key}: {}\n", sanitize_header_value(value)))
        .collect::<String>();
    let header_names = cfg.headers.iter().filter(|(key, _)| valid_header_name(key));
    let extra_names = extra_headers
        .iter()
        .filter(|(key, _)| valid_header_name(key));
    if !header_names
        .clone()
        .chain(extra_names)
        .any(|(key, _)| key.eq_ignore_ascii_case("accept-encoding"))
    {
        text.push_str("Accept-Encoding: gzip\n");
    }
    text
}

/// Convenience wrapper for callers that need the complete response body.
pub fn get_body(cfg: &HttpCfg, url: &str) -> Option<(u32, Vec<u8>)> {
    let (host, port, secure, path) = parse_url(url)?;
    let mut cfg = cfg.clone();
    cfg.port = port;
    cfg.secure = secure;
    let mut body = Vec::new();
    let status = request(&cfg, &host, &path, "GET", |chunk| {
        body.extend_from_slice(chunk)
    })?;
    Some((status, body))
}

/// One bounded HTTP/1.0 GET against an already validated loopback endpoint.
/// Used by vendor providers whose local agent speaks plain HTTP, not WinHTTP.
pub fn loopback_get(authority: &str, path: &str) -> Option<String> {
    let mut stream = TcpStream::connect_timeout(
        &authority.to_socket_addrs().ok()?.next()?,
        Duration::from_millis(300),
    )
    .ok()?;
    let _ = stream.set_read_timeout(Some(Duration::from_millis(400)));
    let request = format!("GET {path} HTTP/1.0\r\nHost: {authority}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).ok()?;
    let mut body = Vec::new();
    let mut chunk = [0u8; 8192];
    while body.len() < 256 * 1024 {
        let read = stream.read(&mut chunk).ok()?;
        if read == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..read]);
    }
    let split = body.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = String::from_utf8_lossy(&body[..split]);
    if !head.starts_with("HTTP/1.") || !head.lines().next()?.contains(" 200 ") {
        return None;
    }
    let payload = body.split_off(split + 4);
    Some(match String::from_utf8(payload) {
        Ok(text) => text,
        Err(error) => String::from_utf8_lossy(error.as_bytes()).into_owned(),
    })
}

#[cfg(test)]
#[path = "../tests/unit/http_tests.rs"]
mod tests;
