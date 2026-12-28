//! Cursor browser PKCE sign-in and DPAPI-encrypted OAuth token storage.
//!
//! reference parity: `Services/App/CursorAuthService.cs`.
//! - `sign_in_start()` -> PKCE verifier/challenge/uuid + browser URL (mode=login).
//! - `sign_in_finish()` polls `api2.cursor.sh/auth/poll` every 2 s (up to 3 minutes) and
//!   persists the access/refresh token pair with `CryptProtectData` + application entropy.
//! - `token()` / `load_tokens()` decrypt the token from `%LOCALAPPDATA%\OpenTaskbar\secrets\cursor-auth.bin`.
//! - `refresh()` rotates an expiring access token; `sign_out()` deletes the blob.
//!
//! No token is ever written to settings/log/argv.
#![allow(
    clippy::borrow_as_ptr,
    clippy::ptr_cast_constness,
    clippy::undocumented_unsafe_blocks
)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(
    clippy::cast_lossless,
    clippy::duration_suboptimal_units,
    clippy::format_collect,
    clippy::map_unwrap_or,
    clippy::redundant_closure_for_method_calls,
    clippy::semicolon_if_nothing_returned
)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Cryptography::{
    BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom, CRYPT_INTEGER_BLOB,
    CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};

const API_BASE: &str = "https://api2.cursor.sh";
const MAX_FILE_BYTES: usize = 1 << 16;
const ENTROPY: &[u8] = b"OpenTaskbar.CursorAuth.v1";

static FILE_OVERRIDE: OnceLock<PathBuf> = OnceLock::new();
static SIGNING_OUT: AtomicBool = AtomicBool::new(false);
static PENDING_LOGIN: Mutex<Option<SignInStart>> = Mutex::new(None);

/// One in-progress PKCE login.
#[derive(Clone, Debug)]
pub struct SignInStart {
    pub verifier: String,
    pub challenge: String,
    pub uuid: String,
    pub login_url: String,
}

/// Result of an OAuth token refresh.
#[derive(Clone, Debug, Default)]
pub struct RefreshResult {
    pub access_token: Option<String>,
    pub refresh_token: Option<String>,
    pub session_expired: bool,
}

fn token_path() -> PathBuf {
    FILE_OVERRIDE
        .get()
        .cloned()
        .unwrap_or_else(|| opentaskbar_core::paths::secrets_dir().join("cursor-auth.bin"))
}

/// `Guid.NewGuid().ToString("N")`: 32 lowercase hex digits. The CSPRNG
/// fallback keeps the name unique even when BCryptGenRandom is unavailable.
fn guid_n_token() -> String {
    let mut bytes = random_bytes::<16>().unwrap_or_else(|| {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos() as u64;
        let mixed = nanos.rotate_left(17) ^ u64::from(std::process::id()).rotate_left(41);
        let seed = mixed ^ mixed.rotate_left(29);
        [seed, seed ^ mixed]
            .into_iter()
            .flat_map(u64::to_le_bytes)
            .collect::<Vec<_>>()
            .try_into()
            .unwrap_or([0; 16])
    });
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Same atomic-write name as `path + "." + Guid.NewGuid().ToString("N") + ".tmp"`.
fn tmp_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(format!(".{}.tmp", guid_n_token()));
    PathBuf::from(name)
}

// ---------------------------------------------------------------------------------------------
// In-process HTTPS + CSPRNG. Secrets stay in memory; they are never passed to a child process
// argument list (where any process could observe them via the command line).
//
// All in-process HTTPS traffic goes through `platform::http`, the single
// WinHTTP core shared with update checks and geolocation.
// ---------------------------------------------------------------------------------------------

/// Splits an `https://host/path` URL into `(host, path)`.
fn split_https_url(url: &str) -> Option<(&str, &str)> {
    let rest = url.strip_prefix("https://")?;
    match rest.find('/') {
        Some(index) => Some((&rest[..index], &rest[index..])),
        None => Some((rest, "/")),
    }
}

/// Minimal synchronous HTTPS request via the shared WinHTTP core. `body` is
/// sent as raw bytes in-process; secrets never enter a child process argv.
fn winhttp_request(
    method: &str,
    host: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
) -> Option<(u32, Vec<u8>)> {
    let mut cfg = crate::http::HttpCfg::new("OpenTaskbar");
    cfg.timeouts = [3_000, 3_000, 10_000, 15_000];
    cfg.max_response_bytes = Some(256 * 1024);
    winhttp_request_with(&cfg, method, host, path, headers, body)
}

