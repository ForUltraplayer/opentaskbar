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

use std::io::{Read, Write};
use std::mem::size_of;
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

use windows_sys::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
    WINHTTP_ADDREQ_FLAG_ADD, WINHTTP_ADDREQ_FLAG_REPLACE, WINHTTP_FLAG_SECURE,
    WINHTTP_OPTION_REDIRECT_POLICY, WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP,
    WINHTTP_OPTION_REDIRECT_POLICY_NEVER, WINHTTP_QUERY_ETAG, WINHTTP_QUERY_FLAG_NUMBER,
    WINHTTP_QUERY_RETRY_AFTER, WINHTTP_QUERY_STATUS_CODE, WinHttpAddRequestHeaders,
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable,
    WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WinHttpSetOption, WinHttpSetTimeouts, WinHttpWriteData,
};

use super::win32_helpers::wide;

/// WinHTTP proxy mode. Different callers historically used different modes;
/// keep the choice visible instead of hard-coding one in the core.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
pub fn request_with_meta<F: FnMut(&[u8]) -> bool>(
    cfg: &HttpCfg,
    host: &str,
    path: &str,
    method: &str,
    read_retry_after: bool,
    sink: F,
) -> Option<(u32, Option<u32>)> {
    request_with_headers(cfg, host, path, method, read_retry_after, false, sink)
        .map(|(status, retry_after, _)| (status, retry_after))
}

/// Synchronous WinHTTP request returning `(status, retry_after, etag)` with early-stop streaming.
pub fn request_with_etag<F: FnMut(&[u8]) -> bool>(
    cfg: &HttpCfg,
    host: &str,
    path: &str,
    method: &str,
    sink: F,
) -> Option<(u32, Option<u32>, Option<String>)> {
    request_with_headers(cfg, host, path, method, true, true, sink)
}

fn request_with_headers<F: FnMut(&[u8]) -> bool>(
    cfg: &HttpCfg,
    host: &str,
    path: &str,
    method: &str,
    read_retry_after: bool,
    read_etag: bool,
    mut sink: F,
) -> Option<(u32, Option<u32>, Option<String>)> {
    let handles = open_request(cfg, host, path, method)?;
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
            let etag = if read_etag {
                let mut text = [0u16; 128];
                let mut text_sz = (text.len() * size_of::<u16>()) as u32;
                (WinHttpQueryHeaders(
                    request,
                    WINHTTP_QUERY_ETAG,
                    std::ptr::null(),
                    text.as_mut_ptr().cast(),
                    &mut text_sz,
                    std::ptr::null_mut(),
                ) != 0)
                    .then(|| {
                        let len = ((text_sz as usize) / size_of::<u16>()).min(text.len());
                        String::from_utf16_lossy(&text[..len]).trim().to_owned()
                    })
                    .filter(|value| !value.is_empty() && !value.contains(['\r', '\n']))
            } else {
                None
            };
            let mut total = 0usize;
            let mut buffer = Vec::new();
            'read: loop {
                let mut available = 0u32;
                if WinHttpQueryDataAvailable(request, &mut available) == 0 || available == 0 {
                    break;
                }
                let to_read = (available as usize).min(64 * 1024);
                if let Some(limit) = cfg.max_response_bytes
                    && total.saturating_add(to_read) > limit
                {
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
                    || read == 0
                {
                    break;
                }
                total = total.saturating_add(read as usize);
                if !sink(&buffer[..read as usize]) {
                    break 'read;
                }
            }
            Some((status, retry_after, etag))
        } else {
            None
        }
    }
}

/// Session, connection and request handles of one request, closed on drop.
struct RequestHandles {
    session: *mut core::ffi::c_void,
    connect: *mut core::ffi::c_void,
    request: *mut core::ffi::c_void,
}

impl Drop for RequestHandles {
    fn drop(&mut self) {
        // SAFETY: each non-null handle was opened by `open_request` and is closed once.
        unsafe {
            for handle in [self.request, self.connect, self.session] {
                if !handle.is_null() {
                    WinHttpCloseHandle(handle);
                }
            }
        }
    }
}

