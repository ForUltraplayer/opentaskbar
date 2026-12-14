//! Zero-OAuth RFC 5545 (`.ics`) calendar telemetry engine.
//!
//! Fetches user-configured HTTPS `.ics` URLs (stored via Windows DPAPI so private iCal tokens
//! never touch plain settings files or logs) or local `.ics` files, expands bounded recurrences,
//! extracts validated HTTPS video-meeting links, and computes the current schedule mood.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use opentaskbar_core::{civil_from_days, days_from_civil};

use super::{local_utc_offset_secs, read_dpapi_secret, winhttp_calendar_ics};

/// DPAPI secret key used to store private HTTPS `.ics` calendar feed URLs.
pub const CALENDAR_ICS_URL_SECRET_KEY: &str = "calendar_ics_url";

/// Maximum local `.ics` file size (2 MiB), matching the HTTPS body cap.
pub const CALENDAR_MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;

/// Maximum accepted length of a calendar HTTPS URL or meeting URL.
pub const CALENDAR_MAX_URL_LEN: usize = 2048;

/// Maximum accepted length of a local `.ics` file path.
pub const CALENDAR_MAX_PATH_LEN: usize = 512;

/// Live view lookback for `.ics` events (2 hours).
pub const CALENDAR_WINDOW_PAST_SECS: i64 = 2 * 3600;

/// Live view lookahead for `.ics` events (48 hours).
pub const CALENDAR_WINDOW_FUTURE_SECS: i64 = 48 * 3600;

/// Lead time (15 minutes) at which the calendar transitions to [`CalendarMood::UpcomingSoon`].
pub const CALENDAR_SOON_THRESHOLD_SECS: i64 = 15 * 60;

/// Maximum upcoming events returned for flyout timeline rendering.
pub const CALENDAR_MAX_UPCOMING_EVENTS: usize = 5;

const SECONDS_PER_DAY: i64 = 86_400;
const CALENDAR_GRID_PAST_DAYS: i64 = 45;
const CALENDAR_GRID_FUTURE_DAYS: i64 = 90;
const MAX_EXPANDED_EVENTS: usize = 1_000;
const MAX_RRULE_ITERATIONS: usize = 10_000;
const MAX_VEVENTS_PARSED: usize = 4_000;

/// Schedule urgency mood driving the Calendar widget's atmospheric surface and motif.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CalendarMood {
    /// A timed meeting is in progress right now.
    InMeeting,
    /// The next timed meeting starts within 15 minutes.
    UpcomingSoon,
    /// The next timed meeting starts later today.
    UpcomingLater,
    /// No more timed meetings today.
    #[default]
    Free,
}

impl CalendarMood {
    pub const ALL: [Self; 4] = [
        Self::InMeeting,
        Self::UpcomingSoon,
        Self::UpcomingLater,
        Self::Free,
    ];
}

/// Recognized video-conferencing provider extracted from a calendar event.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MeetingProvider {
    GoogleMeet,
    Zoom,
    Teams,
    Webex,
    Discord,
    Jitsi,
    Whereby,
    CalCom,
}

impl MeetingProvider {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::GoogleMeet => "Google Meet",
            Self::Zoom => "Zoom",
            Self::Teams => "Teams",
            Self::Webex => "Webex",
            Self::Discord => "Discord",
            Self::Jitsi => "Jitsi",
            Self::Whereby => "Whereby",
            Self::CalCom => "Cal.com",
        }
    }
}

/// Validated HTTPS video-meeting link associated with a calendar event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MeetingLink {
    pub provider: MeetingProvider,
    pub url: String,
}

/// One concrete (expanded) calendar event occurrence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CalendarEvent {
    pub uid: String,
    pub summary: String,
    pub start_unix: i64,
    pub end_unix: i64,
    pub all_day: bool,
    pub location: Option<String>,
    pub meeting: Option<MeetingLink>,
}

/// Evaluated live view of the user's calendar at a given instant.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CalendarView {
    pub mood: CalendarMood,
    pub current: Option<CalendarEvent>,
    pub next: Option<CalendarEvent>,
    pub upcoming: Vec<CalendarEvent>,
    pub minutes_until_next: Option<i64>,
    pub minutes_remaining: Option<i64>,
}

/// Classified user input for the calendar source setting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CalendarSourceKind {
    HttpsUrl(String),
    LocalFile(PathBuf),
}

/// Result of fetching and parsing a calendar feed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CalendarFetchResult {
    pub events: Vec<CalendarEvent>,
    pub etag: Option<String>,
    pub not_modified: bool,
}

/// Error returned when fetching or reading a calendar feed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CalendarError {
    Unconfigured,
    InvalidSource,
    Unauthorized,
    NotFound,
    FileNotFound,
    FileTooLarge,
    RateLimited(Duration),
    Unavailable,
    ParseError,
}

/// Strictly validates that `url` is a well-formed `https://` URL safe to fetch or launch via shell.
#[must_use]
pub fn is_safe_https_url(url: &str) -> bool {
    if url.is_empty() || url.len() > CALENDAR_MAX_URL_LEN {
        return false;
    }
    if url.bytes().any(|b| {
        b <= 0x20 || b == 0x7f || matches!(b, b'<' | b'>' | b'"' | b'\'' | b'`' | b'\\' | b'|')
    }) {
        return false;
    }
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    if !scheme.eq_ignore_ascii_case("https") || rest.is_empty() {
        return false;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return false;
    }
    let Some((host, port, secure, _path)) = opentaskbar_platform::http::parse_url(url) else {
        return false;
    };
    if !secure || port == 0 || host.is_empty() || host.starts_with('.') || host.ends_with('.') {
        return false;
    }
    host.bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'[' | b']' | b':'))
}

/// Classifies a user-supplied calendar input as either a validated HTTPS `.ics` URL or a local `.ics` file path.
#[must_use]
pub fn classify_calendar_source(input: &str) -> Option<CalendarSourceKind> {
    let trimmed = input.trim().trim_matches('"');
    if trimmed.is_empty() {
        return None;
    }
    if trimmed
        .get(..8)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("https://"))
    {
        return is_safe_https_url(trimmed)
            .then(|| CalendarSourceKind::HttpsUrl(trimmed.to_owned()));
    }
    // Reject non-HTTPS URI schemes such as `http://`, `file://`, `webcal://`, `javascript:`.
    if trimmed.contains("://") {
        return None;
    }
    if trimmed.len() > CALENDAR_MAX_PATH_LEN || trimmed.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return None;
    }
    let path = Path::new(trimmed);
    let ext = path.extension().and_then(|e| e.to_str())?;
    if !ext.eq_ignore_ascii_case("ics") && !ext.eq_ignore_ascii_case("ical") {
        return None;
    }
    Some(CalendarSourceKind::LocalFile(path.to_path_buf()))
}

