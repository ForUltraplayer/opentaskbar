//! Google OAuth authorization-code flow for the Gmail widget.
//!
//! Modelled on `outlook_auth`: a public native client using the system browser,
//! PKCE, a loopback callback, and no client secret. The requested scope grants
//! mailbox metadata only (unread counts), never message bodies. Tokens are
//! returned to the caller for DPAPI storage.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::Value;
use sha2::{Digest, Sha256};
use windows_sys::Win32::Security::Cryptography::{
    BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom,
};

const TOKEN_HOST: &str = "oauth2.googleapis.com";
const TOKEN_PATH: &str = "/token";
const SCOPES: &str = "https://www.googleapis.com/auth/gmail.metadata openid email";
const MAX_CALLBACK_BYTES: usize = 16 * 1024;
const MAX_TOKEN_RESPONSE_BYTES: usize = 256 * 1024;
const CALLBACK_TIMEOUT: Duration = Duration::from_mins(3);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GoogleTokens {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_at_unix: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GoogleAuthError {
    InvalidClientId,
    RandomUnavailable,
    ListenerUnavailable,
    CallbackTimeout,
    CallbackInvalid,
    ProviderRejected,
    RequestFailed,
    InvalidTokenResponse,
}

/// Runs a system-browser PKCE sign-in and redeems the authorization code in-process.
pub fn authorize(client_id: &str) -> Result<GoogleTokens, GoogleAuthError> {
    let client_id = opentaskbar_core::settings::normalized_google_client_id(client_id)
        .ok_or(GoogleAuthError::InvalidClientId)?;
    let listener =
        TcpListener::bind(("localhost", 0)).map_err(|_| GoogleAuthError::ListenerUnavailable)?;
    listener
        .set_nonblocking(true)
        .map_err(|_| GoogleAuthError::ListenerUnavailable)?;
    let port = listener
        .local_addr()
        .map_err(|_| GoogleAuthError::ListenerUnavailable)?
        .port();
    let redirect_uri = format!("http://localhost:{port}/");
    let verifier = random_base64url::<32>()?;
    let state = random_base64url::<32>()?;
    let challenge = base64url(&Sha256::digest(verifier.as_bytes()));
    let url = authorization_url(&client_id, &redirect_uri, &state, &challenge);

    crate::pins::launch(url);
    let code = receive_authorization_code(&listener, &state)?;
    exchange_code(&client_id, &redirect_uri, &code, &verifier)
}

/// Refreshes an access token without opening a browser. Google does not always
/// re-issue a refresh token on refresh, so the previous one is kept as fallback.
pub fn refresh(client_id: &str, refresh_token: &str) -> Result<GoogleTokens, GoogleAuthError> {
    let client_id = opentaskbar_core::settings::normalized_google_client_id(client_id)
        .ok_or(GoogleAuthError::InvalidClientId)?;
    if refresh_token.is_empty() || refresh_token.len() > 16 * 1024 {
        return Err(GoogleAuthError::InvalidTokenResponse);
    }
    let body = form_body(&[
        ("client_id", &client_id),
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh_token),
    ]);
    request_tokens(&body, Some(refresh_token))
}

fn exchange_code(
    client_id: &str,
    redirect_uri: &str,
    code: &str,
    verifier: &str,
) -> Result<GoogleTokens, GoogleAuthError> {
    let body = form_body(&[
        ("client_id", client_id),
        ("grant_type", "authorization_code"),
        ("code", code),
        ("redirect_uri", redirect_uri),
        ("code_verifier", verifier),
    ]);
    request_tokens(&body, None)
}