/// Injectable configuration used by the production wrapper and by the test
/// that proves the request is made in-process (never via a child argv).
fn winhttp_request_with(
    cfg: &crate::http::HttpCfg,
    method: &str,
    host: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
) -> Option<(u32, Vec<u8>)> {
    #[cfg(test)]
    IN_PROCESS_REQUESTS.fetch_add(1, Ordering::Relaxed);
    let mut cfg = cfg.clone();
    cfg.headers = headers
        .iter()
        .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
        .collect();
    cfg.body = body.unwrap_or_default().to_vec();
    let mut response = Vec::new();
    let status = crate::http::request(&cfg, host, path, method, |chunk| {
        response.extend_from_slice(chunk)
    })?;
    Some((status, response))
}

#[cfg(test)]
static IN_PROCESS_REQUESTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Cryptographically secure random bytes from the system CSPRNG (BCryptGenRandom).
fn random_bytes<const N: usize>() -> Option<[u8; N]> {
    let mut bytes = [0u8; N];
    // SAFETY: a null algorithm handle is valid with BCRYPT_USE_SYSTEM_PREFERRED_RNG; `bytes` is
    // writable for exactly `N` bytes and `N` is passed as the buffer length.
    let status = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            bytes.as_mut_ptr(),
            bytes.len() as u32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    (status == 0).then_some(bytes)
}

// ---------------------------------------------------------------------------------------------
// Base64Url + SHA-256 (no extra crate dependency; both are pure and unit-tested).
// ---------------------------------------------------------------------------------------------

pub fn base64url(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity((bytes.len() * 4).div_ceil(3));
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = *chunk.get(1).unwrap_or(&0);
        let b2 = *chunk.get(2).unwrap_or(&0);
        out.push(ALPHABET[(b0 >> 2) as usize] as char);
        out.push(ALPHABET[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        if chunk.len() > 1 {
            out.push(ALPHABET[(((b1 & 0x0f) << 2) | (b2 >> 6)) as usize] as char);
        }
        if chunk.len() > 2 {
            out.push(ALPHABET[(b2 & 0x3f) as usize] as char);
        }
    }
    out
}

/// Decodes unpadded (or padded) base64url. Shared by JWT/payload readers.
pub fn decode_base64url(input: &str) -> Option<Vec<u8>> {
    let mut normalized = input.replace('-', "+").replace('_', "/");
    match normalized.len() % 4 {
        2 => normalized.push_str("=="),
        3 => normalized.push('='),
        1 => return None,
        _ => {}
    }
    let mut out = Vec::with_capacity(normalized.len() * 3 / 4);
    let mut acc = 0u32;
    let mut bits = 0u32;
    for c in normalized.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            _ => return None,
        } as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1u32 << bits) - 1;
        }
    }
    Some(out)
}

/// SHA-256 of `data` (FIPS 180-4), used for the PKCE S256 challenge.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    let digest = Sha256::digest(data);
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

/// PKCE S256 challenge for a verifier string.
pub fn pkce_challenge(verifier: &str) -> String {
    base64url(&sha256(verifier.as_bytes()))
}

// ---------------------------------------------------------------------------------------------
// DPAPI helpers (fail closed: never retry without application entropy).
// ---------------------------------------------------------------------------------------------