/// Returns whether a user-entered string is a valid calendar source (HTTPS URL or local `.ics` path).
#[must_use]
pub fn is_valid_calendar_source(input: &str) -> bool {
    classify_calendar_source(input).is_some()
}

/// Current Unix timestamp in seconds.
#[must_use]
pub fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs().min(i64::MAX as u64) as i64)
}

/// Fetches and parses the configured calendar feed (DPAPI HTTPS URL takes precedence over local path).
///
/// The URL and raw `.ics` contents are never logged.
pub fn fetch_calendar_source(
    local_path: &str,
    etag: Option<&str>,
    now_unix: i64,
) -> Result<CalendarFetchResult, CalendarError> {
    let local_offset = local_utc_offset_secs();
    if let Some(secret_url) = read_dpapi_secret(CALENDAR_ICS_URL_SECRET_KEY) {
        let trimmed = secret_url.trim();
        if !is_safe_https_url(trimmed) {
            return Err(CalendarError::InvalidSource);
        }
        let Some((host, port, true, path)) = opentaskbar_platform::http::parse_url(trimmed) else {
            return Err(CalendarError::InvalidSource);
        };
        let (status, body, retry_after, next_etag) =
            winhttp_calendar_ics(&host, port, &path, etag).ok_or(CalendarError::Unavailable)?;
        return match status {
            304 => Ok(CalendarFetchResult {
                events: Vec::new(),
                etag: next_etag.or_else(|| etag.map(str::to_owned)),
                not_modified: true,
            }),
            200..=299 => {
                if !looks_like_icalendar(&body) {
                    return Err(CalendarError::ParseError);
                }
                let events = parse_ics_window(&body, now_unix, local_offset);
                Ok(CalendarFetchResult {
                    events,
                    etag: next_etag,
                    not_modified: false,
                })
            }
            401 | 403 => Err(CalendarError::Unauthorized),
            404 | 410 => Err(CalendarError::NotFound),
            429 => Err(CalendarError::RateLimited(Duration::from_secs(u64::from(
                retry_after.unwrap_or(300).clamp(60, 3600),
            )))),
            _ => Err(CalendarError::Unavailable),
        };
    }

    let trimmed_path = local_path.trim();
    if trimmed_path.is_empty() {
        return Err(CalendarError::Unconfigured);
    }
    let Some(CalendarSourceKind::LocalFile(path)) = classify_calendar_source(trimmed_path) else {
        return Err(CalendarError::InvalidSource);
    };
    let metadata = std::fs::metadata(&path).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            CalendarError::FileNotFound
        } else {
            CalendarError::Unavailable
        }
    })?;
    if !metadata.is_file() {
        return Err(CalendarError::FileNotFound);
    }
    if metadata.len() > CALENDAR_MAX_FILE_BYTES {
        return Err(CalendarError::FileTooLarge);
    }
    let raw = std::fs::read(&path).map_err(|_| CalendarError::Unavailable)?;
    let body = String::from_utf8_lossy(&raw);
    if !looks_like_icalendar(&body) {
        return Err(CalendarError::ParseError);
    }
    let events = parse_ics_window(&body, now_unix, local_offset);
    Ok(CalendarFetchResult {
        events,
        etag: None,
        not_modified: false,
    })
}

fn looks_like_icalendar(body: &str) -> bool {
    let trimmed = body.trim_start_matches('\u{feff}').trim_start();
    trimmed
        .lines()
        .take(24)
        .any(|line| line.trim().eq_ignore_ascii_case("BEGIN:VCALENDAR"))
}

/// Evaluates the live calendar view (mood, active meeting, next meeting, timeline) at `now_unix`.
#[must_use]
pub fn evaluate_calendar_view(
    events: &[CalendarEvent],
    now_unix: i64,
    local_offset_secs: i64,
    show_all_day: bool,
) -> CalendarView {
    let today_day = (now_unix + local_offset_secs).div_euclid(SECONDS_PER_DAY);

    let live = || {
        events.iter().filter(|ev| {
            ev.start_unix <= now_unix + CALENDAR_WINDOW_FUTURE_SECS
                && ev.end_unix > now_unix - CALENDAR_WINDOW_PAST_SECS
        })
    };
    let mut active_timed: Vec<&CalendarEvent> = live()
        .filter(|ev| !ev.all_day && ev.start_unix <= now_unix && now_unix < ev.end_unix)
        .collect();
    // Prefer an active meeting with a joinable call link, then earliest start, then soonest end.
    active_timed.sort_by(|a, b| {
        b.meeting
            .is_some()
            .cmp(&a.meeting.is_some())
            .then_with(|| a.start_unix.cmp(&b.start_unix))
            .then_with(|| a.end_unix.cmp(&b.end_unix))
    });
    let current = active_timed.first().copied().cloned();

    let next = live()
        .filter(|ev| !ev.all_day && ev.start_unix > now_unix)
        .min_by(|a, b| {
            a.start_unix
                .cmp(&b.start_unix)
                .then_with(|| b.meeting.is_some().cmp(&a.meeting.is_some()))
                .then_with(|| a.end_unix.cmp(&b.end_unix))
        })
        .cloned();

    let mood = if current.is_some() {
        CalendarMood::InMeeting
    } else if let Some(ref ev) = next {
        let delta = ev.start_unix - now_unix;
        if delta <= CALENDAR_SOON_THRESHOLD_SECS {
            CalendarMood::UpcomingSoon
        } else {
            let ev_day = (ev.start_unix + local_offset_secs).div_euclid(SECONDS_PER_DAY);
            if ev_day == today_day {
                CalendarMood::UpcomingLater
            } else {
                CalendarMood::Free
            }
        }
    } else {
        CalendarMood::Free
    };

    let minutes_remaining = current
        .as_ref()
        .map(|ev| ((ev.end_unix - now_unix + 59) / 60).max(1));
    let minutes_until_next = next
        .as_ref()
        .map(|ev| ((ev.start_unix - now_unix + 59) / 60).max(1));

    let mut upcoming: Vec<CalendarEvent> = live()
        .filter(|ev| (show_all_day || !ev.all_day) && ev.end_unix > now_unix)
        .cloned()
        .collect();
    upcoming.sort_by(|a, b| {
        a.start_unix
            .cmp(&b.start_unix)
            .then_with(|| a.all_day.cmp(&b.all_day))
            .then_with(|| a.end_unix.cmp(&b.end_unix))
            .then_with(|| a.summary.cmp(&b.summary))
    });
    upcoming.truncate(CALENDAR_MAX_UPCOMING_EVENTS);

    CalendarView {
        mood,
        current,
        next,
        upcoming,
        minutes_until_next,
        minutes_remaining,
    }
}

