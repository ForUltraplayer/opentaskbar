use super::*;

fn test_key(name: &str) -> SessionKey {
    SessionKey {
        agent: format!("OpenTaskbar-test/{name}"),
        proxy: Proxy::Default,
        timeouts: [1_000, 1_000, 1_000, 1_000],
        host: "127.0.0.1".to_owned(),
        port: 9,
    }
}

/// Opens a real WinHTTP session and connection handle. No request is sent.
fn test_connection(key: &SessionKey) -> (*mut core::ffi::c_void, *mut core::ffi::c_void) {
    let mut cfg = HttpCfg::new(&key.agent);
    cfg.proxy = key.proxy;
    cfg.timeouts = key.timeouts;
    cfg.port = key.port;
    open_connection(&cfg, &key.host).expect("WinHTTP session")
}

#[test]
fn an_idle_session_is_reused_for_the_same_key() {
    let pool = SessionPool::new();
    let key = test_key("reuse");
    let (session, connect) = test_connection(&key);
    let now = Instant::now();
    pool.put(key.clone(), session, connect, now);

    let idle = pool
        .take(&key, now + Duration::from_secs(1))
        .expect("idle session reused");
    assert_eq!(idle.session, session);
    assert_eq!(idle.connect, connect);
}

#[test]
fn foreign_or_expired_idle_sessions_are_not_reused() {
    let pool = SessionPool::new();
    let key = test_key("expiry");
    let (session, connect) = test_connection(&key);
    let now = Instant::now();
    pool.put(key.clone(), session, connect, now);

    assert!(pool.take(&test_key("other"), now).is_none());
    assert!(pool.take(&key, now + SESSION_IDLE_TTL).is_none());
}

#[test]
fn idle_sessions_are_capped_per_key_and_close_the_surplus() {
    let pool = SessionPool::new();
    let key = test_key("cap");
    let now = Instant::now();
    for _ in 0..=SESSION_MAX_IDLE_PER_KEY {
        let (session, connect) = test_connection(&key);
        pool.put(key.clone(), session, connect, now);
    }
    let mut taken = 0;
    while pool.take(&key, now).is_some() {
        taken += 1;
    }
    assert_eq!(taken, SESSION_MAX_IDLE_PER_KEY);
}

/// Two sequential requests to one host must ride the same keep-alive
/// connection instead of paying a fresh handshake each time.
#[test]
fn sequential_requests_reuse_one_keep_alive_connection() {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let (accepted_tx, accepted_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut accepted = 0usize;
        let mut served = 0usize;
        'accept: while served < 2 {
            let Ok((stream, _)) = listener.accept() else {
                break;
            };
            accepted += 1;
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(stream);
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 {
                    break;
                }
                if line == "\r\n" {
                    let response =
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: keep-alive\r\n\r\nok";
                    reader.get_mut().write_all(response).unwrap();
                    served += 1;
                    if served == 2 {
                        break 'accept;
                    }
                }
            }
        }
        let _ = accepted_tx.send(accepted);
    });

    let mut cfg = HttpCfg::new("OpenTaskbar-test/keep-alive");
    cfg.proxy = Proxy::Default;
    cfg.timeouts = [2_000, 2_000, 2_000, 2_000];
    let url = format!("http://127.0.0.1:{port}/ping");
    assert_eq!(get_body(&cfg, &url), Some((200, b"ok".to_vec())));
    assert_eq!(get_body(&cfg, &url), Some((200, b"ok".to_vec())));
    assert_eq!(
        accepted_rx.recv_timeout(Duration::from_secs(5)).unwrap(),
        1,
        "both requests must share one connection"
    );
}

#[test]
fn parse_url_handles_ports_schemes_and_root_resources() {
    assert_eq!(
        parse_url("https://example.com/api/v1?q=1"),
        Some(("example.com".into(), 443, true, "/api/v1?q=1".into()))
    );
    assert_eq!(
        parse_url("https://example.com:8443"),
        Some(("example.com".into(), 8443, true, "/".into()))
    );
    assert_eq!(
        parse_url("http://127.0.0.1:9010/battery"),
        Some(("127.0.0.1".into(), 9010, false, "/battery".into()))
    );
    assert_eq!(parse_url("not-a-url"), None);
    assert_eq!(parse_url("https://"), None);
}

