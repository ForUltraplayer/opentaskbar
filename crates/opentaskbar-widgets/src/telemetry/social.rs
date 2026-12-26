//! Opt-in Social widget telemetry (`social_youtube`).
//!
//! Uses official, zero-ban APIs exclusively:
//! - YouTube Data API v3 (`https://www.googleapis.com/youtube/v3/channels`),
//!   authenticating via the `X-Goog-Api-Key` HTTP request header (never in URL query strings).
//!
//! Credentials live strictly in OpenTaskbar's Windows DPAPI secret store
//! (`social_youtube_api_key`) and are never logged or persisted to `settings.json`.
//! Zero network traffic runs until the widget is enabled and configured.

use std::fmt::Write as _;

use serde_json::Value;

use opentaskbar_core::l10n_format;

use crate::telemetry::{
    Arc, Duration, Instant, Mutex, has_dpapi_secret, http::winhttp_auth_json as winhttp_json, loc,
    read_dpapi_secret, spawn_named,
};

pub const SOCIAL_YOUTUBE_ID: &str = "social_youtube";
pub const SOCIAL_YOUTUBE_SECRET_KEY: &str = "social_youtube_api_key";
pub const SOCIAL_TWITCH_ID: &str = "social_twitch";
pub const SOCIAL_KICK_ID: &str = "social_kick";
pub const SOCIAL_INSTAGRAM_ID: &str = "social_instagram";
pub const SOCIAL_INSTAGRAM_SECRET_KEY: &str = "social_instagram_token";
pub const SOCIAL_X_ID: &str = "social_x";
pub const SOCIAL_X_SECRET_KEY: &str = "social_x_bearer_token";

pub const YOUTUBE_API_HOST: &str = "www.googleapis.com";
pub const X_API_HOST: &str = "api.x.com";
pub const INSTAGRAM_GRAPH_HOST: &str = "graph.instagram.com";

/// Supported minimal social follower counter platforms (Dynamic Island Pack 8).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SocialFollowerPlatform {
    Twitch,
    Kick,
    YouTube,
    Instagram,
    X,
}

impl SocialFollowerPlatform {
    #[must_use]
    pub fn from_widget_id(widget_id: &str) -> Option<Self> {
        match widget_id.trim().to_ascii_lowercase().as_str() {
            "social_twitch" | "socialtwitch" => Some(Self::Twitch),
            "social_kick" | "socialkick" => Some(Self::Kick),
            "social_youtube" | "socialyoutube" | "youtube" => Some(Self::YouTube),
            "social_instagram" | "socialinstagram" | "instagram" => Some(Self::Instagram),
            "social_x" | "socialx" | "twitter" | "x" => Some(Self::X),
            _ => None,
        }
    }

    #[must_use]
    pub const fn widget_id(self) -> &'static str {
        match self {
            Self::Twitch => SOCIAL_TWITCH_ID,
            Self::Kick => SOCIAL_KICK_ID,
            Self::YouTube => SOCIAL_YOUTUBE_ID,
            Self::Instagram => SOCIAL_INSTAGRAM_ID,
            Self::X => SOCIAL_X_ID,
        }
    }

    /// Official brand display name shown in the expanded Dynamic Island card header.
    #[must_use]
    pub const fn platform_name(self) -> &'static str {
        match self {
            Self::Twitch => "Twitch",
            Self::Kick => "Kick",
            Self::YouTube => "YouTube",
            Self::Instagram => "Instagram",
            Self::X => "X",
        }
    }

    /// True for dual-column platforms (Instagram & X) that show both Following and Followers.
    #[must_use]
    pub const fn has_following(self) -> bool {
        matches!(self, Self::Instagram | Self::X)
    }

    /// Localized key for the primary count label (`Takipçi` / `Followers` / `Abone` / `Subscribers`).
    #[must_use]
    pub const fn primary_label_key(self) -> &'static str {
        match self {
            Self::YouTube => "SocialSubscriberShort",
            Self::Twitch | Self::Kick | Self::Instagram | Self::X => "SocialFollowerShort",
        }
    }

    /// Localized key for the widget title in Settings and tooltips.
    #[must_use]
    pub const fn title_key(self) -> &'static str {
        match self {
            Self::Twitch => "WidgetSocialTwitch",
            Self::Kick => "WidgetSocialKick",
            Self::YouTube => "WidgetSocialYouTube",
            Self::Instagram => "WidgetSocialInstagram",
            Self::X => "WidgetSocialX",
        }
    }
}

/// Validates an external avatar URL: must be non-empty `https://`, at most 512 bytes,
/// and free of ASCII control characters or whitespace.
#[must_use]
pub fn sanitize_https_avatar_url(raw: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.is_empty()
        || trimmed.len() > 512
        || !trimmed.starts_with("https://")
        || trimmed.bytes().any(|b| b <= 0x20 || b == 0x7F)
    {
        return None;
    }
    Some(trimmed.to_owned())
}