/// Extracts the highest-priority validated HTTPS video-meeting link from event fields.
#[must_use]
pub fn extract_meeting_link(
    x_google_conference: Option<&str>,
    url: Option<&str>,
    location: Option<&str>,
    description: Option<&str>,
) -> Option<MeetingLink> {
    for candidate in [x_google_conference, url, location, description]
        .into_iter()
        .flatten()
    {
        if let Some(link) = find_meeting_link_in_text(candidate) {
            return Some(link);
        }
    }
    None
}

fn find_meeting_link_in_text(text: &str) -> Option<MeetingLink> {
    let bytes = text.as_bytes();
    let mut offset = 0usize;
    while offset < bytes.len() {
        let rest = &text[offset..];
        let Some(pos) = find_ascii_case_insensitive(rest, "https://") else {
            break;
        };
        let start = offset + pos;
        let tail = &text[start..];
        let end_rel = tail
            .find(|c: char| {
                c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\'' | '`' | '\\' | '|')
            })
            .unwrap_or(tail.len());
        let raw_url = &tail[..end_rel];
        let cleaned = trim_url_trailing_punctuation(raw_url);
        if is_safe_https_url(cleaned)
            && let Some(provider) = detect_meeting_provider(cleaned)
        {
            return Some(MeetingLink {
                provider,
                url: cleaned.to_owned(),
            });
        }
        offset = start + end_rel.max(8);
    }
    None
}

fn find_ascii_case_insensitive(haystack: &str, needle: &str) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack
        .as_bytes()
        .windows(needle.len())
        .position(|window| window.eq_ignore_ascii_case(needle.as_bytes()))
}

fn trim_url_trailing_punctuation(mut url: &str) -> &str {
    while let Some(last) = url.chars().next_back() {
        let should_strip = match last {
            '.' | ',' | ';' | ':' | '!' | '?' => true,
            ')' => {
                let open = url.chars().filter(|&c| c == '(').count();
                let close = url.chars().filter(|&c| c == ')').count();
                close > open
            }
            ']' => {
                let open = url.chars().filter(|&c| c == '[').count();
                let close = url.chars().filter(|&c| c == ']').count();
                close > open
            }
            '}' => {
                let open = url.chars().filter(|&c| c == '{').count();
                let close = url.chars().filter(|&c| c == '}').count();
                close > open
            }
            _ => false,
        };
        if should_strip {
            url = &url[..url.len() - last.len_utf8()];
        } else {
            break;
        }
    }
    url
}

fn detect_meeting_provider(url: &str) -> Option<MeetingProvider> {
    let (host, _port, secure, path) = opentaskbar_platform::http::parse_url(url)?;
    if !secure {
        return None;
    }
    let host_lower = host.to_ascii_lowercase();
    let path_lower = path.to_ascii_lowercase();

    if host_lower == "meet.google.com" && path_lower.len() > 1 {
        return Some(MeetingProvider::GoogleMeet);
    }
    if (host_lower == "zoom.us" || host_lower.ends_with(".zoom.us"))
        && (path_lower.starts_with("/j/")
            || path_lower.starts_with("/w/")
            || path_lower.starts_with("/my/")
            || path_lower.starts_with("/wc/join/"))
    {
        return Some(MeetingProvider::Zoom);
    }
    if (host_lower == "teams.microsoft.com"
        && (path_lower.starts_with("/l/meetup-join/") || path_lower.starts_with("/meet/")))
        || (host_lower == "teams.live.com" && path_lower.len() > 1)
    {
        return Some(MeetingProvider::Teams);
    }
    if (host_lower == "webex.com" || host_lower.ends_with(".webex.com")) && path_lower.len() > 1 {
        return Some(MeetingProvider::Webex);
    }
    if (host_lower == "discord.gg" && path_lower.len() > 1)
        || ((host_lower == "discord.com" || host_lower == "www.discord.com")
            && (path_lower.starts_with("/channels/") || path_lower.starts_with("/invite/")))
    {
        return Some(MeetingProvider::Discord);
    }
    if host_lower == "meet.jit.si" && path_lower.len() > 1 {
        return Some(MeetingProvider::Jitsi);
    }
    if (host_lower == "whereby.com" || host_lower == "www.whereby.com") && path_lower.len() > 1 {
        return Some(MeetingProvider::Whereby);
    }
    if (host_lower == "cal.com" || host_lower == "www.cal.com") && path_lower.len() > 1 {
        return Some(MeetingProvider::CalCom);
    }
    None
}

// --- RFC 5545 Unfolding & Parsing ---

/// Unfolds RFC 5545 folded lines (`\r\n ` / `\r\n\t`, plus `\n ` / `\n\t`).
#[must_use]
pub fn unfold_ics_lines(input: &str) -> Vec<String> {
    let trimmed = input.trim_start_matches('\u{feff}');
    let mut lines: Vec<String> = Vec::new();
    for raw_line in trimmed.split('\n') {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if let Some(cont) = line.strip_prefix(' ').or_else(|| line.strip_prefix('\t')) {
            if let Some(prev) = lines.last_mut() {
                prev.push_str(cont);
            } else {
                lines.push(cont.to_owned());
            }
        } else {
            lines.push(line.to_owned());
        }
    }
    lines
}

fn unescape_ics_text(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('n' | 'N') => out.push('\n'),
                Some('\\') => out.push('\\'),
                Some(',') => out.push(','),
                Some(';') => out.push(';'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

struct ContentLine<'a> {
    name: String,
    params: Vec<(String, String)>,
    value: &'a str,
}

impl ContentLine<'_> {
    fn param(&self, key: &str) -> Option<&str> {
        self.params
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v.as_str())
    }
}