fn request_tokens(
    body: &str,
    fallback_refresh_token: Option<&str>,
) -> Result<GoogleTokens, GoogleAuthError> {
    let mut cfg = crate::http::HttpCfg::new("OpenTaskbar");
    cfg.timeouts = [5_000, 5_000, 15_000, 20_000];
    cfg.headers = vec![(
        "Content-Type".to_owned(),
        "application/x-www-form-urlencoded".to_owned(),
    )];
    cfg.body = body.as_bytes().to_vec();
    cfg.max_response_bytes = Some(MAX_TOKEN_RESPONSE_BYTES);
    let mut response = Vec::new();
    let status = crate::http::request(&cfg, TOKEN_HOST, TOKEN_PATH, "POST", |chunk| {
        response.extend_from_slice(chunk);
    })
    .ok_or(GoogleAuthError::RequestFailed)?;
    if !(200..300).contains(&status) {
        return Err(GoogleAuthError::ProviderRejected);
    }
    parse_token_response(&response, fallback_refresh_token)
}

fn parse_token_response(
    body: &[u8],
    fallback_refresh_token: Option<&str>,
) -> Result<GoogleTokens, GoogleAuthError> {
    if body.is_empty() || body.len() > MAX_TOKEN_RESPONSE_BYTES {
        return Err(GoogleAuthError::InvalidTokenResponse);
    }
    let value: Value =
        serde_json::from_slice(body).map_err(|_| GoogleAuthError::InvalidTokenResponse)?;
    let access_token = value
        .get("access_token")
        .and_then(Value::as_str)
        .filter(|token| !token.is_empty() && token.len() <= 16 * 1024)
        .ok_or(GoogleAuthError::InvalidTokenResponse)?
        .to_owned();
    let refresh_token = value
        .get("refresh_token")
        .and_then(Value::as_str)
        .filter(|token| !token.is_empty() && token.len() <= 16 * 1024)
        .map(ToOwned::to_owned)
        .or_else(|| fallback_refresh_token.map(ToOwned::to_owned))
        .ok_or(GoogleAuthError::InvalidTokenResponse)?;
    let expires_in = value
        .get("expires_in")
        .and_then(Value::as_u64)
        .filter(|seconds| (60..=86_400).contains(seconds))
        .ok_or(GoogleAuthError::InvalidTokenResponse)?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| GoogleAuthError::InvalidTokenResponse)?
        .as_secs();
    let expires_at_unix = now
        .checked_add(expires_in)
        .ok_or(GoogleAuthError::InvalidTokenResponse)?;
    Ok(GoogleTokens {
        access_token,
        refresh_token,
        expires_at_unix,
    })
}

fn authorization_url(client_id: &str, redirect_uri: &str, state: &str, challenge: &str) -> String {
    let params = [
        ("client_id", client_id),
        ("response_type", "code"),
        ("redirect_uri", redirect_uri),
        ("scope", SCOPES),
        ("state", state),
        ("code_challenge", challenge),
        ("code_challenge_method", "S256"),
        ("access_type", "offline"),
        ("prompt", "consent select_account"),
    ];
    format!(
        "https://accounts.google.com/o/oauth2/v2/auth?{}",
        params
            .iter()
            .map(|(key, value)| format!("{key}={}", percent_encode(value)))
            .collect::<Vec<_>>()
            .join("&")
    )
}

fn form_body(params: &[(&str, &str)]) -> String {
    params
        .iter()
        .map(|(key, value)| format!("{}={}", percent_encode(key), percent_encode(value)))
        .collect::<Vec<_>>()
        .join("&")
}

fn percent_encode(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(char::from(byte));
        } else {
            use std::fmt::Write;
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
}

fn random_base64url<const N: usize>() -> Result<String, GoogleAuthError> {
    let mut bytes = [0_u8; N];
    // SAFETY: the system-preferred RNG accepts a null algorithm handle and writes exactly N bytes.
    let status = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            bytes.as_mut_ptr(),
            u32::try_from(bytes.len()).map_err(|_| GoogleAuthError::RandomUnavailable)?,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    if status != 0 {
        return Err(GoogleAuthError::RandomUnavailable);
    }
    Ok(base64url(&bytes))
}

