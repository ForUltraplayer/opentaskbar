//! Microsoft identity platform authorization-code flow for the Outlook widget.
//!
//! This is a public native client: it uses the system browser, PKCE, a loopback callback,
//! and no client secret. OAuth tokens are returned to the caller for DPAPI storage.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::Value;
use sha2::{Digest, Sha256};
use windows_sys::Win32::Security::Cryptography::{
    BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom,
};

const AUTHORITY: &str = "login.microsoftonline.com";
const AUTH_PATH: &str = "/common/oauth2/v2.0/authorize";
const TOKEN_PATH: &str = "/common/oauth2/v2.0/token";
const SCOPES: &str = "offline_access User.Read Mail.ReadBasic";
const MAX_CALLBACK_BYTES: usize = 16 * 1024;
const MAX_TOKEN_RESPONSE_BYTES: usize = 256 * 1024;
const CALLBACK_TIMEOUT: Duration = Duration::from_mins(3);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutlookTokens {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_at_unix: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutlookAuthError {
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
pub fn authorize(client_id: &str) -> Result<OutlookTokens, OutlookAuthError> {
    let client_id = opentaskbar_core::settings::normalized_microsoft_client_id(client_id)
        .ok_or(OutlookAuthError::InvalidClientId)?;
    let listener =
        TcpListener::bind(("localhost", 0)).map_err(|_| OutlookAuthError::ListenerUnavailable)?;
    listener
        .set_nonblocking(true)
        .map_err(|_| OutlookAuthError::ListenerUnavailable)?;
    let port = listener
        .local_addr()
        .map_err(|_| OutlookAuthError::ListenerUnavailable)?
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

/// Refreshes an access token without opening a browser. A public client must not send a secret.
pub fn refresh(client_id: &str, refresh_token: &str) -> Result<OutlookTokens, OutlookAuthError> {
    let client_id = opentaskbar_core::settings::normalized_microsoft_client_id(client_id)
        .ok_or(OutlookAuthError::InvalidClientId)?;
    if refresh_token.is_empty() || refresh_token.len() > 16 * 1024 {
        return Err(OutlookAuthError::InvalidTokenResponse);
    }
    let body = form_body(&[
        ("client_id", &client_id),
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh_token),
        ("scope", SCOPES),
    ]);
    request_tokens(&body)
}

fn exchange_code(
    client_id: &str,
    redirect_uri: &str,
    code: &str,
    verifier: &str,
) -> Result<OutlookTokens, OutlookAuthError> {
    let body = form_body(&[
        ("client_id", client_id),
        ("grant_type", "authorization_code"),
        ("code", code),
        ("redirect_uri", redirect_uri),
        ("code_verifier", verifier),
        ("scope", SCOPES),
    ]);
    request_tokens(&body)
}

fn request_tokens(body: &str) -> Result<OutlookTokens, OutlookAuthError> {
    let mut cfg = crate::http::HttpCfg::new("OpenTaskbar");
    cfg.timeouts = [5_000, 5_000, 15_000, 20_000];
    cfg.headers = vec![(
        "Content-Type".to_owned(),
        "application/x-www-form-urlencoded".to_owned(),
    )];
    cfg.body = body.as_bytes().to_vec();
    cfg.max_response_bytes = Some(MAX_TOKEN_RESPONSE_BYTES);
    let mut response = Vec::new();
    let status = crate::http::request(&cfg, AUTHORITY, TOKEN_PATH, "POST", |chunk| {
        response.extend_from_slice(chunk);
    })
    .ok_or(OutlookAuthError::RequestFailed)?;
    if !(200..300).contains(&status) {
        return Err(OutlookAuthError::ProviderRejected);
    }
    parse_token_response(&response)
}

fn parse_token_response(body: &[u8]) -> Result<OutlookTokens, OutlookAuthError> {
    if body.is_empty() || body.len() > MAX_TOKEN_RESPONSE_BYTES {
        return Err(OutlookAuthError::InvalidTokenResponse);
    }
    let value: Value =
        serde_json::from_slice(body).map_err(|_| OutlookAuthError::InvalidTokenResponse)?;
    let access_token = value
        .get("access_token")
        .and_then(Value::as_str)
        .filter(|token| !token.is_empty() && token.len() <= 16 * 1024)
        .ok_or(OutlookAuthError::InvalidTokenResponse)?
        .to_owned();
    let refresh_token = value
        .get("refresh_token")
        .and_then(Value::as_str)
        .filter(|token| !token.is_empty() && token.len() <= 16 * 1024)
        .ok_or(OutlookAuthError::InvalidTokenResponse)?
        .to_owned();
    let expires_in = value
        .get("expires_in")
        .and_then(Value::as_u64)
        .filter(|seconds| (60..=86_400).contains(seconds))
        .ok_or(OutlookAuthError::InvalidTokenResponse)?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| OutlookAuthError::InvalidTokenResponse)?
        .as_secs();
    let expires_at_unix = now
        .checked_add(expires_in)
        .ok_or(OutlookAuthError::InvalidTokenResponse)?;
    Ok(OutlookTokens {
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
        ("response_mode", "query"),
        ("scope", SCOPES),
        ("state", state),
        ("code_challenge", challenge),
        ("code_challenge_method", "S256"),
        ("prompt", "select_account"),
    ];
    format!(
        "https://{AUTHORITY}{AUTH_PATH}?{}",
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

fn random_base64url<const N: usize>() -> Result<String, OutlookAuthError> {
    let mut bytes = [0_u8; N];
    // SAFETY: the system-preferred RNG accepts a null algorithm handle and writes exactly N bytes.
    let status = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            bytes.as_mut_ptr(),
            u32::try_from(bytes.len()).map_err(|_| OutlookAuthError::RandomUnavailable)?,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    if status != 0 {
        return Err(OutlookAuthError::RandomUnavailable);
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
) -> Result<String, OutlookAuthError> {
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
                        return Err(OutlookAuthError::ProviderRejected);
                    }
                    Err(OutlookAuthError::CallbackInvalid) => {
                        respond_to_browser(&mut stream, false);
                    }
                    Err(error) => return Err(error),
                }
            }
            Ok((mut stream, _)) => respond_to_browser(&mut stream, false),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(_) => return Err(OutlookAuthError::CallbackInvalid),
        }
    }
    Err(OutlookAuthError::CallbackTimeout)
}