fn parse_content_line(line: &str) -> Option<ContentLine<'_>> {
    let mut in_quotes = false;
    let mut colon_idx = None;
    for (idx, ch) in line.char_indices() {
        match ch {
            '"' => in_quotes = !in_quotes,
            ':' if !in_quotes => {
                colon_idx = Some(idx);
                break;
            }
            _ => {}
        }
    }
    let colon = colon_idx?;
    let head = &line[..colon];
    let value = &line[colon + 1..];

    let mut parts = Vec::new();
    let mut start = 0usize;
    in_quotes = false;
    for (idx, ch) in head.char_indices() {
        match ch {
            '"' => in_quotes = !in_quotes,
            ';' if !in_quotes => {
                parts.push(&head[start..idx]);
                start = idx + 1;
            }
            _ => {}
        }
    }
    parts.push(&head[start..]);

    let name = parts.first()?.trim().to_ascii_uppercase();
    if name.is_empty() {
        return None;
    }
    let mut params = Vec::new();
    for raw_param in parts.into_iter().skip(1) {
        if let Some((k, v)) = raw_param.split_once('=') {
            let key = k.trim().to_ascii_uppercase();
            let val = v.trim().trim_matches('"').to_owned();
            if !key.is_empty() {
                params.push((key, val));
            }
        }
    }
    Some(ContentLine {
        name,
        params,
        value,
    })
}

#[derive(Clone, Debug, Default)]
struct TzSpec {
    standard_offset: Option<i64>,
    daylight_offset: Option<i64>,
}