/// Records a timestamped follower count in a bounded ring (`max 192` samples, ~32 h at
/// 10-min cadence) and returns a signed 24-hour delta ONLY when a real baseline sample
/// exists between 23 h and 26 h earlier. Never fabricates a 24 h delta from a 10-min poll.
#[must_use]
pub fn record_follower_delta_24h(
    samples: &mut Vec<(u64, u64)>,
    now_unix: u64,
    followers: u64,
) -> Option<i64> {
    const MIN_AGE_SECS: u64 = 23 * 3600;
    const MAX_AGE_SECS: u64 = 26 * 3600;
    const MAX_SAMPLES: usize = 192;

    samples.retain(|(ts, _)| now_unix.saturating_sub(*ts) <= MAX_AGE_SECS);
    if samples.last().is_none_or(|(ts, _)| *ts < now_unix) {
        samples.push((now_unix, followers));
        if samples.len() > MAX_SAMPLES {
            let drain = samples.len() - MAX_SAMPLES;
            samples.drain(0..drain);
        }
    }
    let baseline = samples
        .iter()
        .filter(|(ts, _)| {
            let age = now_unix.saturating_sub(*ts);
            (MIN_AGE_SECS..=MAX_AGE_SECS).contains(&age)
        })
        .min_by_key(|(ts, _)| now_unix.saturating_sub(*ts).abs_diff(24 * 3600))?;
    let now_i = i64::try_from(followers).ok()?;
    let before_i = i64::try_from(baseline.1).ok()?;
    Some(now_i.saturating_sub(before_i))
}

/// Cached follower/following metrics for minimal social follower counter widgets.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SocialFollowerStats {
    pub handle: String,
    pub display_name: String,
    pub followers: u64,
    pub following: Option<u64>,
    pub delta_24h: Option<i64>,
    pub avatar_url: Option<String>,
}

/// Default automatic polling cadence for social widgets (10 minutes).
pub const SOCIAL_POLL_INTERVAL: Duration = Duration::from_mins(10);
/// Default backoff when an API returns HTTP 429 without a `Retry-After` header.
pub const SOCIAL_RATE_LIMIT_DEFAULT_SECS: u64 = 600;
/// Bounds applied to provider-supplied `Retry-After` headers.
pub const SOCIAL_RATE_LIMIT_MIN_SECS: u64 = 60;
pub const SOCIAL_RATE_LIMIT_MAX_SECS: u64 = 3600;
/// Backoff after transient network / 5xx errors (5 minutes).
pub const SOCIAL_TRANSIENT_RETRY_SECS: u64 = 300;
/// Backoff after 401/403/404 errors (10 minutes).
pub const SOCIAL_AUTH_ERROR_RETRY_SECS: u64 = 600;

/// Failure modes for social API fetches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SocialError {
    NotConfigured,
    ApiKeyRequired,
    Unauthorized,
    Restricted,
    AccountMismatch,
    NotFound,
    RateLimited { retry_after_secs: Option<u32> },
    Network,
    InvalidResponse,
}

impl SocialError {
    /// Localized status key describing this error in chips, tooltips, flyouts, and Settings.
    pub const fn status_key(self) -> &'static str {
        match self {
            Self::NotConfigured => "SocialStatusConfigure",
            Self::ApiKeyRequired => "SocialStatusApiKeyRequired",
            Self::Unauthorized => "SocialStatusAuthError",
            Self::Restricted => "SocialStatusRestricted",
            Self::AccountMismatch => "SocialAccountMismatch",
            Self::NotFound => "SocialStatusNotFound",
            Self::RateLimited { .. } => "SocialStatusRateLimited",
            Self::Network | Self::InvalidResponse => "SocialStatusUnavailable",
        }
    }
}

/// Metrics returned by the YouTube Data API v3 `channels` endpoint.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct YouTubeStats {
    pub title: String,
    pub subscriber_count: u64,
    pub view_count: u64,
    pub video_count: u64,
    pub hidden_subscriber_count: bool,
    pub avatar_url: Option<String>,
}

/// Per-widget cached telemetry and backoff state.
#[derive(Clone, Debug)]
pub struct SocialWidgetSnapshot<T> {
    pub data: Option<T>,
    pub error: Option<SocialError>,
    pub loading: bool,
    pub last_fetch: Option<Instant>,
    pub retry_at: Option<Instant>,
    pub target_id: String,
    pub generation: u64,
    pub had_secret: bool,
}

impl<T> Default for SocialWidgetSnapshot<T> {
    fn default() -> Self {
        Self {
            data: None,
            error: None,
            loading: false,
            last_fetch: None,
            retry_at: None,
            target_id: String::new(),
            generation: 0,
            had_secret: false,
        }
    }
}

/// Shared runtime cache for social follower counter widgets.
#[derive(Clone, Debug, Default)]
pub struct SocialCache {
    pub youtube: SocialWidgetSnapshot<YouTubeStats>,
    pub youtube_baseline: Option<u64>,
    pub twitch: SocialWidgetSnapshot<SocialFollowerStats>,
    pub kick: SocialWidgetSnapshot<SocialFollowerStats>,
    pub instagram: SocialWidgetSnapshot<SocialFollowerStats>,
    pub x: SocialWidgetSnapshot<SocialFollowerStats>,
}