fn read_request_target(stream: &mut TcpStream) -> Result<String, OutlookAuthError> {
    let mut request = Vec::with_capacity(1024);
    let mut chunk = [0_u8; 512];
    while request.len() < MAX_CALLBACK_BYTES {
        let count = stream
            .read(&mut chunk)
            .map_err(|_| OutlookAuthError::CallbackInvalid)?;
        if count == 0 {
            break;
        }
        request.extend_from_slice(&chunk[..count]);
        if request.windows(4).any(|window| window == b"\r\n\r\n") {
            break;
        }
    }
    if request.len() >= MAX_CALLBACK_BYTES {
        return Err(OutlookAuthError::CallbackInvalid);
    }
    let line = request
        .split(|byte| *byte == b'\n')
        .next()
        .ok_or(OutlookAuthError::CallbackInvalid)?;
    let line = std::str::from_utf8(line).map_err(|_| OutlookAuthError::CallbackInvalid)?;
    let mut fields = line.trim_end_matches('\r').split_ascii_whitespace();
    let method = fields.next().ok_or(OutlookAuthError::CallbackInvalid)?;
    let target = fields.next().ok_or(OutlookAuthError::CallbackInvalid)?;
    let version = fields.next().ok_or(OutlookAuthError::CallbackInvalid)?;
    if method != "GET" || !version.starts_with("HTTP/1.") || fields.next().is_some() {
        return Err(OutlookAuthError::CallbackInvalid);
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
) -> Result<CallbackResult, OutlookAuthError> {
    if !target.starts_with("/?") || target.len() > 12 * 1024 {
        return Err(OutlookAuthError::CallbackInvalid);
    }
    let query = target
        .split_once('?')
        .map(|(_, query)| query)
        .ok_or(OutlookAuthError::CallbackInvalid)?;
    let mut state = None;
    let mut code = None;
    let mut rejected = false;
    for item in query.split('&') {
        let Some((key, value)) = item.split_once('=') else {
            continue;
        };
        let key = percent_decode(key).ok_or(OutlookAuthError::CallbackInvalid)?;
        let value = percent_decode(value).ok_or(OutlookAuthError::CallbackInvalid)?;
        match key.as_str() {
            "state" => state = Some(value),
            "code" => code = Some(value),
            "error" => rejected = true,
            _ => {}
        }
    }
    if state.as_deref() != Some(expected_state) {
        return Err(OutlookAuthError::CallbackInvalid);
    }
    if rejected {
        return Ok(CallbackResult::Rejected);
    }
    let code = code
        .filter(|value| !value.is_empty() && value.len() <= 8 * 1024)
        .filter(|value| !value.chars().any(char::is_control))
        .ok_or(OutlookAuthError::CallbackInvalid)?;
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
    fn authorization_url_requests_only_required_delegated_scopes() {
        let url = authorization_url(
            "01234567-89ab-cdef-0123-456789abcdef",
            "http://localhost:43210/",
            "state",
            "challenge",
        );
        assert!(url.contains("redirect_uri=http%3A%2F%2Flocalhost%3A43210%2F"));
        assert!(url.contains("scope=offline_access%20User.Read%20Mail.ReadBasic"));
        assert!(url.contains("code_challenge_method=S256"));
        assert!(url.contains("prompt=select_account"));
        assert!(!url.contains("Mail.Read%20"));
    }

    #[test]
    fn callback_requires_the_original_state_and_a_bounded_code() {
        assert!(matches!(
            parse_callback_target("/?code=abc&state=expected", "expected"),
            Ok(CallbackResult::Code(code)) if code == "abc"
        ));
        assert_eq!(
            parse_callback_target("/?code=abc&state=other", "expected").err(),
            Some(OutlookAuthError::CallbackInvalid)
        );
        assert_eq!(
            parse_callback_target("/?error=access_denied&state=expected", "expected"),
            Ok(CallbackResult::Rejected)
        );
        assert_eq!(
            parse_callback_target("/?code=%0A&state=expected", "expected").err(),
            Some(OutlookAuthError::CallbackInvalid)
        );
    }

    #[test]
    fn percent_encoding_and_token_response_parsing_are_bounded() {
        assert_eq!(percent_encode("a b!"), "a%20b%21");
        assert_eq!(
            form_body(&[("scope", "offline_access User.Read")]),
            "scope=offline_access%20User.Read"
        );
        let tokens = parse_token_response(
            br#"{"access_token":"access","refresh_token":"refresh","expires_in":3600}"#,
        )
        .unwrap();
        assert_eq!(tokens.access_token, "access");
        assert_eq!(tokens.refresh_token, "refresh");
        assert_eq!(
            parse_token_response(br#"{"access_token":"missing-refresh"}"#),
            Err(OutlookAuthError::InvalidTokenResponse)
        );
    }
}