impl TzSpec {
    fn offset_for_month(&self, month: u32) -> Option<i64> {
        match (self.standard_offset, self.daylight_offset) {
            (Some(std_off), Some(dst_off)) => {
                // Use daylight offset during northern-hemisphere summer (Apr..Oct) when
                // daylight > standard, and southern-hemisphere summer (Nov..Mar) otherwise.
                let is_northern_dst = (4..=10).contains(&month);
                if dst_off >= std_off {
                    Some(if is_northern_dst { dst_off } else { std_off })
                } else {
                    Some(if is_northern_dst { std_off } else { dst_off })
                }
            }
            (Some(off), None) | (None, Some(off)) => Some(off),
            (None, None) => None,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct CivilDateTime {
    year: i64,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    second: u32,
}

#[derive(Clone, Debug)]
struct ParsedDateTime {
    civil: CivilDateTime,
    all_day: bool,
    utc: bool,
    tzid: Option<String>,
    unix: i64,
}

#[derive(Clone, Debug, Default)]
struct RawVEvent {
    uid: String,
    summary: String,
    status: String,
    dtstart: Option<ParsedDateTime>,
    dtend: Option<ParsedDateTime>,
    duration_secs: Option<i64>,
    location: Option<String>,
    description: Option<String>,
    url: Option<String>,
    x_google_conference: Option<String>,
    rrule: Option<String>,
    exdates: Vec<i64>,
    recurrence_id: Option<i64>,
}

/// Parses an RFC 5545 `.ics` payload and expands events within `[now - 45d, now + 90d]`.
#[must_use]
pub fn parse_ics_window(
    content: &str,
    now_unix: i64,
    local_offset_secs: i64,
) -> Vec<CalendarEvent> {
    let lines = unfold_ics_lines(content);
    let mut timezones: HashMap<String, TzSpec> = HashMap::new();
    let mut raw_events: Vec<RawVEvent> = Vec::new();

    // Pass 1: collect VTIMEZONE definitions so VEVENTs appearing before or after them resolve cleanly.
    let mut in_vtimezone = false;
    let mut tz_sub: Option<bool> = None; // Some(false) = STANDARD, Some(true) = DAYLIGHT
    let mut cur_tzid: Option<String> = None;
    let mut cur_tzspec = TzSpec::default();

    for line in &lines {
        let trimmed = line.trim();
        if trimmed.eq_ignore_ascii_case("BEGIN:VTIMEZONE") {
            in_vtimezone = true;
            tz_sub = None;
            cur_tzid = None;
            cur_tzspec = TzSpec::default();
            continue;
        }
        if trimmed.eq_ignore_ascii_case("END:VTIMEZONE") {
            if let Some(id) = cur_tzid.take() {
                timezones.insert(id.to_ascii_lowercase(), cur_tzspec.clone());
            }
            in_vtimezone = false;
            tz_sub = None;
            continue;
        }
        if !in_vtimezone {
            continue;
        }
        if trimmed.eq_ignore_ascii_case("BEGIN:STANDARD") {
            tz_sub = Some(false);
        } else if trimmed.eq_ignore_ascii_case("BEGIN:DAYLIGHT") {
            tz_sub = Some(true);
        } else if trimmed.eq_ignore_ascii_case("END:STANDARD")
            || trimmed.eq_ignore_ascii_case("END:DAYLIGHT")
        {
            tz_sub = None;
        } else if let Some(cl) = parse_content_line(line) {
            if cl.name == "TZID" && tz_sub.is_none() {
                cur_tzid = Some(cl.value.trim().trim_matches('"').to_owned());
            } else if cl.name == "TZOFFSETTO"
                && let Some(off) = parse_utc_offset(cl.value)
            {
                match tz_sub {
                    Some(false) => cur_tzspec.standard_offset = Some(off),
                    Some(true) => cur_tzspec.daylight_offset = Some(off),
                    None => {}
                }
            }
        }
    }

    // Pass 2: parse VEVENT blocks while ignoring nested subcomponents (e.g. VALARM).
    let mut in_vevent = false;
    let mut nested_depth = 0usize;
    let mut cur = RawVEvent::default();

    for line in &lines {
        let trimmed = line.trim();
        if !in_vevent {
            if trimmed.eq_ignore_ascii_case("BEGIN:VEVENT") {
                if raw_events.len() >= MAX_VEVENTS_PARSED {
                    break;
                }
                in_vevent = true;
                nested_depth = 0;
                cur = RawVEvent::default();
            }
            continue;
        }
        if trimmed
            .get(..6)
            .is_some_and(|p| p.eq_ignore_ascii_case("BEGIN:"))
        {
            nested_depth += 1;
            continue;
        }
        if trimmed.eq_ignore_ascii_case("END:VEVENT") && nested_depth == 0 {
            raw_events.push(std::mem::take(&mut cur));
            in_vevent = false;
            continue;
        }
        if trimmed
            .get(..4)
            .is_some_and(|p| p.eq_ignore_ascii_case("END:"))
        {
            nested_depth = nested_depth.saturating_sub(1);
            continue;
        }
        if nested_depth > 0 {
            continue;
        }
        let Some(cl) = parse_content_line(line) else {
            continue;
        };
        match cl.name.as_str() {
            "UID" => cl.value.trim().clone_into(&mut cur.uid),
            "SUMMARY" => {
                unescape_ics_text(cl.value)
                    .replace(['\r', '\n'], " ")
                    .trim()
                    .clone_into(&mut cur.summary);
            }
            "STATUS" => cur.status = cl.value.trim().to_ascii_uppercase(),
            "DTSTART" => {
                cur.dtstart = parse_ics_datetime(&cl, &timezones, local_offset_secs);
            }
            "DTEND" => {
                cur.dtend = parse_ics_datetime(&cl, &timezones, local_offset_secs);
            }
            "DURATION" => {
                cur.duration_secs = parse_ics_duration(cl.value);
            }
            "LOCATION" => {
                let text = unescape_ics_text(cl.value).trim().to_owned();
                if !text.is_empty() {
                    cur.location = Some(text);
                }
            }
            "DESCRIPTION" => {
                let text = unescape_ics_text(cl.value).trim().to_owned();
                if !text.is_empty() {
                    cur.description = Some(text);
                }
            }
            "URL" => {
                let text = cl.value.trim().to_owned();
                if !text.is_empty() {
                    cur.url = Some(text);
                }
            }
            "X-GOOGLE-CONFERENCE" => {
                let text = cl.value.trim().to_owned();
                if !text.is_empty() {
                    cur.x_google_conference = Some(text);
                }
            }
            "RRULE" => {
                let text = cl.value.trim().to_owned();
                if !text.is_empty() {
                    cur.rrule = Some(text);
                }
            }
            "EXDATE" => {
                let value_param = cl.param("VALUE");
                let tzid = cl.param("TZID");
                for token in cl.value.split(',') {
                    if let Some(parsed) = parse_ics_datetime_value(
                        token.trim(),
                        value_param,
                        tzid,
                        &timezones,
                        local_offset_secs,
                    ) {
                        cur.exdates.push(parsed.unix);
                    }
                }
            }
            "RECURRENCE-ID" => {
                cur.recurrence_id =
                    parse_ics_datetime(&cl, &timezones, local_offset_secs).map(|dt| dt.unix);
            }
            _ => {}
        }
    }

    // Collect RECURRENCE-ID overrides (including cancelled single instances) so master RRULE skips them.
    let mut overridden: HashMap<&str, HashSet<i64>> = HashMap::new();
    for ev in &raw_events {
        if !ev.uid.is_empty()
            && let Some(rec_id) = ev.recurrence_id
        {
            overridden
                .entry(ev.uid.as_str())
                .or_default()
                .insert(rec_id);
        }
    }

    let window_start = now_unix - CALENDAR_GRID_PAST_DAYS * SECONDS_PER_DAY;
    let window_end = now_unix + CALENDAR_GRID_FUTURE_DAYS * SECONDS_PER_DAY;
    let mut out = Vec::new();
    // Reserve space for live meetings even when earlier series fill the grid budget.
    let mut live = Vec::new();

    for ev in &raw_events {
        if ev.status == "CANCELLED" {
            continue;
        }
        let Some(ref start) = ev.dtstart else {
            continue;
        };
        let duration_secs = if let Some(ref end) = ev.dtend {
            (end.unix - start.unix).max(0)
        } else if let Some(dur) = ev.duration_secs {
            dur.max(0)
        } else if start.all_day {
            SECONDS_PER_DAY
        } else {
            0
        };
        let meeting = extract_meeting_link(
            ev.x_google_conference.as_deref(),
            ev.url.as_deref(),
            ev.location.as_deref(),
            ev.description.as_deref(),
        );

        let expanded;
        let occurrences = if let Some(ref rule_str) = ev.rrule {
            let mut excluded: HashSet<i64> = ev.exdates.iter().copied().collect();
            if let Some(uid_overrides) = overridden.get(ev.uid.as_str()) {
                excluded.extend(uid_overrides.iter().copied());
            }
            expanded = expand_rrule(
                start,
                duration_secs,
                rule_str,
                &excluded,
                window_start,
                window_end,
                &timezones,
                local_offset_secs,
            );
            expanded.as_slice()
        } else {
            std::slice::from_ref(&start.unix)
        };
        for &start_unix in occurrences {
            let end_unix = start_unix + duration_secs;
            if start_unix > window_end || (start_unix < window_start && end_unix <= window_start) {
                continue;
            }
            let in_live_window = start_unix <= now_unix + CALENDAR_WINDOW_FUTURE_SECS
                && end_unix > now_unix - CALENDAR_WINDOW_PAST_SECS;
            if live.len() + out.len() == MAX_EXPANDED_EVENTS {
                if !in_live_window {
                    continue;
                }
                if out.pop().is_none() {
                    break;
                }
            }
            let target = if in_live_window { &mut live } else { &mut out };
            target.push(CalendarEvent {
                uid: ev.uid.clone(),
                summary: ev.summary.clone(),
                start_unix,
                end_unix,
                all_day: start.all_day,
                location: ev.location.clone(),
                meeting: meeting.clone(),
            });
        }
        if live.len() == MAX_EXPANDED_EVENTS {
            break;
        }
    }
    out.extend(live);
    out.sort_by(|a, b| {
        a.start_unix
            .cmp(&b.start_unix)
            .then_with(|| a.end_unix.cmp(&b.end_unix))
            .then_with(|| a.summary.cmp(&b.summary))
    });
    out
}

fn parse_utc_offset(raw: &str) -> Option<i64> {
    let s = raw.trim();
    let sign = match s.as_bytes().first()? {
        b'+' => 1i64,
        b'-' => -1i64,
        _ => return None,
    };
    let digits = &s[1..];
    if digits.len() < 4 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let hours: i64 = digits[0..2].parse().ok()?;
    let mins: i64 = digits[2..4].parse().ok()?;
    let secs: i64 = if digits.len() >= 6 {
        digits[4..6].parse().ok()?
    } else {
        0
    };
    Some(sign * (hours * 3600 + mins * 60 + secs))
}

fn parse_ics_datetime(
    cl: &ContentLine<'_>,
    timezones: &HashMap<String, TzSpec>,
    local_offset_secs: i64,
) -> Option<ParsedDateTime> {
    parse_ics_datetime_value(
        cl.value.trim(),
        cl.param("VALUE"),
        cl.param("TZID"),
        timezones,
        local_offset_secs,
    )
}

fn parse_ics_datetime_value(
    raw: &str,
    value_param: Option<&str>,
    tzid: Option<&str>,
    timezones: &HashMap<String, TzSpec>,
    local_offset_secs: i64,
) -> Option<ParsedDateTime> {
    let s = raw.trim();
    if s.len() == 8 && s.bytes().all(|b| b.is_ascii_digit())
        || value_param.is_some_and(|v| v.eq_ignore_ascii_case("DATE"))
    {
        let date_part = s.get(0..8)?;
        if !date_part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let year: i64 = date_part.get(0..4)?.parse().ok()?;
        let month: u32 = date_part.get(4..6)?.parse().ok()?;
        let day: u32 = date_part.get(6..8)?.parse().ok()?;
        if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
            return None;
        }
        let civil = CivilDateTime {
            year,
            month,
            day,
            hour: 0,
            minute: 0,
            second: 0,
        };
        let unix = days_from_civil(year, i64::from(month), i64::from(day)) * SECONDS_PER_DAY
            - local_offset_secs;
        return Some(ParsedDateTime {
            civil,
            all_day: true,
            utc: false,
            tzid: None,
            unix,
        });
    }

    // YYYYMMDDTHHMMSS[Z]
    let dt_part = s.get(0..15)?;
    let bytes = dt_part.as_bytes();
    if !(bytes[8] == b'T' || bytes[8] == b't')
        || !bytes[0..8].iter().all(u8::is_ascii_digit)
        || !bytes[9..15].iter().all(u8::is_ascii_digit)
    {
        return None;
    }
    let year: i64 = dt_part.get(0..4)?.parse().ok()?;
    let month: u32 = dt_part.get(4..6)?.parse().ok()?;
    let day: u32 = dt_part.get(6..8)?.parse().ok()?;
    let hour: u32 = dt_part.get(9..11)?.parse().ok()?;
    let minute: u32 = dt_part.get(11..13)?.parse().ok()?;
    let second: u32 = dt_part.get(13..15)?.parse().ok()?;
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }
    let utc = s.ends_with('Z') || s.ends_with('z');
    let civil = CivilDateTime {
        year,
        month,
        day,
        hour,
        minute,
        second: second.min(59),
    };
    let tzid_owned = (!utc).then(|| tzid.map(str::to_owned)).flatten();
    let offset = if utc {
        0
    } else if let Some(ref tz) = tzid_owned {
        resolve_tz_offset(tz, month, timezones).unwrap_or(local_offset_secs)
    } else {
        local_offset_secs
    };
    let unix = civil_to_unix(civil, offset);
    Some(ParsedDateTime {
        civil,
        all_day: false,
        utc,
        tzid: tzid_owned,
        unix,
    })
}

fn civil_to_unix(dt: CivilDateTime, offset_secs: i64) -> i64 {
    let days = days_from_civil(dt.year, i64::from(dt.month), i64::from(dt.day));
    days * SECONDS_PER_DAY
        + i64::from(dt.hour) * 3600
        + i64::from(dt.minute) * 60
        + i64::from(dt.second)
        - offset_secs
}

fn resolve_tz_offset(tzid: &str, month: u32, timezones: &HashMap<String, TzSpec>) -> Option<i64> {
    let clean = tzid.trim().trim_matches('"');
    let key = clean.to_ascii_lowercase();
    if let Some(spec) = timezones.get(&key)
        && let Some(off) = spec.offset_for_month(month)
    {
        return Some(off);
    }
    known_tz_offset_secs(&key, month)
}

/// Built-in table of common IANA and Windows timezone offsets (in seconds east of UTC).
fn known_tz_offset_secs(tz_lower: &str, month: u32) -> Option<i64> {
    let northern_dst = (4..=10).contains(&month);
    let southern_dst = !(4..=9).contains(&month);
    let hrs = |h: i64| h * 3600;
    let hm = |h: i64, m: i64| h * 3600 + m * 60;

    let off = match tz_lower {
        "utc" | "etc/utc" | "gmt" | "etc/gmt" | "coordinated universal time" => 0,
        "europe/london" | "gmt standard time" => hrs(if northern_dst { 1 } else { 0 }),
        "europe/paris"
        | "europe/berlin"
        | "europe/amsterdam"
        | "europe/madrid"
        | "europe/rome"
        | "europe/warsaw"
        | "europe/zurich"
        | "europe/brussels"
        | "europe/vienna"
        | "europe/stockholm"
        | "w. europe standard time"
        | "romance standard time"
        | "central european standard time"
        | "central europe standard time" => hrs(if northern_dst { 2 } else { 1 }),
        "europe/athens"
        | "europe/bucharest"
        | "europe/helsinki"
        | "europe/kyiv"
        | "europe/kiev"
        | "fle standard time"
        | "gtb standard time"
        | "e. europe standard time" => hrs(if northern_dst { 3 } else { 2 }),
        "europe/istanbul"
        | "europe/moscow"
        | "asia/riyadh"
        | "turkey standard time"
        | "russian standard time"
        | "arab standard time" => hrs(3),
        "asia/dubai" | "arabian standard time" => hrs(4),
        "asia/karachi" | "pakistan standard time" => hrs(5),
        "asia/kolkata" | "asia/calcutta" | "india standard time" => hm(5, 30),
        "asia/bangkok" | "asia/jakarta" | "se asia standard time" => hrs(7),
        "asia/singapore"
        | "asia/shanghai"
        | "asia/hong_kong"
        | "asia/taipei"
        | "china standard time"
        | "singapore standard time"
        | "taipei standard time" => hrs(8),
        "asia/tokyo" | "asia/seoul" | "tokyo standard time" | "korea standard time" => hrs(9),
        "australia/sydney" | "australia/melbourne" | "aus eastern standard time" => {
            hrs(if southern_dst { 11 } else { 10 })
        }
        "pacific/auckland" | "new zealand standard time" => hrs(if southern_dst { 13 } else { 12 }),
        "america/new_york" | "america/toronto" | "us/eastern" | "eastern standard time" => {
            hrs(if northern_dst { -4 } else { -5 })
        }
        "america/chicago" | "america/mexico_city" | "us/central" | "central standard time" => {
            hrs(if northern_dst { -5 } else { -6 })
        }
        "america/denver" | "us/mountain" | "mountain standard time" => {
            hrs(if northern_dst { -6 } else { -7 })
        }
        "america/los_angeles" | "america/vancouver" | "us/pacific" | "pacific standard time" => {
            hrs(if northern_dst { -7 } else { -8 })
        }
        "america/anchorage" | "alaskan standard time" => hrs(if northern_dst { -8 } else { -9 }),
        "pacific/honolulu" | "hawaiian standard time" => hrs(-10),
        "america/sao_paulo"
        | "america/argentina/buenos_aires"
        | "e. south america standard time" => hrs(-3),
        _ => return None,
    };
    Some(off)
}

/// Parses an RFC 5545 `DURATION` (e.g. `PT1H30M`, `P1D`, `P2W`, `PT45M`).
fn parse_ics_duration(raw: &str) -> Option<i64> {
    let mut s = raw.trim();
    let sign = if let Some(rest) = s.strip_prefix('-') {
        s = rest;
        -1i64
    } else {
        if let Some(rest) = s.strip_prefix('+') {
            s = rest;
        }
        1i64
    };
    let rest = s.strip_prefix('P').or_else(|| s.strip_prefix('p'))?;
    let mut total: i64 = 0;
    let mut num: i64 = 0;
    let mut has_digits = false;
    let mut in_time = false;

    for ch in rest.chars() {
        if ch.is_ascii_digit() {
            num = num
                .saturating_mul(10)
                .saturating_add(i64::from(ch as u8 - b'0'));
            has_digits = true;
            continue;
        }
        match ch.to_ascii_uppercase() {
            'T' => {
                in_time = true;
            }
            'W' if has_digits && !in_time => {
                total = total.saturating_add(num.saturating_mul(7 * SECONDS_PER_DAY));
                num = 0;
                has_digits = false;
            }
            'D' if has_digits && !in_time => {
                total = total.saturating_add(num.saturating_mul(SECONDS_PER_DAY));
                num = 0;
                has_digits = false;
            }
            'H' if has_digits && in_time => {
                total = total.saturating_add(num.saturating_mul(3600));
                num = 0;
                has_digits = false;
            }
            'M' if has_digits && in_time => {
                total = total.saturating_add(num.saturating_mul(60));
                num = 0;
                has_digits = false;
            }
            'S' if has_digits && in_time => {
                total = total.saturating_add(num);
                num = 0;
                has_digits = false;
            }
            _ => return None,
        }
    }
    Some(sign.saturating_mul(total))
}

// --- Bounded RRULE Expansion ---

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RRuleFreq {
    Daily,
    Weekly,
    Monthly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ByDaySpec {
    ord: Option<i32>,
    /// 0 = Monday .. 6 = Sunday.
    weekday_mon0: u32,
}

struct ParsedRRule {
    freq: RRuleFreq,
    interval: i64,
    count: Option<usize>,
    until_unix: Option<i64>,
    byday: Vec<ByDaySpec>,
    bymonthday: Vec<i32>,
}

fn parse_weekday_mon0(code: &str) -> Option<u32> {
    match code {
        "MO" => Some(0),
        "TU" => Some(1),
        "WE" => Some(2),
        "TH" => Some(3),
        "FR" => Some(4),
        "SA" => Some(5),
        "SU" => Some(6),
        _ => None,
    }
}

fn parse_byday_token(raw: &str) -> Option<ByDaySpec> {
    let s = raw.trim().to_ascii_uppercase();
    if s.len() < 2 {
        return None;
    }
    let (prefix, code) = s.split_at(s.len() - 2);
    let weekday_mon0 = parse_weekday_mon0(code)?;
    let ord = if prefix.is_empty() {
        None
    } else {
        Some(prefix.parse::<i32>().ok()?)
    };
    Some(ByDaySpec { ord, weekday_mon0 })
}

fn parse_rrule(
    raw: &str,
    timezones: &HashMap<String, TzSpec>,
    local_offset_secs: i64,
) -> Option<ParsedRRule> {
    let mut freq = None;
    let mut interval = 1i64;
    let mut count = None;
    let mut until_unix = None;
    let mut byday = Vec::new();
    let mut bymonthday = Vec::new();

    for part in raw.split(';') {
        let Some((k, v)) = part.split_once('=') else {
            continue;
        };
        let key = k.trim().to_ascii_uppercase();
        let val = v.trim();
        match key.as_str() {
            "FREQ" => {
                freq = match val.to_ascii_uppercase().as_str() {
                    "DAILY" => Some(RRuleFreq::Daily),
                    "WEEKLY" => Some(RRuleFreq::Weekly),
                    "MONTHLY" => Some(RRuleFreq::Monthly),
                    _ => return None,
                };
            }
            "INTERVAL" => {
                if let Ok(n) = val.parse::<i64>() {
                    interval = n.clamp(1, 366);
                }
            }
            "COUNT" => {
                if let Ok(n) = val.parse::<usize>() {
                    count = Some(n);
                }
            }
            "UNTIL" => {
                if let Some(dt) =
                    parse_ics_datetime_value(val, None, None, timezones, local_offset_secs)
                {
                    let end_of_day = if dt.all_day {
                        dt.unix + SECONDS_PER_DAY - 1
                    } else {
                        dt.unix
                    };
                    until_unix = Some(end_of_day);
                }
            }
            "BYDAY" => {
                for tok in val.split(',') {
                    if let Some(spec) = parse_byday_token(tok) {
                        byday.push(spec);
                    }
                }
            }
            "BYMONTHDAY" => {
                for tok in val.split(',') {
                    if let Ok(d) = tok.trim().parse::<i32>()
                        && d != 0
                        && (-31..=31).contains(&d)
                    {
                        bymonthday.push(d);
                    }
                }
            }
            _ => {}
        }
    }

    Some(ParsedRRule {
        freq: freq?,
        interval,
        count,
        until_unix,
        byday,
        bymonthday,
    })
}

/// Days since 1970-01-01 (Thursday = 3 in Monday=0 indexing) -> `0 = Monday .. 6 = Sunday`.
fn weekday_mon0_from_days(days_since_epoch: i64) -> u32 {
    (days_since_epoch + 3).rem_euclid(7) as u32
}

fn days_in_civil_month(year: i64, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
            if leap { 29 } else { 28 }
        }
        _ => 30,
    }
}