fn protect(plain: &[u8]) -> Option<Vec<u8>> {
    if plain.is_empty() {
        return Some(Vec::new());
    }
    let input = CRYPT_INTEGER_BLOB {
        cbData: plain.len() as u32,
        pbData: plain.as_ptr() as *mut u8,
    };
    let entropy = CRYPT_INTEGER_BLOB {
        cbData: ENTROPY.len() as u32,
        pbData: ENTROPY.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    let ok = unsafe {
        CryptProtectData(
            &input,
            std::ptr::null(),
            &entropy,
            std::ptr::null(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
    };
    if ok == 0 || output.pbData.is_null() || output.cbData == 0 {
        return None;
    }
    let bytes =
        unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize) }.to_vec();
    unsafe {
        std::ptr::write_bytes(output.pbData, 0, output.cbData as usize);
        LocalFree(output.pbData.cast());
    }
    Some(bytes)
}

fn unprotect(encrypted: &[u8]) -> Option<Vec<u8>> {
    if encrypted.is_empty() {
        return Some(Vec::new());
    }
    let input = CRYPT_INTEGER_BLOB {
        cbData: encrypted.len() as u32,
        pbData: encrypted.as_ptr() as *mut u8,
    };
    let entropy = CRYPT_INTEGER_BLOB {
        cbData: ENTROPY.len() as u32,
        pbData: ENTROPY.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    let ok = unsafe {
        CryptUnprotectData(
            &input,
            std::ptr::null_mut(),
            &entropy,
            std::ptr::null(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
    };
    if ok == 0 || output.pbData.is_null() || output.cbData == 0 {
        return None;
    }
    let bytes =
        unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize) }.to_vec();
    unsafe {
        std::ptr::write_bytes(output.pbData, 0, output.cbData as usize);
        LocalFree(output.pbData.cast());
    }
    Some(bytes)
}

/// Pure JSON payload builder used by `save_tokens` (also used in tests).
///
/// Uses `serde_json` so backslashes, quotes, CR/LF, tabs and every control character are escaped
/// correctly; the result always round-trips through [`parse_token_payload`].
pub fn token_json(access: &str, refresh: Option<&str>) -> String {
    match refresh.filter(|r| !r.trim().is_empty()) {
        Some(r) => serde_json::json!({ "accessToken": access, "refreshToken": r }).to_string(),
        None => serde_json::json!({ "accessToken": access }).to_string(),
    }
}

/// Pure token JSON reader: JSON object -> `(access, refresh)`, plain string -> `(token, None)`.
pub fn parse_token_payload(raw: &str) -> (Option<String>, Option<String>) {
    let trimmed = raw.trim();
    if trimmed.starts_with('{') {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) {
            let a = v
                .get("accessToken")
                .or_else(|| v.get("access_token"))
                .and_then(|x| x.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let r = v
                .get("refreshToken")
                .or_else(|| v.get("refresh_token"))
                .and_then(|x| x.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            return (a, r);
        }
        (None, None)
    } else {
        let t = trimmed.to_owned();
        (!t.is_empty())
            .then_some(t)
            .map(|t| (Some(t), None))
            .unwrap_or((None, None))
    }
}

/// Persists an OAuth token pair with DPAPI + entropy.
pub fn save_tokens(access: &str, refresh: Option<&str>) -> Result<(), String> {
    if access.trim().is_empty() {
        return Err("access token is required".to_owned());
    }
    let plain = token_json(access, refresh);
    let mut bytes = plain.into_bytes();
    let encrypted = protect(&bytes).ok_or_else(|| "DPAPI protect failed".to_owned())?;
    bytes.fill(0);
    let path = token_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let tmp = tmp_path(&path);
    let result = std::fs::write(&tmp, &encrypted)
        .map_err(|e| e.to_string())
        .and_then(|()| std::fs::rename(&tmp, &path).map_err(|e| e.to_string()));
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// Reads the decrypted token pair. Never panics; malformed or oversized blobs are ignored.
pub fn load_tokens() -> (Option<String>, Option<String>) {
    use std::io::Read;
    let Ok(file) = std::fs::File::open(token_path()) else {
        return (None, None);
    };
    let mut bytes = Vec::new();
    if file
        .take(MAX_FILE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .is_err()
        || bytes.is_empty()
        || bytes.len() > MAX_FILE_BYTES
    {
        return (None, None);
    }
    match unprotect(&bytes).and_then(|p| String::from_utf8(p).ok()) {
        Some(raw) => parse_token_payload(&raw),
        None => (None, None),
    }
}

/// True when either token exists.
pub fn has_session() -> bool {
    let (a, r) = load_tokens();
    a.is_some() || r.is_some()
}

/// Deletes the encrypted token blob.
pub fn sign_out() -> bool {
    SIGNING_OUT.store(true, Ordering::Release);
    let ok = std::fs::remove_file(token_path()).is_ok();
    SIGNING_OUT.store(false, Ordering::Release);
    ok
}

/// Primary access token, if any (C4 `cursor_auth::token()`).
pub fn token() -> Option<String> {
    load_tokens().0
}

/// Returns true when a JWT expires within five minutes (`IsExpiringSoon`).
#[allow(non_snake_case)]
pub fn is_expiringSoon(jwt: &str) -> bool {
    let parts: Vec<&str> = jwt.split('.').collect();
    if parts.len() < 2 {
        return false;
    }
    let Some(payload) = decode_base64url(parts[1]) else {
        return false;
    };
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(&payload) else {
        return false;
    };
    let Some(exp) = v.get("exp").and_then(|x| {
        x.as_f64()
            .or_else(|| x.as_str().and_then(|s| s.trim().parse::<f64>().ok()))
    }) else {
        return false;
    };
    if !exp.is_finite() || !(-62_135_596_800.0..=253_402_300_799.0).contains(&exp) {
        return false;
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as f64)
        .unwrap_or(0.0);
    exp <= now + 300.0
}

/// Alias with idiomatic casing.
pub fn is_expiring_soon(jwt: &str) -> bool {
    is_expiringSoon(jwt)
}

/// Starts a browser PKCE login. Pass the returned `login_url` to the OS browser, then call
/// `sign_in_finish(&start)` on a background thread.
pub fn sign_in_start() -> SignInStart {
    // 32 bytes for the PKCE verifier + 16 bytes for a version-4 UUID, all from the CSPRNG.
    // Never fall back to time/PID/stack entropy: that would be predictable.
    let Some(seed) = random_bytes::<48>() else {
        // Fail closed: no usable verifier and no stale pending login that a later
        // `sign_in_finish()` could complete. Do not publish a broken URL.
        if let Ok(mut pending) = PENDING_LOGIN.lock() {
            *pending = None;
        }
        return SignInStart {
            verifier: String::new(),
            challenge: String::new(),
            uuid: String::new(),
            login_url: String::new(),
        };
    };
    let verifier = base64url(&seed[..32]);
    let challenge = pkce_challenge(&verifier);
    let b = &seed[32..];
    let uuid = format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-4{:x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        b[0],
        b[1],
        b[2],
        b[3],
        b[4],
        b[5],
        b[6] & 0x0f,
        b[7],
        (b[8] & 0x3f) | 0x80,
        b[9],
        b[10],
        b[11],
        b[12],
        b[13],
        b[14],
        b[15]
    );
    let login_url =
        format!("https://cursor.com/loginDeepControl?challenge={challenge}&uuid={uuid}&mode=login");
    let start = SignInStart {
        verifier,
        challenge,
        uuid,
        login_url,
    };
    if let Ok(mut pending) = PENDING_LOGIN.lock() {
        *pending = Some(start.clone());
    }
    start
}

/// Pure poll URL builder (kept separate for tests).
pub fn poll_url(uuid: &str, verifier: &str) -> String {
    format!("{API_BASE}/auth/poll?uuid={uuid}&verifier={verifier}")
}

/// C4 `sign_in_finish()`, polls using the most recent `sign_in_start()` challenge.
pub fn sign_in_finish() -> bool {
    let start = PENDING_LOGIN
        .lock()
        .ok()
        .and_then(|g| g.clone())
        .unwrap_or_else(sign_in_start);
    sign_in_finish_with(&start)
}

/// Polls the browser login every 2 s for up to 3 minutes. Returns `true` when tokens were saved.
pub fn sign_in_finish_with(start: &SignInStart) -> bool {
    let url = poll_url(&start.uuid, &start.verifier);
    let Some((host, path)) = split_https_url(&url) else {
        return false;
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(180);
    while std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_secs(2));
        if SIGNING_OUT.load(Ordering::Acquire) {
            return false;
        }
        // The verifier travels in-process as a WinHTTP request path, never in an argv.
        let Some((status, body)) =
            winhttp_request("GET", host, path, &[("User-Agent", "OpenTaskbar")], None)
        else {
            continue;
        };
        if !(200..300).contains(&status) {
            continue;
        }
        let text = String::from_utf8_lossy(&body);
        let (access, refresh) = parse_token_payload(&text);
        if let Some(access) = access {
            if let Err(err) = save_tokens(&access, refresh.as_deref()) {
                opentaskbar_core::log::warn(format!(
                    "Cursor sign-in: could not save tokens: {err}"
                ));
                return false;
            }
            return true;
        }
    }
    false
}

/// Parses an OAuth refresh response into a `RefreshResult` (pure).
pub fn parse_refresh_response(body: &str, old_refresh: &str) -> RefreshResult {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return RefreshResult {
            refresh_token: Some(old_refresh.to_owned()),
            ..Default::default()
        };
    };
    if v.get("shouldLogout").and_then(|x| x.as_bool()) == Some(true) {
        return RefreshResult {
            session_expired: true,
            ..Default::default()
        };
    }
    let access = v
        .get("access_token")
        .or_else(|| v.get("accessToken"))
        .and_then(|x| x.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    if access.is_none() {
        return RefreshResult {
            refresh_token: Some(old_refresh.to_owned()),
            ..Default::default()
        };
    }
    let refresh = v
        .get("refresh_token")
        .or_else(|| v.get("refreshToken"))
        .and_then(|x| x.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| old_refresh.to_owned());
    RefreshResult {
        access_token: access,
        refresh_token: Some(refresh),
        session_expired: false,
    }
}

#[cfg(test)]
#[path = "../tests/unit/cursor_auth_tests.rs"]
mod tests;