fn base64url(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut output = String::with_capacity((bytes.len() * 4).div_ceil(3));
    for chunk in bytes.chunks(3) {
        let first = chunk[0];
        let second = *chunk.get(1).unwrap_or(&0);
        let third = *chunk.get(2).unwrap_or(&0);
        output.push(char::from(ALPHABET[(first >> 2) as usize]));
        output.push(char::from(
            ALPHABET[(((first & 0x03) << 4) | (second >> 4)) as usize],
        ));
        if chunk.len() > 1 {
            output.push(char::from(
                ALPHABET[(((second & 0x0f) << 2) | (third >> 6)) as usize],
            ));
        }
        if chunk.len() > 2 {
            output.push(char::from(ALPHABET[(third & 0x3f) as usize]));
        }
    }
    output
}

fn receive_authorization_code(
    listener: &TcpListener,
    expected_state: &str,
) -> Result<String, GoogleAuthError> {
    let deadline = Instant::now() + CALLBACK_TIMEOUT;
    while Instant::now() < deadline {
        match listener.accept() {
            Ok((mut stream, address)) if address.ip().is_loopback() => {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let request = read_request_target(&mut stream);
                match request.and_then(|target| parse_callback_target(&target, expected_state)) {
                    Ok(CallbackResult::Code(code)) => {
                        respond_to_browser(&mut stream, true);
                        return Ok(code);
                    }
                    Ok(CallbackResult::Rejected) => {
                        respond_to_browser(&mut stream, false);
                        return Err(GoogleAuthError::ProviderRejected);
                    }
                    Err(GoogleAuthError::CallbackInvalid) => {
                        respond_to_browser(&mut stream, false);
                    }
                    Err(error) => return Err(error),
                }
            }
            Ok((mut stream, _)) => respond_to_browser(&mut stream, false),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(_) => return Err(GoogleAuthError::CallbackInvalid),
        }
    }
    Err(GoogleAuthError::CallbackTimeout)
}

fn read_request_target(stream: &mut TcpStream) -> Result<String, GoogleAuthError> {
    let mut request = Vec::with_capacity(1024);
    let mut chunk = [0_u8; 512];
    while request.len() < MAX_CALLBACK_BYTES {
        let count = stream
            .read(&mut chunk)
            .map_err(|_| GoogleAuthError::CallbackInvalid)?;
        if count == 0 {
            break;
        }
        request.extend_from_slice(&chunk[..count]);
        if request.windows(4).any(|window| window == b"\r\n\r\n") {
            break;
        }
    }
    if request.len() >= MAX_CALLBACK_BYTES {
        return Err(GoogleAuthError::CallbackInvalid);
    }
    let line = request
        .split(|byte| *byte == b'\n')
        .next()
        .ok_or(GoogleAuthError::CallbackInvalid)?;
    let line = std::str::from_utf8(line).map_err(|_| GoogleAuthError::CallbackInvalid)?;
    let mut fields = line.trim_end_matches('\r').split_ascii_whitespace();
    let method = fields.next().ok_or(GoogleAuthError::CallbackInvalid)?;
    let target = fields.next().ok_or(GoogleAuthError::CallbackInvalid)?;
    let version = fields.next().ok_or(GoogleAuthError::CallbackInvalid)?;
    if method != "GET" || !version.starts_with("HTTP/1.") || fields.next().is_some() {
        return Err(GoogleAuthError::CallbackInvalid);
    }
    Ok(target.to_owned())
}

#[derive(Debug, PartialEq, Eq)]
enum CallbackResult {
    Code(String),
    Rejected,
}

