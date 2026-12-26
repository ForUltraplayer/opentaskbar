use crate::telemetry::*;

// --- In-Process WinHTTP HTTPS Helper (delegates to `platform::http`) ---

/// Whether a response status warrants an immediate retry: only server errors. A 429 is not
/// retried within the same request, since retrying seconds later only extends the rate limit;
/// callers back off for the provider's `Retry-After` instead. The mere *presence* of
/// `Retry-After` never makes a response retryable.
pub fn is_retryable_status(status: u32) -> bool {
    (500..=599).contains(&status)
}

pub struct HttpCfg<'a> {
    method: &'a str,
    host: &'a str,
    path: &'a str,
    port: u16,
    headers: &'a [(&'a str, &'a str)],
    body: Option<&'a str>,
    timeouts: (i32, i32, i32, i32),
    /// Only AI full-detail requests need `Retry-After`; weather calls skip the extra query.
    retry_after: bool,
    follow_redirects: bool,
    max_response_bytes: usize,
}

pub struct HttpReply {
    pub(crate) status: u32,
    pub(crate) body: String,
    pub(crate) retry_after: Option<u32>,
}

/// One HTTPS request pipeline shared by `winhttp_get` and `winhttp_json`.
pub fn winhttp_request(cfg: &HttpCfg<'_>) -> Option<HttpReply> {
    let mut http_cfg = opentaskbar_platform::http::HttpCfg::new(HTTP_USER_AGENT);
    http_cfg.port = cfg.port;
    http_cfg.follow_redirects = cfg.follow_redirects;
    http_cfg.timeouts = [
        cfg.timeouts.0 as u32,
        cfg.timeouts.1 as u32,
        cfg.timeouts.2 as u32,
        cfg.timeouts.3 as u32,
    ];
    http_cfg.headers = cfg
        .headers
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
    if let Some(body) = cfg.body {
        http_cfg.body = body.as_bytes().to_vec();
    }
    http_cfg.max_response_bytes = Some(cfg.max_response_bytes);
    let mut raw = Vec::new();
    let (status, retry_after) = opentaskbar_platform::http::request_with_meta(
        &http_cfg,
        cfg.host,
        cfg.path,
        cfg.method,
        cfg.retry_after,
        |chunk| {
            raw.extend_from_slice(chunk);
            true
        },
    )?;
    Some(HttpReply {
        status,
        body: body_to_string(raw),
        retry_after,
    })
}

/// Converts a fully buffered response body into a `String`, reusing the buffer when it is
/// valid UTF-8 and keeping the historical lossy replacement otherwise.
fn body_to_string(raw: Vec<u8>) -> String {
    match String::from_utf8(raw) {
        Ok(text) => text,
        Err(error) => String::from_utf8_lossy(error.as_bytes()).into_owned(),
    }
}

/// Bounded response size for live symbol catalog feeds (4 MiB).
pub const CATALOG_MAX_BODY_BYTES: usize = 4 * 1024 * 1024;

/// GET for live symbol catalogs and slower public feeds (15 s timeouts, 4 MiB cap).
pub fn winhttp_get_catalog(
    host: &str,
    path: &str,
    extra_headers: &[(&str, &str)],
) -> Option<(u32, String)> {
    winhttp_request(&HttpCfg {
        method: "GET",
        host,
        path,
        port: HTTPS_PORT,
        headers: extra_headers,
        body: None,
        timeouts: HTTP_TIMEOUTS_AI,
        retry_after: false,
        follow_redirects: true,
        max_response_bytes: CATALOG_MAX_BODY_BYTES,
    })
    .map(|reply| (reply.status, reply.body))
}

/// Fast GET (weather / CLI snapshots). No `Retry-After` query, 4/4/5/6 s timeouts.
pub fn winhttp_get(
    host: &str,
    path: &str,
    extra_headers: &[(&str, &str)],
) -> Option<(u32, String)> {
    winhttp_request(&HttpCfg {
        method: "GET",
        host,
        path,
        port: HTTPS_PORT,
        headers: extra_headers,
        body: None,
        timeouts: HTTP_TIMEOUTS_FAST,
        retry_after: false,
        follow_redirects: true,
        max_response_bytes: HTTP_MAX_BODY_BYTES,
    })
    .map(|reply| (reply.status, reply.body))
}

/// Arbitrary method with optional UTF-8 body and `Retry-After` (AI full-detail requests).
pub fn winhttp_json(
    method: &str,
    host: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
) -> Option<(u32, String, Option<u32>)> {
    winhttp_request(&HttpCfg {
        method,
        host,
        path,
        port: HTTPS_PORT,
        headers,
        body,
        timeouts: HTTP_TIMEOUTS_AI,
        retry_after: true,
        follow_redirects: true,
        max_response_bytes: HTTP_MAX_BODY_BYTES,
    })
    .map(|reply| (reply.status, reply.body, reply.retry_after))
}

/// Authenticated fast GET: never follows redirects, keeping credentials on their host.
pub(super) fn winhttp_auth_get(
    host: &str,
    path: &str,
    extra_headers: &[(&str, &str)],
) -> Option<(u32, String)> {
    winhttp_request(&HttpCfg {
        method: "GET",
        host,
        path,
        port: HTTPS_PORT,
        headers: extra_headers,
        body: None,
        timeouts: HTTP_TIMEOUTS_FAST,
        retry_after: false,
        follow_redirects: false,
        max_response_bytes: HTTP_MAX_BODY_BYTES,
    })
    .map(|reply| (reply.status, reply.body))
}