#[test]
fn cfg_keeps_each_caller_policy_explicit() {
    let mut cfg = HttpCfg::new("OpenTaskbar/1.0");
    cfg.timeouts = [2_000, 2_000, 3_000, 4_000];
    cfg.max_response_bytes = Some(256 * 1024);
    assert_eq!(cfg.proxy, Proxy::Automatic);
    assert_eq!(cfg.timeouts[3], 4_000);
    assert_eq!(cfg.max_response_bytes, Some(262_144));
    let mut other = HttpCfg::download();
    other.proxy = Proxy::Default;
    assert_eq!(other.proxy, Proxy::Default);
    assert_eq!(other.port, 443);
}

#[test]
fn request_headers_ask_for_gzip_exactly_once() {
    let default = request_header_text(&HttpCfg::new("OpenTaskbar/1.0"), &[]);
    assert_eq!(default.matches("Accept-Encoding").count(), 1);
    assert!(default.contains("Accept-Encoding: gzip"));

    let mut custom = HttpCfg::new("OpenTaskbar/1.0");
    custom
        .headers
        .push(("Accept-Encoding".to_owned(), "identity".to_owned()));
    custom.headers.push(("X-Test".to_owned(), "1".to_owned()));
    let text = request_header_text(&custom, &[]);
    assert_eq!(text.matches("Accept-Encoding").count(), 1);
    assert!(text.contains("Accept-Encoding: identity"));
    assert!(text.contains("X-Test: 1"));
    // Conditional headers ride in through the same builder, once each.
    let extra = [
        ("If-None-Match".to_owned(), "\"x\"".to_owned()),
        ("If-Modified-Since".to_owned(), "y".to_owned()),
    ];
    let conditional = request_header_text(&custom, &extra);
    assert!(conditional.contains("If-None-Match: \"x\""));
    assert!(conditional.contains("If-Modified-Since: y"));
    assert_eq!(conditional.matches("Accept-Encoding").count(), 1);
}

#[test]
fn request_headers_reject_line_injection_and_bad_names() {
    let mut cfg = HttpCfg::new("OpenTaskbar/1.0");
    cfg.headers
        .push(("X-Key".to_owned(), "abc\r\nX-Evil: 1".to_owned()));
    cfg.headers.push(("Bad Name".to_owned(), "ok".to_owned()));
    cfg.headers
        .push(("X-Space".to_owned(), "  padded  ".to_owned()));
    cfg.headers.push(("X-Good".to_owned(), "1".to_owned()));
    let text = request_header_text(&cfg, &[]);
    // A newline inside a value folds into the value; it never becomes a
    // separate header line.
    assert!(text.contains("X-Key: abc X-Evil: 1\n"));
    // Field names stay RFC tokens; spaces never start a header.
    assert!(text.contains("X-Good: 1"));
    assert!(text.contains("X-Space: padded"));
    assert!(!text.contains("Bad Name"));
    // The gzip default still applies when every caller header was dropped.
    let mut cfg = HttpCfg::new("OpenTaskbar/1.0");
    cfg.headers.push(("Bad Name".to_owned(), "x".to_owned()));
    let text = request_header_text(&cfg, &[]);
    assert_eq!(text.matches("Accept-Encoding").count(), 1);
}

// --- Conditional request tests against a loopback HTTP server ---------------

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

/// One scripted loopback response.
struct ScriptedResponse {
    status: &'static str,
    headers: Vec<(&'static str, String)>,
    body: &'static str,
}

impl ScriptedResponse {
    fn ok_with_etag(etag: &str, body: &'static str) -> Self {
        Self {
            status: "200 OK",
            headers: vec![("ETag", etag.to_owned())],
            body,
        }
    }