fn occurrence_unix_for_day(
    start: &ParsedDateTime,
    days_since_epoch: i64,
    timezones: &HashMap<String, TzSpec>,
    local_offset_secs: i64,
) -> i64 {
    let (year, month, day) = civil_from_days(days_since_epoch);
    let month_u32 = month as u32;
    let civil = CivilDateTime {
        year,
        month: month_u32,
        day: day as u32,
        hour: start.civil.hour,
        minute: start.civil.minute,
        second: start.civil.second,
    };
    let offset = if start.all_day {
        local_offset_secs
    } else if start.utc {
        0
    } else if let Some(ref tz) = start.tzid {
        resolve_tz_offset(tz, month_u32, timezones).unwrap_or(local_offset_secs)
    } else {
        local_offset_secs
    };
    civil_to_unix(civil, offset)
}

#[allow(clippy::too_many_arguments)]
fn expand_rrule(
    start: &ParsedDateTime,
    duration_secs: i64,
    rule_str: &str,
    excluded: &HashSet<i64>,
    window_start: i64,
    window_end: i64,
    timezones: &HashMap<String, TzSpec>,
    local_offset_secs: i64,
) -> Vec<i64> {
    let Some(rule) = parse_rrule(rule_str, timezones, local_offset_secs) else {
        return vec![start.unix];
    };
    let effective_end = rule.until_unix.map_or(window_end, |u| u.min(window_end));
    if start.unix > effective_end {
        return Vec::new();
    }

    let start_days = days_from_civil(
        start.civil.year,
        i64::from(start.civil.month),
        i64::from(start.civil.day),
    );
    let window_start_days =
        (window_start - duration_secs - SECONDS_PER_DAY).div_euclid(SECONDS_PER_DAY);
    let effective_end_days = (effective_end + SECONDS_PER_DAY).div_euclid(SECONDS_PER_DAY);

    let mut results = Vec::new();
    let mut emitted_count = 0usize;

    let mut try_emit = |cand_unix: i64| -> bool {
        if cand_unix < start.unix {
            return true;
        }
        if let Some(until) = rule.until_unix
            && cand_unix > until
        {
            return false;
        }
        if let Some(limit) = rule.count {
            emitted_count += 1;
            if emitted_count > limit {
                return false;
            }
        }
        if cand_unix > window_end {
            return false;
        }
        if !excluded.contains(&cand_unix)
            && (cand_unix >= window_start || cand_unix + duration_secs > window_start)
        {
            results.push(cand_unix);
        }
        true
    };

    match rule.freq {
        RRuleFreq::Daily => {
            let mut day = start_days;
            // Fast-forward near the window when COUNT is absent so decades-old rules run in O(1).
            if rule.count.is_none() && day < window_start_days {
                let steps = (window_start_days - day) / rule.interval;
                day += steps * rule.interval;
            }
            for _ in 0..MAX_RRULE_ITERATIONS {
                if day > effective_end_days {
                    break;
                }
                let unix = occurrence_unix_for_day(start, day, timezones, local_offset_secs);
                if !try_emit(unix) {
                    break;
                }
                day += rule.interval;
            }
        }
        RRuleFreq::Weekly => {
            let mut weekdays: Vec<u32> = if rule.byday.is_empty() {
                vec![weekday_mon0_from_days(start_days)]
            } else {
                let mut v: Vec<u32> = rule.byday.iter().map(|b| b.weekday_mon0).collect();
                v.sort_unstable();
                v.dedup();
                v
            };
            if weekdays.is_empty() {
                weekdays.push(weekday_mon0_from_days(start_days));
            }
            let start_week_mon = start_days - i64::from(weekday_mon0_from_days(start_days));
            let mut week_mon = start_week_mon;
            let week_step = 7 * rule.interval;
            if rule.count.is_none() && week_mon + 7 < window_start_days {
                let steps = (window_start_days - week_mon - 7) / week_step;
                week_mon += steps * week_step;
            }
            'weeks: for _ in 0..MAX_RRULE_ITERATIONS {
                if week_mon > effective_end_days {
                    break;
                }
                for &wd in &weekdays {
                    let day = week_mon + i64::from(wd);
                    if day < start_days {
                        continue;
                    }
                    let unix = occurrence_unix_for_day(start, day, timezones, local_offset_secs);
                    if !try_emit(unix) {
                        break 'weeks;
                    }
                }
                week_mon += week_step;
            }
        }
        RRuleFreq::Monthly => {
            let start_month_idx = start.civil.year * 12 + i64::from(start.civil.month - 1);
            let mut month_idx = start_month_idx;
            if rule.count.is_none() {
                let (wy, wm, _) = civil_from_days(window_start_days);
                let win_month_idx = wy * 12 + (wm - 1) - 1;
                if month_idx < win_month_idx {
                    let steps = (win_month_idx - month_idx) / rule.interval;
                    month_idx += steps * rule.interval;
                }
            }
            'months: for _ in 0..MAX_RRULE_ITERATIONS {
                let year = month_idx.div_euclid(12);
                let month = (month_idx.rem_euclid(12) + 1) as u32;
                let dim = days_in_civil_month(year, month);
                let first_day_of_month = days_from_civil(year, i64::from(month), 1);
                if first_day_of_month > effective_end_days {
                    break;
                }
                let mut candidate_days: Vec<u32> = Vec::new();
                if !rule.byday.is_empty() {
                    for spec in &rule.byday {
                        let matching: Vec<u32> = (1..=dim)
                            .filter(|&d| {
                                weekday_mon0_from_days(first_day_of_month + i64::from(d - 1))
                                    == spec.weekday_mon0
                            })
                            .collect();
                        match spec.ord {
                            None => candidate_days.extend(matching),
                            Some(ord) if ord > 0 => {
                                if let Some(&d) = matching.get((ord - 1) as usize) {
                                    candidate_days.push(d);
                                }
                            }
                            Some(ord) if ord < 0 => {
                                let rev_idx = (-ord) as usize;
                                if let Some(&d) = matching
                                    .len()
                                    .checked_sub(rev_idx)
                                    .and_then(|i| matching.get(i))
                                {
                                    candidate_days.push(d);
                                }
                            }
                            Some(_) => {}
                        }
                    }
                } else if !rule.bymonthday.is_empty() {
                    for &md in &rule.bymonthday {
                        if md > 0 && (md as u32) <= dim {
                            candidate_days.push(md as u32);
                        } else if md < 0 {
                            let target = i32::try_from(dim).unwrap_or(31) + 1 + md;
                            if target >= 1 && (target as u32) <= dim {
                                candidate_days.push(target as u32);
                            }
                        }
                    }
                } else if start.civil.day <= dim {
                    candidate_days.push(start.civil.day);
                }
                candidate_days.sort_unstable();
                candidate_days.dedup();
                for d in candidate_days {
                    let day = first_day_of_month + i64::from(d - 1);
                    if day < start_days {
                        continue;
                    }
                    let unix = occurrence_unix_for_day(start, day, timezones, local_offset_secs);
                    if !try_emit(unix) {
                        break 'months;
                    }
                }
                month_idx += rule.interval;
            }
        }
    }

    results
}

#[cfg(test)]
#[path = "calendar/tests.rs"]
mod tests;