/// Maps a social widget id to its Windows DPAPI secret store key.
pub fn social_secret_key(widget_id: &str) -> Option<&'static str> {
    match widget_id.trim().to_ascii_lowercase().as_str() {
        "social_youtube" | "socialyoutube" | "youtube" => Some(SOCIAL_YOUTUBE_SECRET_KEY),
        "social_instagram" | "socialinstagram" | "instagram" => Some(SOCIAL_INSTAGRAM_SECRET_KEY),
        "social_x" | "socialx" | "twitter" | "x" => Some(SOCIAL_X_SECRET_KEY),
        _ => None,
    }
}

/// Normalizes a user-supplied social handle (strips leading `@` and surrounding whitespace).
/// Returns `None` when empty or containing whitespace/control characters.
#[must_use]
pub fn normalize_social_handle(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_start_matches('@').trim();
    if trimmed.is_empty()
        || trimmed.len() > 128
        || trimmed.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    Some(trimmed.to_owned())
}

/// Formats a normalized handle with a single leading `@`, or returns empty string if blank.
#[must_use]
pub fn format_social_handle(raw: &str) -> String {
    normalize_social_handle(raw).map_or_else(String::new, |h| format!("@{h}"))
}

/// Extracts 1-2 uppercase monogram initials from a social handle for the circular avatar badge.
#[must_use]
pub fn avatar_initials_from_handle(raw: &str) -> String {
    let handle = raw.trim().trim_start_matches('@');
    let mut chars = handle.chars().filter(|c| c.is_alphanumeric());
    let Some(first) = chars.next() else {
        return "?".to_owned();
    };
    let second = handle
        .split(['_', '.', '-'])
        .skip(1)
        .find_map(|part| part.chars().find(|c| c.is_alphanumeric()));
    let mut out = String::new();
    for ch in first.to_uppercase() {
        out.push(ch);
    }
    if let Some(ch2) = second {
        for ch in ch2.to_uppercase() {
            out.push(ch);
        }
    }
    out
}

/// Formats a positive follower delta (e.g. `124` -> `Some("+124")`). Returns `None` for `<= 0`.
#[must_use]
pub fn format_social_delta(delta: i64) -> Option<String> {
    match delta {
        0 => None,
        delta => Some(format!(
            "{}{}",
            if delta > 0 { "+" } else { "-" },
            format_grouped_count(delta.unsigned_abs())
        )),
    }
}

/// Locale-aware compact count formatting (e.g. `48,2B` in `tr-TR`, `48.2K` in `en-US`).
#[must_use]
pub fn format_social_compact_count_for_locale(count: u64, lang: &str) -> String {
    let is_tr = lang.eq_ignore_ascii_case("tr-TR") || lang.starts_with("tr");
    let use_comma_decimal = l10n_format::number_symbols(lang).decimal == ',';
    let (k_suffix, m_suffix, b_suffix) = if is_tr {
        (" B", " Mn", " Mr")
    } else {
        ("K", "M", "B")
    };
    let dec = if use_comma_decimal { ',' } else { '.' };

    if count < 1_000 {
        return count.to_string();
    }
    let format_tenths = |tenths: u64, suffix: &str| {
        let whole = tenths / 10;
        let frac = tenths % 10;
        if frac == 0 {
            format!("{whole}{suffix}")
        } else {
            format!("{whole}{dec}{frac}{suffix}")
        }
    };
    if count < 1_000_000 {
        let tenths = count.saturating_add(50) / 100;
        if tenths >= 10_000 {
            return format!("1{m_suffix}");
        }
        return format_tenths(tenths, k_suffix);
    }
    if count < 1_000_000_000 {
        let tenths = count.saturating_add(50_000) / 100_000;
        if tenths >= 10_000 {
            return format!("1{b_suffix}");
        }
        return format_tenths(tenths, m_suffix);
    }
    let tenths = count.saturating_add(50_000_000) / 100_000_000;
    format_tenths(tenths, b_suffix)
}

/// Locale-aware integer grouping (e.g. `48.240` in `tr-TR`/`de-DE`, `48,240` in `en-US`).
#[must_use]
pub fn format_grouped_count_for_locale(count: u64, lang: &str) -> String {
    let sep = l10n_format::number_symbols(lang).group;
    let digits = count.to_string();
    let len = digits.len();
    if len <= 3 {
        return digits;
    }
    let mut out = String::with_capacity(len + (len - 1) / 3);
    for (idx, ch) in digits.chars().enumerate() {
        if idx > 0 && (len - idx).is_multiple_of(3) {
            out.push(sep);
        }
        out.push(ch);
    }
    out
}

/// True when the widget has a valid target ID/handle and, for token-gated platforms
/// (YouTube, Instagram, X), a stored DPAPI secret. Twitch and Kick work without an API key.
pub fn social_is_configured(widget_id: &str, target_id: &str) -> bool {
    if normalize_social_handle(target_id).is_none() {
        return false;
    }
    match SocialFollowerPlatform::from_widget_id(widget_id) {
        Some(SocialFollowerPlatform::Twitch | SocialFollowerPlatform::Kick) => true,
        Some(
            SocialFollowerPlatform::YouTube
            | SocialFollowerPlatform::Instagram
            | SocialFollowerPlatform::X,
        )
        | None => social_secret_key(widget_id).is_some_and(has_dpapi_secret),
    }
}