    fn ok_with_last_modified(last_modified: &str, body: &'static str) -> Self {
        Self {
            status: "200 OK",
            headers: vec![("Last-Modified", last_modified.to_owned())],
            body,
        }
    }

    fn ok_plain(body: &'static str) -> Self {
        Self {
            status: "200 OK",
            headers: Vec::new(),
            body,
        }
    }

    fn not_modified() -> Self {
        Self {
            status: "304 Not Modified",
            headers: Vec::new(),
            body: "",
        }
    }
}

/// Loopback HTTP/1.1 server that answers exactly the scripted responses, in
/// order, and records the head of every request it receives.
struct LoopbackServer {
    port: u16,
    requests: Arc<Mutex<Vec<String>>>,
    worker: Option<JoinHandle<()>>,
}

impl LoopbackServer {
    fn spawn(responses: Vec<ScriptedResponse>) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind loopback server");
        let port = listener.local_addr().expect("loopback address").port();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&requests);
        let worker = thread::spawn(move || {
            for response in responses {
                let Ok((mut stream, _)) = listener.accept() else {
                    return;
                };
                recorded
                    .lock()
                    .unwrap()
                    .push(read_request_head(&mut stream));
                write_response(&mut stream, response);
            }
        });
        Self {
            port,
            requests,
            worker: Some(worker),
        }
    }

    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    /// Waits for the scripted exchanges to finish and returns every request head.
    fn finish(mut self) -> Vec<String> {
        if let Some(worker) = self.worker.take() {
            worker.join().expect("loopback server thread");
        }
        self.requests.lock().unwrap().clone()
    }
}

fn read_request_head(stream: &mut TcpStream) -> String {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        match stream.read(&mut byte) {
            Ok(0) | Err(_) => break,
            Ok(_) => head.push(byte[0]),
        }
    }
    String::from_utf8_lossy(&head).into_owned()
}

fn write_response(stream: &mut TcpStream, response: ScriptedResponse) {
    use std::fmt::Write as _;
    let mut head = format!("HTTP/1.1 {}\r\nConnection: close\r\n", response.status);
    if !response.status.starts_with("304") {
        let _ = write!(head, "Content-Length: {}\r\n", response.body.len());
    }
    for (name, value) in response.headers {
        let _ = write!(head, "{name}: {value}\r\n");
    }
    head.push_str("\r\n");
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(response.body.as_bytes());
    let _ = stream.flush();
}

fn loopback_cfg() -> HttpCfg {
    let mut cfg = HttpCfg::new("OpenTaskbar/tests");
    cfg.proxy = Proxy::Default;
    cfg.timeouts = [2_000, 2_000, 2_000, 2_000];
    cfg
}

#[test]
fn etag_is_stored_and_replayed_on_not_modified() {
    let server = LoopbackServer::spawn(vec![
        ScriptedResponse::ok_with_etag("\"v1\"", "first body"),
        ScriptedResponse::not_modified(),
        ScriptedResponse::not_modified(),
    ]);
    let cfg = loopback_cfg();
    let url = server.url("/release");
    assert_eq!(get_body(&cfg, &url), Some((200, b"first body".to_vec())));
    assert_eq!(get_body(&cfg, &url), Some((200, b"first body".to_vec())));
    // A 304 keeps the entry, so the next poll revalidates with the same validator.
    assert_eq!(get_body(&cfg, &url), Some((200, b"first body".to_vec())));
    let requests = server.finish();
    assert_eq!(requests.len(), 3);
    assert!(!requests[0].to_ascii_lowercase().contains("if-none-match"));
    assert!(
        requests[1]
            .to_ascii_lowercase()
            .contains("if-none-match: \"v1\"")
    );
    assert!(
        requests[2]
            .to_ascii_lowercase()
            .contains("if-none-match: \"v1\"")
    );
}