/// Authenticated JSON request: never follows redirects, keeping credentials on their host.
pub(super) fn winhttp_auth_json(
    method: &str,
    host: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
) -> Option<(u32, String, Option<u32>)> {
    winhttp_request(&HttpCfg {
        method,
        host,
        path,
        port: HTTPS_PORT,
        headers,
        body,
        timeouts: HTTP_TIMEOUTS_AI,
        retry_after: true,
        follow_redirects: false,
        max_response_bytes: HTTP_MAX_BODY_BYTES,
    })
    .map(|reply| (reply.status, reply.body, reply.retry_after))
}

/// Developer API requests never follow redirects, keeping tokens on their configured host.
pub(super) fn winhttp_developer_json(
    host: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
) -> Option<(u32, String, Option<u32>)> {
    winhttp_request(&HttpCfg {
        method: if body.is_some() { "POST" } else { "GET" },
        host,
        path,
        port: HTTPS_PORT,
        headers,
        body,
        timeouts: HTTP_TIMEOUTS_FAST,
        retry_after: true,
        follow_redirects: false,
        max_response_bytes: HTTP_MAX_BODY_BYTES,
    })
    .map(|reply| (reply.status, reply.body, reply.retry_after))
}

// --- ISO-8601 parsing (Howard Hinnant's Gregorian algorithm) ---

/// Number of days in Gregorian `(year, month 1..=12)`.
const fn gregorian_days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0) {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
}

/// Converts a Gregorian `(year, month 1..=12, day 1..=31)` to days since 1970-01-01.
fn days_from_civil(year: i32, month: u32, day: u32) -> Option<i64> {
    if !(1..=12).contains(&month) || day == 0 || day > gregorian_days_in_month(year, month) {
        return None;
    }
    let y = i64::from(year) - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = i64::from(month);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
}

/// Parses an ISO-8601 date or timestamp (`YYYY-MM-DD`, `...Z`, `...+HH:MM`, `...-HH:MM`) into UTC Unix seconds.
#[must_use]
pub fn parse_iso8601_unix_secs(raw: &str) -> Option<i64> {
    // Integer parsing alone accepts a leading sign even inside a date or time.
    fn digits<T: std::str::FromStr>(part: &str) -> Option<T> {
        if !part.as_bytes().iter().all(u8::is_ascii_digit) {
            return None;
        }
        part.parse().ok()
    }

    let s = raw.trim();
    // ISO-8601 is ASCII. Rejecting anything else up front keeps every byte-index slice
    // below on a char boundary; provider JSON can contain multi-byte characters.
    if s.len() < 10 || !s.is_ascii() {
        return None;
    }
    let bytes = s.as_bytes();
    if bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let year = digits(&s[0..4])?;
    let month = digits(&s[5..7])?;
    let day = digits(&s[8..10])?;
    let days = days_from_civil(year, month, day)?;
    if s.len() == 10 {
        return Some(days * 86_400);
    }
    if !matches!(bytes[10], b'T' | b't' | b' ') || s.len() < 19 {
        return None;
    }
    if bytes[13] != b':' || bytes[16] != b':' {
        return None;
    }
    let hour: i64 = digits(&s[11..13])?;
    let minute: i64 = digits(&s[14..16])?;
    let second: i64 = digits(&s[17..19])?;
    if !(0..=23).contains(&hour) || !(0..=59).contains(&minute) || !(0..=60).contains(&second) {
        return None;
    }
    let mut rest = &s[19..];
    // Skip optional fractional seconds `.123456`.
    if let Some(after_dot) = rest.strip_prefix('.') {
        let fraction_len = after_dot.bytes().take_while(u8::is_ascii_digit).count();
        if fraction_len == 0 {
            return None;
        }
        rest = &after_dot[fraction_len..];
    }
    let tz_offset_secs: i64 = if rest.is_empty() || rest.eq_ignore_ascii_case("z") {
        0
    } else if rest.starts_with('+') || rest.starts_with('-') {
        let sign = if rest.starts_with('-') { -1i64 } else { 1i64 };
        let tz = &rest[1..];
        let th: i64 = digits(tz.get(..2)?)?;
        let tm: i64 = match &tz[2..] {
            "" => 0,
            mm if mm.len() == 2 => digits(mm)?,
            mm if mm.len() == 3 && mm.starts_with(':') => digits(&mm[1..])?,
            _ => return None,
        };
        if !(0..=23).contains(&th) || !(0..=59).contains(&tm) {
            return None;
        }
        sign * (th * 3_600 + tm * 60)
    } else {
        return None;
    };
    Some(days * 86_400 + hour * 3_600 + minute * 60 + second.min(59) - tz_offset_secs)
}

#[cfg(test)]
mod body_tests {
    use super::body_to_string;

    #[test]
    fn valid_utf8_bodies_are_converted_without_replacement() {
        let text = "{\"city\":\"Kadıköy\"}";
        assert_eq!(body_to_string(text.as_bytes().to_vec()), text);
    }

    #[test]
    fn invalid_utf8_stays_lossy_like_before() {
        assert_eq!(body_to_string(vec![b'a', 0xff, b'b']), "a\u{fffd}b");
    }
}