/// Opens a session, connection and request for `method` on `host`/`path`
/// with `cfg`'s proxy, timeouts and headers.
fn open_request(cfg: &HttpCfg, host: &str, path: &str, method: &str) -> Option<RequestHandles> {
    let agent = wide(&cfg.agent);
    let host_w = wide(host);
    let path_w = wide(path);
    let verb_w = wide(method);
    let proxy = if cfg.proxy == Proxy::Automatic {
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY
    } else {
        WINHTTP_ACCESS_TYPE_DEFAULT_PROXY
    };
    let [resolve, connect_timeout, send, receive] = cfg.timeouts;
    let mut handles = RequestHandles {
        session: std::ptr::null_mut(),
        connect: std::ptr::null_mut(),
        request: std::ptr::null_mut(),
    };
    // SAFETY: every pointer passed is a NUL-terminated UTF-16 buffer that
    // outlives the call; handles are owned by `handles` and closed on drop.
    unsafe {
        handles.session = WinHttpOpen(agent.as_ptr(), proxy, std::ptr::null(), std::ptr::null(), 0);
        if handles.session.is_null() {
            return None;
        }
        WinHttpSetTimeouts(
            handles.session,
            resolve as i32,
            connect_timeout as i32,
            send as i32,
            receive as i32,
        );
        handles.connect = WinHttpConnect(handles.session, host_w.as_ptr(), cfg.port, 0);
        if handles.connect.is_null() {
            return None;
        }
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
        if !cfg.headers.is_empty() {
            let header_text = cfg
                .headers
                .iter()
                .map(|(key, value)| {
                    format!(
                        "{key}: {value}
"
                    )
                })
                .collect::<String>();
            let header_wide: Vec<u16> = header_text.encode_utf16().collect();
            WinHttpAddRequestHeaders(
                handles.request,
                header_wide.as_ptr(),
                header_wide.len() as u32,
                WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE,
            );
        }
    }
    Some(handles)
}

/// Sends a request whose `total_len`-byte body is `chunk` repeated, writing
/// while `keep_going()` holds. Returns the body bytes handed to WinHTTP and,
/// when the whole body went out, the response status. `cfg.body` is ignored.
pub fn send_streaming(
    cfg: &HttpCfg,
    host: &str,
    path: &str,
    method: &str,
    total_len: u32,
    chunk: &[u8],
    mut keep_going: impl FnMut() -> bool,
) -> (u64, Option<u32>) {
    let Some(handles) = open_request(cfg, host, path, method) else {
        return (0, None);
    };
    let request = handles.request;
    let mut written = 0u64;
    // SAFETY: `request` stays open until `handles` drops at the end of this
    // function; `chunk` outlives every write that reads it.
    unsafe {
        if WinHttpSendRequest(
            request,
            std::ptr::null(),
            0,
            std::ptr::null(),
            0,
            total_len,
            0,
        ) == 0
        {
            return (0, None);
        }
        while written < u64::from(total_len) && !chunk.is_empty() && keep_going() {
            let len = (u64::from(total_len) - written).min(chunk.len() as u64) as u32;
            let mut sent = 0u32;
            if WinHttpWriteData(request, chunk.as_ptr().cast(), len, &mut sent) == 0 || sent == 0 {
                return (written, None);
            }
            written += u64::from(sent);
        }
        if written < u64::from(total_len)
            || WinHttpReceiveResponse(request, std::ptr::null_mut()) == 0
        {
            return (written, None);
        }
        let mut status = 0u32;
        let mut status_size = size_of::<u32>() as u32;
        let queried = WinHttpQueryHeaders(
            request,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            std::ptr::null(),
            (&mut status as *mut u32).cast(),
            &mut status_size,
            std::ptr::null_mut(),
        ) != 0;
        (written, queried.then_some(status))
    }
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
    Some(String::from_utf8_lossy(&body[split + 4..]).into_owned())
}

#[cfg(test)]
#[path = "../tests/unit/http_tests.rs"]
mod tests;