/// Formats a follower/subscriber/view count in compact chip form (e.g. `950`, `12.4K`, `1.2M`, `3.4B`).
/// Compact social count in the active locale. YouTube subscriber/view counts
/// used to bypass the locale-aware formatter and mix separators with the other
/// social chips, so this now delegates to it instead of hardcoding `.`/K/M/B.
pub fn format_social_compact_count(count: u64) -> String {
    format_social_compact_count_for_locale(count, loc::language())
}

/// Formats an integer count with ASCII comma thousands grouping (e.g. `12,450`, `1,234,567`).
pub fn format_grouped_count(count: u64) -> String {
    let digits = count.to_string();
    let len = digits.len();
    if len <= 3 {
        return digits;
    }
    let mut out = String::with_capacity(len + (len - 1) / 3);
    for (idx, ch) in digits.chars().enumerate() {
        if idx > 0 && (len - idx).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// RFC 3986 percent-encoding for URL query parameter values.
pub fn percent_encode_query(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// Builds the YouTube Data API v3 `channels` request path without embedding secrets in the URL.
///
/// Inputs starting with `@` use `forHandle=<handle>`; channel IDs (`UC...`) use `id=<id>`.
/// Returns `None` if the channel input is empty or contains whitespace/control characters.
pub fn build_youtube_channels_path(channel_input: &str) -> Option<String> {
    let channel = channel_input.trim();
    if channel.is_empty() || channel.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    // Channel IDs are 24 characters long. Bare usernames work like @handles.
    if !(channel.starts_with("UC") && channel.len() == 24) {
        let handle = channel.strip_prefix('@').unwrap_or(channel);
        if handle.is_empty() {
            return None;
        }
        Some(format!(
            "/youtube/v3/channels?part=snippet,statistics&forHandle={}",
            percent_encode_query(handle)
        ))
    } else {
        Some(format!(
            "/youtube/v3/channels?part=snippet,statistics&id={}",
            percent_encode_query(channel)
        ))
    }
}

fn parse_u64_value(value: Option<&Value>) -> Option<u64> {
    let val = value?;
    val.as_u64()
        .or_else(|| val.as_str().and_then(|s| s.trim().parse::<u64>().ok()))
}

/// Parses a YouTube Data API v3 `channels?part=snippet,statistics` JSON payload.
pub fn parse_youtube_channels_response(body: &str) -> Result<YouTubeStats, SocialError> {
    let root: Value = serde_json::from_str(body).map_err(|_| SocialError::InvalidResponse)?;
    let items = root.get("items").and_then(Value::as_array);
    let Some(items) = items else {
        return Err(if root.get("error").is_some() {
            SocialError::InvalidResponse
        } else {
            SocialError::NotFound
        });
    };
    let Some(first) = items.first() else {
        return Err(SocialError::NotFound);
    };
    let title = first
        .get("snippet")
        .and_then(|snippet| snippet.get("title"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or(SocialError::InvalidResponse)?
        .to_owned();
    let stats = first
        .get("statistics")
        .and_then(Value::as_object)
        .ok_or(SocialError::InvalidResponse)?;
    let hidden_subscriber_count = stats
        .get("hiddenSubscriberCount")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let subscriber_count = match parse_u64_value(stats.get("subscriberCount")) {
        Some(count) => count,
        None if hidden_subscriber_count => 0,
        None => return Err(SocialError::InvalidResponse),
    };
    let view_count = parse_u64_value(stats.get("viewCount")).unwrap_or(0);
    let video_count = parse_u64_value(stats.get("videoCount")).unwrap_or(0);
    let thumbs = first
        .get("snippet")
        .and_then(|snippet| snippet.get("thumbnails"));
    let avatar_url = thumbs.and_then(|t| {
        ["medium", "high", "default"].iter().find_map(|size| {
            sanitize_https_avatar_url(
                t.get(*size)
                    .and_then(|entry| entry.get("url"))
                    .and_then(Value::as_str),
            )
        })
    });
    Ok(YouTubeStats {
        title,
        subscriber_count,
        view_count,
        video_count,
        hidden_subscriber_count,
        avatar_url,
    })
}

/// Maps an HTTP status code and optional `Retry-After` header into a typed social result.
pub fn classify_social_http_response<T>(
    status: u32,
    body: &str,
    retry_after: Option<u32>,
    parse: impl FnOnce(&str) -> Result<T, SocialError>,
) -> Result<T, SocialError> {
    match status {
        200..=299 => parse(body),
        401 | 403 => Err(SocialError::Unauthorized),
        404 => Err(SocialError::NotFound),
        429 => Err(SocialError::RateLimited {
            retry_after_secs: retry_after,
        }),
        _ => Err(SocialError::Network),
    }
}

/// Computes the automatic retry backoff for a failed social API fetch.
///
/// Honors HTTP 429 `Retry-After` headers within bounded limits so rate limits
/// can expire without hammering the API.
pub fn social_retry_delay(error: SocialError) -> Duration {
    let secs = match error {
        SocialError::RateLimited { retry_after_secs } => retry_after_secs
            .map_or(SOCIAL_RATE_LIMIT_DEFAULT_SECS, |s| {
                u64::from(s).clamp(SOCIAL_RATE_LIMIT_MIN_SECS, SOCIAL_RATE_LIMIT_MAX_SECS)
            }),
        SocialError::Unauthorized
        | SocialError::Restricted
        | SocialError::AccountMismatch
        | SocialError::NotFound
        | SocialError::NotConfigured
        | SocialError::ApiKeyRequired => SOCIAL_AUTH_ERROR_RETRY_SECS,
        SocialError::Network | SocialError::InvalidResponse => SOCIAL_TRANSIENT_RETRY_SECS,
    };
    Duration::from_secs(secs)
}

/// Synchronous YouTube Data API v3 fetch. Passes the API key strictly via `X-Goog-Api-Key`.
pub fn fetch_youtube_stats(channel_id: &str, api_key: &str) -> Result<YouTubeStats, SocialError> {
    let key = api_key.trim();
    if key.is_empty() || key.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(SocialError::NotConfigured);
    }
    let path = build_youtube_channels_path(channel_id).ok_or(SocialError::NotConfigured)?;
    let (status, body, retry_after) = winhttp_json(
        "GET",
        YOUTUBE_API_HOST,
        &path,
        &[("Accept", "application/json"), ("X-Goog-Api-Key", key)],
        None,
    )
    .ok_or(SocialError::Network)?;
    classify_youtube_response(status, &body, retry_after)
}

fn classify_youtube_response(
    status: u32,
    body: &str,
    retry_after: Option<u32>,
) -> Result<YouTubeStats, SocialError> {
    if status == 403
        && let Ok(payload) = serde_json::from_str::<Value>(body)
    {
        match payload
            .pointer("/error/errors/0/reason")
            .and_then(Value::as_str)
        {
            Some("quotaExceeded" | "rateLimitExceeded" | "dailyLimitExceeded") => {
                return Err(SocialError::RateLimited {
                    retry_after_secs: retry_after,
                });
            }
            Some("channelForbidden") => return Err(SocialError::Restricted),
            _ => {}
        }
    }
    classify_social_http_response(status, body, retry_after, parse_youtube_channels_response)
}

fn prepare_refresh<T>(
    slot: &mut SocialWidgetSnapshot<T>,
    target_id: &str,
    has_secret: bool,
    force: bool,
    now: Instant,
) -> Option<u64> {
    let trimmed = target_id.trim();
    if trimmed.is_empty() || !has_secret {
        let expected_err = if trimmed.is_empty() {
            SocialError::NotConfigured
        } else {
            SocialError::ApiKeyRequired
        };
        if slot.target_id != trimmed
            || slot.data.is_some()
            || slot.error != Some(expected_err)
            || slot.had_secret != has_secret
        {
            slot.generation = slot.generation.wrapping_add(1);
            trimmed.clone_into(&mut slot.target_id);
            slot.data = None;
            slot.error = Some(expected_err);
            slot.loading = false;
            slot.retry_at = None;
            slot.had_secret = has_secret;
        }
        return None;
    }
    if slot.target_id != trimmed || !slot.had_secret {
        slot.generation = slot.generation.wrapping_add(1);
        trimmed.clone_into(&mut slot.target_id);
        slot.data = None;
        slot.error = None;
        slot.last_fetch = None;
        slot.retry_at = None;
        slot.loading = false;
        slot.had_secret = true;
    }
    if slot.loading {
        return None;
    }
    // Strictly respect active 429 rate-limit backoff even on forced Refresh clicks.
    if matches!(slot.error, Some(SocialError::RateLimited { .. }))
        && slot.retry_at.is_some_and(|at| now < at)
    {
        return None;
    }
    if !force {
        if slot.retry_at.is_some_and(|at| now < at) {
            return None;
        }
        if slot
            .last_fetch
            .is_some_and(|at| now.saturating_duration_since(at) < SOCIAL_POLL_INTERVAL)
        {
            return None;
        }
    }
    slot.loading = true;
    Some(slot.generation)
}

fn apply_refresh_result<T>(
    slot: &mut SocialWidgetSnapshot<T>,
    generation: u64,
    result: Result<T, SocialError>,
    now: Instant,
) {
    if slot.generation != generation {
        return;
    }
    slot.loading = false;
    slot.last_fetch = Some(now);
    match result {
        Ok(stats) => {
            slot.data = Some(stats);
            slot.error = None;
            slot.retry_at = None;
        }
        Err(err) => {
            if matches!(
                err,
                SocialError::NotConfigured
                    | SocialError::ApiKeyRequired
                    | SocialError::Restricted
                    | SocialError::AccountMismatch
                    | SocialError::Unauthorized
                    | SocialError::NotFound
            ) {
                slot.data = None;
            }
            slot.error = Some(err);
            slot.retry_at = Some(now + social_retry_delay(err));
        }
    }
}

/// Refreshes the cached YouTube channel metrics off the UI thread (10-minute cadence).
pub fn refresh_youtube(cache: &Arc<Mutex<SocialCache>>, channel_id: &str, force: bool) {
    refresh_youtube_with_notify(cache, channel_id, force, None);
}

/// Refreshes cached YouTube metrics off the UI thread and invokes `on_complete` when done.
pub fn refresh_youtube_with_notify(
    cache: &Arc<Mutex<SocialCache>>,
    channel_id: &str,
    force: bool,
    on_complete: Option<Box<dyn FnOnce() + Send>>,
) {
    let has_secret = has_dpapi_secret(SOCIAL_YOUTUBE_SECRET_KEY);
    let now = Instant::now();
    let generation = {
        let Ok(mut guard) = cache.lock() else {
            return;
        };
        prepare_refresh(&mut guard.youtube, channel_id, has_secret, force, now)
    };
    let Some(generation) = generation else {
        return;
    };
    let target = channel_id.trim().to_owned();
    let cache_ref = Arc::clone(cache);
    let mut on_complete = on_complete;
    let notify_cb = on_complete.take();
    let spawned = spawn_named(
        "otb-social-youtube".to_owned(),
        Box::new(move || {
            let result = match read_dpapi_secret(SOCIAL_YOUTUBE_SECRET_KEY) {
                Some(key) => fetch_youtube_stats(&target, &key),
                None => Err(SocialError::ApiKeyRequired),
            };
            if let Ok(mut guard) = cache_ref.lock() {
                if let Ok(ref stats) = result
                    && guard.youtube_baseline.is_none()
                    && !stats.hidden_subscriber_count
                {
                    guard.youtube_baseline = Some(stats.subscriber_count);
                }
                apply_refresh_result(&mut guard.youtube, generation, result, Instant::now());
            }
            if let Some(cb) = notify_cb {
                cb();
            }
        }),
    )
    .is_ok();
    if !spawned && let Ok(mut guard) = cache.lock() {
        apply_refresh_result(
            &mut guard.youtube,
            generation,
            Err(SocialError::Network),
            Instant::now(),
        );
    }
}

/// Runs a live connection check from the Settings drawer using the DPAPI-stored secret.
pub fn test_social_connection(widget_id: &str, target_id: &str) -> (bool, String) {
    match widget_id {
        SOCIAL_YOUTUBE_ID => {
            if normalize_social_handle(target_id).is_none() {
                return (false, loc::t(loc::Key::SocialStatusConfigure).to_owned());
            }
            let Some(key) = read_dpapi_secret(SOCIAL_YOUTUBE_SECRET_KEY) else {
                return (
                    false,
                    loc::t(loc::Key::SocialStatusApiKeyRequired).to_owned(),
                );
            };
            match fetch_youtube_stats(target_id, &key) {
                Ok(stats) => {
                    let count = if stats.hidden_subscriber_count {
                        "–".to_owned()
                    } else {
                        format_social_compact_count(stats.subscriber_count)
                    };
                    (true, format!("{} · {count}", stats.title))
                }
                Err(err) => (false, loc::t(err.status_key()).to_owned()),
            }
        }
        SOCIAL_X_ID => {
            if normalize_social_handle(target_id).is_none() {
                return (false, loc::t(loc::Key::SocialStatusConfigure).to_owned());
            }
            let Some(token) = read_dpapi_secret(SOCIAL_X_SECRET_KEY) else {
                return (
                    false,
                    loc::t(loc::Key::SocialStatusApiKeyRequired).to_owned(),
                );
            };
            match fetch_social_x_followers(target_id, &token) {
                Ok(stats) => {
                    let count =
                        format_social_compact_count_for_locale(stats.followers, loc::language());
                    (true, format!("{} · {count}", stats.handle))
                }
                Err(err) => (false, loc::t(err.status_key()).to_owned()),
            }
        }
        SOCIAL_INSTAGRAM_ID => {
            if normalize_social_handle(target_id).is_none() {
                return (false, loc::t(loc::Key::SocialStatusConfigure).to_owned());
            }
            let Some(token) = read_dpapi_secret(SOCIAL_INSTAGRAM_SECRET_KEY) else {
                return (
                    false,
                    loc::t(loc::Key::SocialStatusApiKeyRequired).to_owned(),
                );
            };
            match fetch_social_instagram_followers(target_id, &token) {
                Ok(stats) => {
                    let count =
                        format_social_compact_count_for_locale(stats.followers, loc::language());
                    (true, format!("{} · {count}", stats.handle))
                }
                Err(err) => (false, loc::t(err.status_key()).to_owned()),
            }
        }
        _ => (false, loc::t(loc::Key::SocialStatusUnavailable).to_owned()),
    }
}

/// Parses an official X API v2 `users/by/username/:username?user.fields=public_metrics` payload.
pub fn parse_x_user_metrics_response(body: &str) -> Result<SocialFollowerStats, SocialError> {
    let root: Value = serde_json::from_str(body).map_err(|_| SocialError::InvalidResponse)?;
    let Some(data) = root.get("data").and_then(Value::as_object) else {
        return Err(
            match root.pointer("/errors/0/type").and_then(Value::as_str) {
                Some(kind) if kind.ends_with("/not-authorized-for-resource") => {
                    SocialError::Restricted
                }
                Some(kind) if kind.ends_with("/resource-not-found") => SocialError::NotFound,
                _ => SocialError::InvalidResponse,
            },
        );
    };
    let username = data
        .get("username")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or(SocialError::InvalidResponse)?;
    let display_name = data
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(username)
        .to_owned();
    let metrics = data
        .get("public_metrics")
        .and_then(Value::as_object)
        .ok_or(SocialError::InvalidResponse)?;
    let followers =
        parse_u64_value(metrics.get("followers_count")).ok_or(SocialError::InvalidResponse)?;
    let following = parse_u64_value(metrics.get("following_count"));
    Ok(SocialFollowerStats {
        handle: format_social_handle(username),
        display_name,
        followers,
        following,
        delta_24h: None,
        avatar_url: None,
    })
}

/// Parses an Instagram Graph API user profile payload (`followers_count`, `follows_count`, `username`).
pub fn parse_instagram_metrics_response(
    body: &str,
    expected_handle: &str,
) -> Result<SocialFollowerStats, SocialError> {
    let root: Value = serde_json::from_str(body).map_err(|_| SocialError::InvalidResponse)?;
    if root.get("error").is_some() {
        return Err(SocialError::Unauthorized);
    }
    let username = root
        .get("username")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or(SocialError::InvalidResponse)?;
    // Instagram /me always describes the account that issued the token.
    if !username.eq_ignore_ascii_case(expected_handle.trim_start_matches('@')) {
        return Err(SocialError::AccountMismatch);
    }
    let display_name = root
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(username)
        .to_owned();
    let followers =
        parse_u64_value(root.get("followers_count")).ok_or(SocialError::InvalidResponse)?;
    let following = parse_u64_value(root.get("follows_count"));
    Ok(SocialFollowerStats {
        handle: format_social_handle(username),
        display_name,
        followers,
        following,
        delta_24h: None,
        avatar_url: None,
    })
}

fn fetch_social_twitch_followers(handle: &str) -> Result<SocialFollowerStats, SocialError> {
    let login = crate::telemetry::twitch::normalize_twitch_channel(handle)
        .ok_or(SocialError::NotConfigured)?;
    // The Twitch widget polls the same login; reuse its last follower count when fresh.
    if let Some((followers, display_name)) =
        crate::telemetry::twitch::cached_twitch_followers(&login, Instant::now())
    {
        return Ok(SocialFollowerStats {
            handle: format_social_handle(&login),
            display_name,
            followers,
            following: None,
            delta_24h: None,
            avatar_url: None,
        });
    }
    let body_req = crate::telemetry::twitch::build_twitch_gql_body(std::slice::from_ref(&login));
    let (status, body, retry_after) = winhttp_json(
        "POST",
        "gql.twitch.tv",
        "/gql",
        &[
            ("Accept", "application/json"),
            ("Content-Type", "application/json"),
            ("Client-Id", "kimne78kx3ncx6brgo4mv6wki5h1ko"),
        ],
        Some(&body_req),
    )
    .ok_or(SocialError::Network)?;
    classify_social_http_response(status, &body, retry_after, |payload| {
        let parsed =
            crate::telemetry::twitch::parse_twitch_gql(payload, std::slice::from_ref(&login));
        let Some(ch) = parsed.into_iter().next() else {
            return Err(SocialError::NotFound);
        };
        let followers = ch.followers.ok_or(SocialError::InvalidResponse)?;
        crate::telemetry::twitch::publish_twitch_followers(std::slice::from_ref(&ch));
        Ok(SocialFollowerStats {
            handle: format_social_handle(&ch.login),
            display_name: ch.display_name,
            followers,
            following: None,
            delta_24h: None,
            avatar_url: ch.avatar_url,
        })
    })
}

fn fetch_social_kick_followers(handle: &str) -> Result<SocialFollowerStats, SocialError> {
    let slug =
        crate::telemetry::kick::normalize_kick_channel(handle).ok_or(SocialError::NotConfigured)?;
    // The Kick widget polls the same slug; reuse its last channel state when fresh.
    if let Some(channel) = crate::telemetry::kick::cached_kick_channel(
        &slug,
        Instant::now(),
        Duration::from_secs(crate::telemetry::kick::KICK_POLL_SECS),
    ) && let Some(followers) = channel.followers
    {
        return Ok(SocialFollowerStats {
            handle: format_social_handle(&channel.slug),
            display_name: channel.display_name,
            followers,
            following: None,
            delta_24h: None,
            avatar_url: channel.avatar_url,
        });
    }
    let path = format!("/api/v2/channels/{}", percent_encode_query(&slug));
    let (status, body, retry_after) = winhttp_json(
        "GET",
        "kick.com",
        &path,
        &[("Accept", "application/json")],
        None,
    )
    .ok_or(SocialError::Network)?;
    classify_social_http_response(status, &body, retry_after, |payload| {
        let Some(ch) = crate::telemetry::kick::parse_kick_channel_json(payload, &slug) else {
            return Err(SocialError::NotFound);
        };
        let followers = ch.followers.ok_or(SocialError::InvalidResponse)?;
        crate::telemetry::kick::publish_kick_channels(std::slice::from_ref(&ch));
        Ok(SocialFollowerStats {
            handle: format_social_handle(&ch.slug),
            display_name: ch.display_name,
            followers,
            following: None,
            delta_24h: None,
            avatar_url: ch.avatar_url,
        })
    })
}

fn fetch_social_x_followers(
    handle: &str,
    bearer: &str,
) -> Result<SocialFollowerStats, SocialError> {
    let username = normalize_social_handle(handle).ok_or(SocialError::NotConfigured)?;
    let token = bearer.trim();
    if token.is_empty() || token.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(SocialError::NotConfigured);
    }
    let path = format!(
        "/2/users/by/username/{}?user.fields=public_metrics",
        percent_encode_query(&username)
    );
    let auth = format!("Bearer {token}");
    let (status, body, retry_after) = winhttp_json(
        "GET",
        X_API_HOST,
        &path,
        &[("Accept", "application/json"), ("Authorization", &auth)],
        None,
    )
    .ok_or(SocialError::Network)?;
    classify_social_http_response(status, &body, retry_after, parse_x_user_metrics_response)
}

fn fetch_social_instagram_followers(
    handle: &str,
    token: &str,
) -> Result<SocialFollowerStats, SocialError> {
    let username = normalize_social_handle(handle).ok_or(SocialError::NotConfigured)?;
    let tok = token.trim();
    if tok.is_empty() || tok.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(SocialError::NotConfigured);
    }
    let auth = format!("Bearer {tok}");
    let (status, body, retry_after) = winhttp_json(
        "GET",
        INSTAGRAM_GRAPH_HOST,
        "/me?fields=username,name,followers_count,follows_count",
        &[("Accept", "application/json"), ("Authorization", &auth)],
        None,
    )
    .ok_or(SocialError::Network)?;
    classify_social_http_response(status, &body, retry_after, |payload| {
        parse_instagram_metrics_response(payload, &username)
    })
}

fn apply_follower_result(
    slot: &mut SocialWidgetSnapshot<SocialFollowerStats>,
    generation: u64,
    result: Result<SocialFollowerStats, SocialError>,
    now: Instant,
) {
    // Only preserve a real 24h delta returned by the provider or a true 24h-old sample;
    // never mislabel a 10-minute poll diff as `delta_24h`.
    apply_refresh_result(slot, generation, result, now);
}

/// Refreshes a minimal social follower counter widget off the UI thread (10-minute cadence).
pub fn refresh_social_follower(
    cache: &Arc<Mutex<SocialCache>>,
    platform: SocialFollowerPlatform,
    handle: &str,
    force: bool,
) {
    if platform == SocialFollowerPlatform::YouTube {
        refresh_youtube(cache, handle, force);
        return;
    }
    let needs_secret = matches!(
        platform,
        SocialFollowerPlatform::Instagram | SocialFollowerPlatform::X
    );
    let has_secret = match platform {
        SocialFollowerPlatform::Instagram => has_dpapi_secret(SOCIAL_INSTAGRAM_SECRET_KEY),
        SocialFollowerPlatform::X => has_dpapi_secret(SOCIAL_X_SECRET_KEY),
        _ => true,
    };
    let now = Instant::now();
    let generation = {
        let Ok(mut guard) = cache.lock() else {
            return;
        };
        let slot = match platform {
            SocialFollowerPlatform::Twitch => &mut guard.twitch,
            SocialFollowerPlatform::Kick => &mut guard.kick,
            SocialFollowerPlatform::Instagram => &mut guard.instagram,
            SocialFollowerPlatform::X => &mut guard.x,
            SocialFollowerPlatform::YouTube => return,
        };
        prepare_refresh(slot, handle, !needs_secret || has_secret, force, now)
    };
    let Some(generation) = generation else {
        return;
    };
    let target = handle.trim().to_owned();
    let cache_ref = Arc::clone(cache);
    let thread_name = format!("otb-{}", platform.widget_id());
    let spawned = spawn_named(
        thread_name,
        Box::new(move || {
            let result = match platform {
                SocialFollowerPlatform::Twitch => fetch_social_twitch_followers(&target),
                SocialFollowerPlatform::Kick => fetch_social_kick_followers(&target),
                SocialFollowerPlatform::Instagram => {
                    match read_dpapi_secret(SOCIAL_INSTAGRAM_SECRET_KEY) {
                        Some(tok) => fetch_social_instagram_followers(&target, &tok),
                        None => Err(SocialError::ApiKeyRequired),
                    }
                }
                SocialFollowerPlatform::X => match read_dpapi_secret(SOCIAL_X_SECRET_KEY) {
                    Some(tok) => fetch_social_x_followers(&target, &tok),
                    None => Err(SocialError::ApiKeyRequired),
                },
                SocialFollowerPlatform::YouTube => Err(SocialError::NotConfigured),
            };
            if let Ok(mut guard) = cache_ref.lock() {
                let slot = match platform {
                    SocialFollowerPlatform::Twitch => &mut guard.twitch,
                    SocialFollowerPlatform::Kick => &mut guard.kick,
                    SocialFollowerPlatform::Instagram => &mut guard.instagram,
                    SocialFollowerPlatform::X => &mut guard.x,
                    SocialFollowerPlatform::YouTube => return,
                };
                apply_follower_result(slot, generation, result, Instant::now());
            }
        }),
    )
    .is_ok();
    if !spawned && let Ok(mut guard) = cache.lock() {
        let slot = match platform {
            SocialFollowerPlatform::Twitch => &mut guard.twitch,
            SocialFollowerPlatform::Kick => &mut guard.kick,
            SocialFollowerPlatform::Instagram => &mut guard.instagram,
            SocialFollowerPlatform::X => &mut guard.x,
            SocialFollowerPlatform::YouTube => return,
        };
        apply_follower_result(slot, generation, Err(SocialError::Network), Instant::now());
    }
}

#[cfg(test)]
#[path = "../../tests/unit/social_tests.rs"]
mod tests;