#[test]
fn changed_etag_replaces_the_stored_validator() {
    let server = LoopbackServer::spawn(vec![
        ScriptedResponse::ok_with_etag("\"v1\"", "one"),
        ScriptedResponse::ok_with_etag("\"v2\"", "two"),
        ScriptedResponse::not_modified(),
    ]);
    let cfg = loopback_cfg();
    let url = server.url("/changed");
    assert_eq!(get_body(&cfg, &url), Some((200, b"one".to_vec())));
    assert_eq!(get_body(&cfg, &url), Some((200, b"two".to_vec())));
    assert_eq!(get_body(&cfg, &url), Some((200, b"two".to_vec())));
    let requests = server.finish();
    assert!(requests[1].contains("If-None-Match: \"v1\""));
    assert!(requests[2].contains("If-None-Match: \"v2\""));
}

#[test]
fn last_modified_is_revalidated_and_replayed_on_not_modified() {
    let stamp = "Wed, 21 Oct 2015 07:28:00 GMT";
    let server = LoopbackServer::spawn(vec![
        ScriptedResponse::ok_with_last_modified(stamp, "kept"),
        ScriptedResponse::not_modified(),
    ]);
    let cfg = loopback_cfg();
    let url = server.url("/stamp");
    assert_eq!(get_body(&cfg, &url), Some((200, b"kept".to_vec())));
    assert_eq!(get_body(&cfg, &url), Some((200, b"kept".to_vec())));
    let requests = server.finish();
    assert!(requests[1].contains(&format!("If-Modified-Since: {stamp}")));
}

#[test]
fn an_oversized_body_fails_instead_of_returning_partial_data() {
    // A body larger than the cap must not surface as a `200` with truncated
    // bytes; it becomes a transport failure and leaves no cached body behind.
    let big: &'static str = "0123456789".repeat(100).leak();
    let server = LoopbackServer::spawn(vec![ScriptedResponse::ok_plain(big)]);
    let mut cfg = loopback_cfg();
    cfg.max_response_bytes = Some(64);
    let url = server.url("/big");
    assert_eq!(get_body(&cfg, &url), None);
    // A retry sees the same outcome; nothing partial was stored.
    let server = LoopbackServer::spawn(vec![ScriptedResponse::ok_plain(big)]);
    let url = server.url("/big");
    assert_eq!(get_body(&cfg, &url), None);
    server.finish();
}

#[test]
fn a_body_that_fits_the_cap_comes_through_untouched() {
    let server = LoopbackServer::spawn(vec![ScriptedResponse::ok_plain("small body")]);
    let mut cfg = loopback_cfg();
    cfg.max_response_bytes = Some(1024);
    let url = server.url("/small");
    assert_eq!(get_body(&cfg, &url), Some((200, b"small body".to_vec())));
    server.finish();
}

#[test]
fn replay_cached_body_rejects_entries_larger_than_current_cap() {
    let key = "test://oversized-replay-cap";
    conditional_cache().store(
        key.to_owned(),
        Some("\"v1\"".to_owned()),
        None,
        vec![b'x'; 64],
    );
    let mut out = Vec::new();
    let replayed = replay_cached_body(key, Some(16), &mut |chunk| {
        out.extend_from_slice(chunk);
        true
    });
    assert!(!replayed);
    assert_eq!(out, Vec::<u8>::new());
    conditional_cache().remove(key);
}

#[test]
fn different_authorization_headers_do_not_share_cached_bodies() {
    let server = LoopbackServer::spawn(vec![
        ScriptedResponse::ok_with_etag("\"a\"", "account a"),
        ScriptedResponse::ok_with_etag("\"b\"", "account b"),
    ]);
    let mut cfg = loopback_cfg();
    let url = server.url("/user");
    cfg.headers = vec![("Authorization".to_owned(), "Bearer a".to_owned())];
    assert_eq!(get_body(&cfg, &url), Some((200, b"account a".to_vec())));
    cfg.headers = vec![("Authorization".to_owned(), "Bearer b".to_owned())];
    assert_eq!(get_body(&cfg, &url), Some((200, b"account b".to_vec())));
    let requests = server.finish();
    assert!(!requests[1].to_ascii_lowercase().contains("if-none-match"));
}