fn parse_callback_target(
    target: &str,
    expected_state: &str,
) -> Result<CallbackResult, GoogleAuthError> {
    if !target.starts_with("/?") || target.len() > 12 * 1024 {
        return Err(GoogleAuthError::CallbackInvalid);
    }
    let query = target
        .split_once('?')
        .map(|(_, query)| query)
        .ok_or(GoogleAuthError::CallbackInvalid)?;
    let mut state = None;
    let mut code = None;
    let mut rejected = false;
    for item in query.split('&') {
        let Some((key, value)) = item.split_once('=') else {
            continue;
        };
        let key = percent_decode(key).ok_or(GoogleAuthError::CallbackInvalid)?;
        let value = percent_decode(value).ok_or(GoogleAuthError::CallbackInvalid)?;
        match key.as_str() {
            "state" => state = Some(value),
            "code" => code = Some(value),
            "error" => rejected = true,
            _ => {}
        }
    }
    if state.as_deref() != Some(expected_state) {
        return Err(GoogleAuthError::CallbackInvalid);
    }
    if rejected {
        return Ok(CallbackResult::Rejected);
    }
    let code = code
        .filter(|value| !value.is_empty() && value.len() <= 8 * 1024)
        .filter(|value| !value.chars().any(char::is_control))
        .ok_or(GoogleAuthError::CallbackInvalid)?;
    Ok(CallbackResult::Code(code))
}

fn percent_decode(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => {
                decoded.push(b' ');
                index += 1;
            }
            b'%' if index + 2 < bytes.len() => {
                let high = hex_value(bytes[index + 1])?;
                let low = hex_value(bytes[index + 2])?;
                decoded.push((high << 4) | low);
                index += 3;
            }
            b'%' => return None,
            byte => {
                decoded.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8(decoded).ok()
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn respond_to_browser(stream: &mut TcpStream, succeeded: bool) {
    let message = if succeeded {
        opentaskbar_core::i18n::t(opentaskbar_core::i18n::Key::EmailBrowserAuthSuccess)
    } else {
        opentaskbar_core::i18n::t(opentaskbar_core::i18n::Key::EmailBrowserAuthFailure)
    };
    let message = message
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;");
    let body = format!(
        "<!doctype html><meta charset=\"utf-8\"><title>OpenTaskbar</title><p>{message}</p>"
    );
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n{}",
        body.len(),
        body
    );
    let _ = stream.write_all(response.as_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authorization_url_requests_only_metadata_scope() {
        let url = authorization_url(
            "123-abc.apps.googleusercontent.com",
            "http://localhost:43210/",
            "state",
            "challenge",
        );
        assert!(url.starts_with("https://accounts.google.com/o/oauth2/v2/auth?"));
        assert!(url.contains("redirect_uri=http%3A%2F%2Flocalhost%3A43210%2F"));
        assert!(url.contains(
            "scope=https%3A%2F%2Fwww.googleapis.com%2Fauth%2Fgmail.metadata%20openid%20email"
        ));
        assert!(url.contains("code_challenge_method=S256"));
        assert!(url.contains("access_type=offline"));
        assert!(!url.contains("gmail.readonly"));
        assert!(!url.contains("mail.google.com"));
    }

    #[test]
    fn callback_requires_the_original_state_and_a_bounded_code() {
        assert!(matches!(
            parse_callback_target("/?code=abc&state=expected", "expected"),
            Ok(CallbackResult::Code(code)) if code == "abc"
        ));
        assert_eq!(
            parse_callback_target("/?code=abc&state=other", "expected").err(),
            Some(GoogleAuthError::CallbackInvalid)
        );
        assert_eq!(
            parse_callback_target("/?error=access_denied&state=expected", "expected"),
            Ok(CallbackResult::Rejected)
        );
    }

    #[test]
    fn token_response_parsing_keeps_the_fallback_refresh_token() {
        let tokens = parse_token_response(
            br#"{"access_token":"access","refresh_token":"refresh","expires_in":3600}"#,
            None,
        )
        .unwrap();
        assert_eq!(tokens.access_token, "access");
        assert_eq!(tokens.refresh_token, "refresh");
        // Google refresh responses often omit a new refresh token.
        let refreshed = parse_token_response(
            br#"{"access_token":"new-access","expires_in":3600}"#,
            Some("old-refresh"),
        )
        .unwrap();
        assert_eq!(refreshed.refresh_token, "old-refresh");
        assert_eq!(
            parse_token_response(br#"{"access_token":"missing-refresh"}"#, None),
            Err(GoogleAuthError::InvalidTokenResponse)
        );
        assert_eq!(percent_encode("a b!"), "a%20b%21");
    }
}
