// Zero-login, nick-only Kick live telemetry.
//
// Uses Kick's public channel endpoint (`GET https://kick.com/api/v2/channels/{slug}`),
// returning live status, live viewer count, stream title, category and exact follower count
// with zero OAuth login, account linking or API keys.
//
// The widget makes zero network requests until it is enabled *and* the user has
// configured at least one channel slug; polling refreshes every three minutes with
// `Retry-After` aware backoff.
use crate::telemetry::*;

pub const KICK_API_HOST: &str = "kick.com";
pub const KICK_POLL_SECS: u64 = 180;
pub const KICK_MAX_CHANNELS: usize = 12;

const KICK_BACKOFF_MIN_SECS: u64 = 60;
const KICK_BACKOFF_MAX_SECS: u64 = 3600;
const KICK_DEFAULT_RETRY_AFTER_SECS: u64 = 180;
const KICK_DEFAULT_TRANSIENT_BACKOFF_SECS: u64 = 120;

/// Parsed live and follower state for one configured Kick channel.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KickChannelStatus {
    pub slug: String,
    pub display_name: String,
    pub is_live: bool,
    pub title: String,
    pub category_name: String,
    pub viewers: u64,
    /// The channel is live but its viewer count is missing, so `viewers` is no reading.
    pub viewers_unknown: bool,
    pub followers: Option<u64>,
    /// UTC Unix seconds the current livestream started (`start_time`, else `created_at`);
    /// `None` while offline or when the field is missing or malformed.
    pub started_at_unix: Option<i64>,
}

/// Normalizes a user-entered channel slug or URL to Kick rules `[a-z0-9_-]{1,32}`.
///
/// Accepts plain handles (`elraenn`), `@`/`#` prefixed handles (`@xQc`), or full URLs
/// (`https://www.kick.com/elraenn/`).
pub fn normalize_kick_channel(raw: &str) -> Option<String> {
    let lower = raw.trim().to_ascii_lowercase();
    let mut s = lower.as_str();
    if let Some(rest) = s.strip_prefix("https://") {
        s = rest;
    } else if let Some(rest) = s.strip_prefix("http://") {
        s = rest;
    }
    if let Some(rest) = s.strip_prefix("www.") {
        s = rest;
    }
    if let Some(rest) = s.strip_prefix("kick.com/") {
        s = rest;
    }
    let s = s.trim_end_matches('/').trim_start_matches(['@', '#']);
    if s.is_empty() || s.len() > 32 {
        return None;
    }
    s.bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
        .then(|| s.to_owned())
}

/// Normalizes, de-duplicates and caps a channel list at [`KICK_MAX_CHANNELS`].
pub fn normalize_kick_channels<S: AsRef<str>>(channels: &[S]) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(channels.len());
    for raw in channels {
        if let Some(slug) = normalize_kick_channel(raw.as_ref())
            && !out.iter().any(|existing| existing == &slug)
        {
            out.push(slug);
            if out.len() >= KICK_MAX_CHANNELS {
                break;
            }
        }
    }
    out
}

/// Reads the configured channels from the `KickChannels` setting value. Accepts
/// either a JSON array of slugs or a single comma-separated string.
pub fn kick_channels_from_value(value: Option<&serde_json::Value>) -> Vec<String> {
    let Some(value) = value else {
        return Vec::new();
    };
    match value {
        serde_json::Value::Array(items) => {
            let owned: Vec<String> = items
                .iter()
                .filter_map(|item| item.as_str())
                .map(str::to_owned)
                .collect();
            normalize_kick_channels(&owned)
        }
        serde_json::Value::String(text) => {
            let parts: Vec<String> = text.split(',').map(str::to_owned).collect();
            normalize_kick_channels(&parts)
        }
        _ => Vec::new(),
    }
}

/// Parses one `GET /api/v2/channels/{slug}` JSON payload into a [`KickChannelStatus`].
///
/// Validates any returned `slug` through [`normalize_kick_channel`], falling back to
/// `requested_slug` so malformed or untrusted API strings can never leak into launch URLs.
pub fn parse_kick_channel_json(body: &str, requested_slug: &str) -> Option<KickChannelStatus> {
    let root: serde_json::Value = serde_json::from_str(body).ok()?;
    let obj = root.as_object()?;
    if !obj.contains_key("slug")
        && !obj.contains_key("user")
        && !obj.contains_key("followers_count")
        && !obj.contains_key("livestream")
    {
        return None;
    }

    let fallback_slug =
        normalize_kick_channel(requested_slug).unwrap_or_else(|| requested_slug.to_owned());
    let slug = obj
        .get("slug")
        .and_then(|value| value.as_str())
        .and_then(normalize_kick_channel)
        .unwrap_or(fallback_slug);
    let display_name = obj
        .get("user")
        .and_then(|user| user.get("username"))
        .and_then(|value| value.as_str())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map_or_else(|| slug.clone(), str::to_owned);
    let followers = obj
        .get("followers_count")
        .and_then(serde_json::Value::as_u64);

    let stream = obj
        .get("livestream")
        .filter(|value| value.is_object())
        .filter(|value| value.get("is_live").and_then(serde_json::Value::as_bool) != Some(false));
    let (is_live, viewers, title, category_name) = match stream {
        Some(stream) => (
            true,
            stream
                .get("viewer_count")
                .and_then(serde_json::Value::as_u64),
            stream
                .get("session_title")
                .and_then(|value| value.as_str())
                .map(str::trim)
                .unwrap_or_default()
                .to_owned(),
            stream
                .get("categories")
                .and_then(serde_json::Value::as_array)
                .and_then(|categories| categories.first())
                .and_then(|category| category.get("name"))
                .and_then(|value| value.as_str())
                .map(str::trim)
                .unwrap_or_default()
                .to_owned(),
        ),
        None => (false, None, String::new(), String::new()),
    };
    let started_at_unix = stream.and_then(|stream| {
        ["start_time", "created_at"]
            .iter()
            .filter_map(|key| stream.get(*key).and_then(serde_json::Value::as_str))
            .find_map(parse_iso8601_unix_secs)
    });

    Some(KickChannelStatus {
        slug,
        display_name,
        is_live,
        title,
        category_name,
        viewers: viewers.unwrap_or(0),
        viewers_unknown: is_live && viewers.is_none(),
        followers,
        started_at_unix,
    })
}

/// Sorts channels live-first, then descending viewers, descending followers, then ascending slug.
pub fn sort_kick_live_first(channels: &mut [KickChannelStatus]) {
    channels.sort_by(|a, b| {
        b.is_live
            .cmp(&a.is_live)
            .then_with(|| b.viewers.cmp(&a.viewers))
            .then_with(|| b.followers.cmp(&a.followers))
            .then_with(|| a.slug.cmp(&b.slug))
    });
}

/// Compact viewer or follower count (`950`, `7.7K`, `10K`, `1.5M`, `2M`).
pub fn format_kick_count(count: u64) -> String {
    if count >= 1_000_000 {
        let formatted = format!("{:.1}", count as f64 / 1_000_000.0);
        format!("{}M", formatted.trim_end_matches(".0"))
    } else if count >= 1_000 {
        let tenths = (count as f64 / 100.0).round();
        if tenths >= 10_000.0 {
            "1M".to_owned()
        } else {
            let formatted = format!("{:.1}", tenths / 10.0);
            format!("{}K", formatted.trim_end_matches(".0"))
        }
    } else {
        count.to_string()
    }
}

/// Cached Kick live & follower state. Stays completely empty until the widget is
/// enabled and configured, so a disabled widget never starts a thread, timer or request.
#[derive(Clone, Default)]
pub struct KickCache {
    pub channels: Vec<KickChannelStatus>,
    /// Normalized comma-joined slug list this cache belongs to.
    pub requested_key: String,
    pub last_fetch: Option<Instant>,
    pub loading: bool,
    /// Non-empty error marker (localized in the flyout, not stored translated here).
    pub error: bool,
    /// Earliest automatic retry after a rate limit or transient failure.
    pub retry_at: Option<Instant>,
    /// Monotonic fetch generation so a stale worker never clears a newer worker's `loading` flag.
    pub generation: u64,
}

impl KickCache {
    pub fn live_count(&self) -> u16 {
        let count = self.channels.iter().filter(|c| c.is_live).count();
        u16::try_from(count).unwrap_or(u16::MAX)
    }

    pub fn live_channels(&self) -> impl Iterator<Item = &KickChannelStatus> {
        self.channels.iter().filter(|c| c.is_live)
    }

    pub fn offline_channels(&self) -> impl Iterator<Item = &KickChannelStatus> {
        self.channels.iter().filter(|c| !c.is_live)
    }

    pub fn primary_channel(&self) -> Option<&KickChannelStatus> {
        self.channels.first()
    }
}

fn kick_cache_key(channels: &[String]) -> String {
    channels.join(",")
}

const KICK_CHANNEL_SHARE_SECS: u64 = 60;

/// Channel states fetched recently, shared between the Kick widget, the Social chip and any
/// flyout so the same slug is not requested twice within a short window.
static RECENT_CHANNELS: OnceLock<Mutex<HashMap<String, RecentKickChannel>>> = OnceLock::new();

struct RecentKickChannel {
    fetched_at: Instant,
    channel: KickChannelStatus,
}

fn recent_channels() -> &'static Mutex<HashMap<String, RecentKickChannel>> {
    RECENT_CHANNELS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Longest window any consumer may ask for; entries older than this are pruned.
fn channel_share_window() -> Duration {
    Duration::from_secs(KICK_POLL_SECS)
}

/// Publishes freshly fetched channel states for other consumers.
pub(crate) fn publish_kick_channels(channels: &[KickChannelStatus]) {
    publish_kick_channels_at(channels, Instant::now());
}

fn publish_kick_channels_at(channels: &[KickChannelStatus], now: Instant) {
    let Ok(mut cache) = recent_channels().lock() else {
        return;
    };
    cache.retain(|_, entry| {
        now.saturating_duration_since(entry.fetched_at) < channel_share_window()
    });
    for channel in channels {
        cache.insert(
            channel.slug.clone(),
            RecentKickChannel {
                fetched_at: now,
                channel: channel.clone(),
            },
        );
    }
}

/// Channel state of `slug` when it was fetched no longer than `max_age` ago.
pub(crate) fn cached_kick_channel(
    slug: &str,
    now: Instant,
    max_age: Duration,
) -> Option<KickChannelStatus> {
    let mut cache = recent_channels().lock().ok()?;
    let entry = cache.get(slug)?;
    if now.saturating_duration_since(entry.fetched_at) >= max_age {
        if now.saturating_duration_since(entry.fetched_at) >= channel_share_window() {
            cache.remove(slug);
        }
        return None;
    }
    let channel = entry.channel.clone();
    drop(cache);
    Some(channel)
}

fn fetch_kick_channel_http(slug: &str) -> Option<(u32, String, Option<u32>)> {
    let path = format!("/api/v2/channels/{slug}");
    let headers = [("Accept", "application/json")];
    super::http::winhttp_auth_json("GET", KICK_API_HOST, &path, &headers, None)
}

/// Refreshes the Kick cache off the UI thread. Returns immediately (touching no network)
/// while unconfigured, cooling down after a failure/rate-limit, or before the three-minute
/// polling interval elapses.
pub fn refresh_kick(cache: &Arc<Mutex<KickCache>>, channels: &[String], force: bool) {
    refresh_kick_with_notify(cache, channels, force, None::<fn()>);
}

/// Refreshes the Kick cache off the UI thread and invokes `on_complete` after the worker
/// commits (or abandons) its result, allowing an open live flyout to repaint immediately.
pub fn refresh_kick_with_notify<N>(
    cache: &Arc<Mutex<KickCache>>,
    channels: &[String],
    force: bool,
    on_complete: Option<N>,
) where
    N: FnOnce() + Send + 'static,
{
    refresh_kick_with_spawner_and_fetcher(
        cache,
        channels,
        force,
        spawn_named,
        fetch_kick_channel_http,
        on_complete,
    );
}

#[cfg(test)]
pub(crate) fn refresh_kick_with_spawner<S>(
    cache: &Arc<Mutex<KickCache>>,
    channels: &[String],
    force: bool,
    spawn: S,
) where
    S: FnOnce(String, Box<dyn FnOnce() + Send + 'static>) -> std::io::Result<()>,
{
    refresh_kick_with_spawner_and_fetcher(
        cache,
        channels,
        force,
        spawn,
        fetch_kick_channel_http,
        None::<fn()>,
    );
}

pub(crate) fn refresh_kick_with_spawner_and_fetcher<S, F, N>(
    cache: &Arc<Mutex<KickCache>>,
    channels: &[String],
    force: bool,
    spawn: S,
    mut fetch_channel: F,
    on_complete: Option<N>,
) where
    S: FnOnce(String, Box<dyn FnOnce() + Send + 'static>) -> std::io::Result<()>,
    F: FnMut(&str) -> Option<(u32, String, Option<u32>)> + Send + 'static,
    N: FnOnce() + Send + 'static,
{
    let channels = normalize_kick_channels(channels);
    if channels.is_empty() {
        if let Ok(mut guard) = cache.lock() {
            let next_gen = guard.generation.wrapping_add(1);
            *guard = KickCache {
                generation: next_gen,
                ..KickCache::default()
            };
        }
        return;
    }
    let key = kick_cache_key(&channels);
    let generation = if let Ok(mut guard) = cache.lock() {
        let changed = guard.requested_key != key;
        if changed {
            guard.generation = guard.generation.wrapping_add(1);
            guard.requested_key.clone_from(&key);
            guard.channels.clear();
            guard.last_fetch = None;
            guard.retry_at = None;
            guard.error = false;
            guard.loading = false;
        }
        let now = Instant::now();
        let stale = guard
            .last_fetch
            .is_none_or(|at| at.elapsed().as_secs() >= KICK_POLL_SECS);
        let cooling = guard.retry_at.is_some_and(|at| now < at);
        if !guard.loading && !cooling && (force || stale || changed) {
            guard.generation = guard.generation.wrapping_add(1);
            guard.loading = true;
            Some(guard.generation)
        } else {
            None
        }
    } else {
        None
    };
    let Some(generation) = generation else {
        return;
    };

    let worker_cache = Arc::clone(cache);
    let requested = channels;
    let spawned = spawn(
        "opentaskbar-kick".into(),
        Box::new(move || {
            let mut fetched: Vec<KickChannelStatus> = Vec::with_capacity(requested.len());
            let mut rate_limited = false;
            let mut had_error = false;
            let mut retry_after_secs: Option<u64> = None;

            for slug in &requested {
                let stale_worker = worker_cache.lock().is_ok_and(|guard| {
                    guard.generation != generation || guard.requested_key != key
                });
                if stale_worker {
                    if let Some(notify) = on_complete {
                        notify();
                    }
                    return;
                }

                if let Some(channel) = cached_kick_channel(
                    slug,
                    Instant::now(),
                    Duration::from_secs(KICK_CHANNEL_SHARE_SECS),
                ) {
                    fetched.push(channel);
                    continue;
                }

                match fetch_channel(slug) {
                    Some((200, text, _)) => {
                        if let Some(status) = parse_kick_channel_json(&text, slug) {
                            publish_kick_channels(std::slice::from_ref(&status));
                            fetched.push(status);
                        } else {
                            had_error = true;
                            break;
                        }
                    }
                    Some((404, _, _)) => {
                        fetched.push(KickChannelStatus {
                            slug: slug.clone(),
                            display_name: slug.clone(),
                            is_live: false,
                            title: String::new(),
                            category_name: String::new(),
                            viewers: 0,
                            viewers_unknown: false,
                            followers: None,
                            started_at_unix: None,
                        });
                    }
                    Some((429, _, retry)) => {
                        rate_limited = true;
                        retry_after_secs = Some(
                            retry
                                .map_or(KICK_DEFAULT_RETRY_AFTER_SECS, u64::from)
                                .clamp(KICK_BACKOFF_MIN_SECS, KICK_BACKOFF_MAX_SECS),
                        );
                        break;
                    }
                    Some((_, _, retry)) => {
                        had_error = true;
                        if let Some(secs) = retry {
                            retry_after_secs = Some(
                                u64::from(secs).clamp(KICK_BACKOFF_MIN_SECS, KICK_BACKOFF_MAX_SECS),
                            );
                        }
                        break;
                    }
                    None => {
                        had_error = true;
                        break;
                    }
                }
            }

            let now = Instant::now();
            if let Ok(mut guard) = worker_cache.lock() {
                // A newer fetch or channel list superseded this worker: never publish stale
                // results or clear the newer worker's `loading` flag.
                if guard.generation != generation || guard.requested_key != key {
                    drop(guard);
                    if let Some(notify) = on_complete {
                        notify();
                    }
                    return;
                }
                guard.loading = false;
                if !rate_limited && !had_error {
                    sort_kick_live_first(&mut fetched);
                    guard.channels = fetched;
                    guard.last_fetch = Some(now);
                    guard.retry_at = None;
                    guard.error = false;
                } else {
                    let backoff = retry_after_secs
                        .unwrap_or(KICK_DEFAULT_TRANSIENT_BACKOFF_SECS)
                        .clamp(KICK_BACKOFF_MIN_SECS, KICK_BACKOFF_MAX_SECS);
                    guard.retry_at = Some(now + Duration::from_secs(backoff));
                    if fetched.is_empty() {
                        guard.error = true;
                    } else {
                        for existing in &guard.channels {
                            if !fetched.iter().any(|item| item.slug == existing.slug) {
                                fetched.push(existing.clone());
                            }
                        }
                        sort_kick_live_first(&mut fetched);
                        guard.channels = fetched;
                        guard.error = false;
                    }
                }
            }

            if let Some(notify) = on_complete {
                notify();
            }
        }),
    )
    .is_ok();
    if !spawned
        && let Ok(mut guard) = cache.lock()
        && guard.generation == generation
    {
        guard.loading = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    #[test]
    fn normalizes_handles_urls_hyphens_and_rejects_invalid() {
        assert_eq!(
            normalize_kick_channel("  Elraenn "),
            Some("elraenn".to_owned())
        );
        assert_eq!(normalize_kick_channel("@xQc"), Some("xqc".to_owned()));
        assert_eq!(
            normalize_kick_channel("#jahrein"),
            Some("jahrein".to_owned())
        );
        assert_eq!(
            normalize_kick_channel("https://www.kick.com/xQc/"),
            Some("xqc".to_owned())
        );
        assert_eq!(
            normalize_kick_channel("http://kick.com/my-chan_123/"),
            Some("my-chan_123".to_owned())
        );
        assert_eq!(
            normalize_kick_channel("KICK.COM/@Elraenn/"),
            Some("elraenn".to_owned())
        );
        assert_eq!(normalize_kick_channel("bad name"), None);
        assert_eq!(normalize_kick_channel("../evil?x=1"), None);
        assert_eq!(normalize_kick_channel("https://kick.com/"), None);
        assert_eq!(normalize_kick_channel("a".repeat(33).as_str()), None);
        assert_eq!(
            normalize_kick_channel("a".repeat(32).as_str()),
            Some("a".repeat(32))
        );
        assert_eq!(normalize_kick_channel(""), None);
    }

    #[test]
    fn normalizes_dedupes_and_caps_channel_lists() {
        let input = vec![
            "https://kick.com/Elraenn/",
            "@xqc",
            "ELRAENN",
            "bad name",
            "my-stream_1",
        ];
        let out = normalize_kick_channels(&input);
        assert_eq!(out, vec!["elraenn", "xqc", "my-stream_1"]);

        let many: Vec<String> = (0..20).map(|i| format!("channel-{i}")).collect();
        assert_eq!(normalize_kick_channels(&many).len(), KICK_MAX_CHANNELS);
    }

    #[test]
    fn parses_comma_string_and_array_settings() {
        let string = serde_json::json!("elraenn, https://kick.com/xqc/ , @jahrein");
        assert_eq!(
            kick_channels_from_value(Some(&string)),
            vec!["elraenn", "xqc", "jahrein"]
        );
        let array = serde_json::json!(["elraenn", "xQc", "bad name"]);
        assert_eq!(
            kick_channels_from_value(Some(&array)),
            vec!["elraenn", "xqc"]
        );
        assert_eq!(kick_channels_from_value(None), Vec::<String>::new());
    }

    #[test]
    fn parses_live_and_offline_channel_json() {
        let live_body = serde_json::json!({
            "slug": "xqc",
            "followers_count": 1_942_619_u64,
            "user": { "username": "xQc" },
            "livestream": {
                "viewer_count": 7669,
                "start_time": "2024-05-01 18:30:00",
                "session_title": "BIG STREAM TODAY",
                "categories": [
                    { "name": "Just Chatting" }
                ]
            }
        })
        .to_string();
        let live = parse_kick_channel_json(&live_body, "xqc").unwrap();
        assert_eq!(live.slug, "xqc");
        assert_eq!(live.display_name, "xQc");
        assert!(live.is_live);
        assert_eq!(live.viewers, 7669);
        assert_eq!(live.followers, Some(1_942_619));
        assert_eq!(live.title, "BIG STREAM TODAY");
        assert_eq!(live.category_name, "Just Chatting");
        assert_eq!(live.started_at_unix, Some(1_714_588_200));

        let offline_body = serde_json::json!({
            "slug": "elraenn",
            "followers_count": 1_546_197_u64,
            "user": { "username": "Elraenn" },
            "livestream": null
        })
        .to_string();
        let offline = parse_kick_channel_json(&offline_body, "elraenn").unwrap();
        assert_eq!(offline.slug, "elraenn");
        assert_eq!(offline.display_name, "Elraenn");
        assert!(!offline.is_live);
        assert_eq!(offline.viewers, 0);
        assert_eq!(offline.followers, Some(1_546_197));
        assert_eq!(offline.title, "");
        assert_eq!(offline.category_name, "");
        assert_eq!(offline.started_at_unix, None);
    }

    #[test]
    fn rejects_invalid_response_slug_and_unrelated_json() {
        let bad_slug = serde_json::json!({
            "slug": "../evil?x=1",
            "user": { "username": "Bad" },
            "livestream": null
        })
        .to_string();
        let parsed = parse_kick_channel_json(&bad_slug, "elraenn").unwrap();
        assert_eq!(parsed.slug, "elraenn");
        assert_eq!(parsed.display_name, "Bad");

        assert!(parse_kick_channel_json(r#"{"message":"not found"}"#, "elraenn").is_none());
        assert!(parse_kick_channel_json("not json", "elraenn").is_none());
    }

    #[test]
    fn a_missing_viewer_count_is_not_read_as_zero() {
        let read = |stream: serde_json::Value| {
            let body = serde_json::json!({ "slug": "deniz", "livestream": stream }).to_string();
            let parsed = parse_kick_channel_json(&body, "deniz").unwrap();
            (parsed.viewers, parsed.viewers_unknown)
        };
        assert_eq!(read(serde_json::json!({ "viewer_count": 0 })), (0, false));
        assert_eq!(read(serde_json::json!({ "viewer_count": null })), (0, true));
        assert_eq!(read(serde_json::json!({})), (0, true));
        assert_eq!(read(serde_json::Value::Null), (0, false));
    }

    #[test]
    fn sorts_live_then_viewers_then_followers_then_slug() {
        let mut channels = vec![
            KickChannelStatus {
                slug: "zeta".into(),
                is_live: false,
                followers: Some(100),
                ..Default::default()
            },
            KickChannelStatus {
                slug: "alpha".into(),
                is_live: false,
                followers: Some(500_000),
                ..Default::default()
            },
            KickChannelStatus {
                slug: "ghost".into(),
                is_live: false,
                followers: None,
                ..Default::default()
            },
            KickChannelStatus {
                slug: "small-live".into(),
                is_live: true,
                viewers: 50,
                followers: Some(1_000_000),
                ..Default::default()
            },
            KickChannelStatus {
                slug: "big-live".into(),
                is_live: true,
                viewers: 7_669,
                followers: Some(100_000),
                ..Default::default()
            },
        ];
        sort_kick_live_first(&mut channels);
        assert_eq!(
            channels.iter().map(|c| c.slug.as_str()).collect::<Vec<_>>(),
            vec!["big-live", "small-live", "alpha", "zeta", "ghost"]
        );
    }

    #[test]
    fn formats_counts_compactly() {
        assert_eq!(format_kick_count(0), "0");
        assert_eq!(format_kick_count(950), "950");
        assert_eq!(format_kick_count(1_000), "1K");
        assert_eq!(format_kick_count(7_669), "7.7K");
        assert_eq!(format_kick_count(12_400), "12.4K");
        assert_eq!(format_kick_count(999_950), "1M");
        assert_eq!(format_kick_count(1_546_197), "1.5M");
        assert_eq!(format_kick_count(2_000_000), "2M");
    }

    #[test]
    fn empty_channel_list_makes_no_request() {
        let cache = Arc::new(Mutex::new(KickCache::default()));
        let spawned = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&spawned);
        refresh_kick_with_spawner(&cache, &[], true, move |_name, _work| {
            flag.store(true, Ordering::SeqCst);
            Ok(())
        });
        assert!(!spawned.load(Ordering::SeqCst));
        assert_eq!(
            cache.lock().unwrap().channels,
            Vec::<KickChannelStatus>::new()
        );
    }

    #[test]
    fn forced_refresh_runs_immediately_after_successful_fetch() {
        let cache = Arc::new(Mutex::new(KickCache {
            requested_key: "elraenn".to_owned(),
            last_fetch: Some(Instant::now()),
            retry_at: None,
            ..Default::default()
        }));
        let spawned = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&spawned);
        refresh_kick_with_spawner(
            &cache,
            &["elraenn".to_owned()],
            true,
            move |_name, _work| {
                flag.store(true, Ordering::SeqCst);
                Ok(())
            },
        );
        assert!(spawned.load(Ordering::SeqCst));
    }

    #[test]
    fn handles_404_as_offline_channel_without_followers() {
        let cache = Arc::new(Mutex::new(KickCache::default()));
        let notified = Arc::new(AtomicBool::new(false));
        let notified_flag = Arc::clone(&notified);
        refresh_kick_with_spawner_and_fetcher(
            &cache,
            &["ghost".to_owned()],
            true,
            |_name, work| {
                work();
                Ok(())
            },
            |_slug| Some((404, String::new(), None)),
            Some(move || notified_flag.store(true, Ordering::SeqCst)),
        );
        let snap = cache.lock().unwrap().clone();
        assert!(!snap.error);
        assert!(!snap.loading);
        assert!(snap.last_fetch.is_some());
        assert_eq!(snap.channels.len(), 1);
        assert_eq!(snap.channels[0].slug, "ghost");
        assert!(!snap.channels[0].is_live);
        assert_eq!(snap.channels[0].followers, None);
        assert!(notified.load(Ordering::SeqCst));
    }

    #[test]
    fn stops_remaining_requests_on_429_and_clamps_retry_after() {
        let cache = Arc::new(Mutex::new(KickCache::default()));
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_ref = Arc::clone(&calls);
        let before = Instant::now();
        refresh_kick_with_spawner_and_fetcher(
            &cache,
            &["a".to_owned(), "b".to_owned(), "c".to_owned()],
            true,
            |_name, work| {
                work();
                Ok(())
            },
            move |_slug| {
                calls_ref.fetch_add(1, Ordering::SeqCst);
                Some((429, String::new(), Some(10)))
            },
            None::<fn()>,
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let snap = cache.lock().unwrap().clone();
        assert!(snap.error);
        assert!(!snap.loading);
        let retry_at = snap.retry_at.expect("retry_at must be set on 429");
        let delay = retry_at.saturating_duration_since(before).as_secs();
        assert!(
            (58..=62).contains(&delay),
            "expected ~60s clamp, got {delay}s"
        );
    }

    #[test]
    fn stale_worker_does_not_overwrite_newer_requested_key_or_loading_flag() {
        let cache = Arc::new(Mutex::new(KickCache::default()));
        let worker_cache = Arc::clone(&cache);
        type QueuedJob = Box<dyn FnOnce() + Send + 'static>;
        let queued_new_worker: Arc<Mutex<Option<QueuedJob>>> = Arc::new(Mutex::new(None));
        let queued_ref = Arc::clone(&queued_new_worker);
        refresh_kick_with_spawner_and_fetcher(
            &cache,
            &["oldchan".to_owned()],
            true,
            |_name, work| {
                work();
                Ok(())
            },
            move |_slug| {
                // Simulate user editing KickChannels while worker A is in flight:
                // worker B is now queued and owns `loading == true`.
                let slot = Arc::clone(&queued_ref);
                refresh_kick_with_spawner_and_fetcher(
                    &worker_cache,
                    &["newchan".to_owned()],
                    true,
                    move |_name, work| {
                        *slot.lock().unwrap() = Some(work);
                        Ok(())
                    },
                    |_slug| {
                        Some((
                            200,
                            serde_json::json!({
                                "slug": "newchan",
                                "followers_count": 42_000,
                                "user": { "username": "NewChan" },
                                "livestream": { "is_live": false, "viewer_count": 0 }
                            })
                            .to_string(),
                            None,
                        ))
                    },
                    None::<fn()>,
                );
                Some((
                    200,
                    serde_json::json!({
                        "slug": "oldchan",
                        "followers_count": 1000,
                        "user": { "username": "OldChan" },
                        "livestream": null
                    })
                    .to_string(),
                    None,
                ))
            },
            None::<fn()>,
        );
        // Stale worker A exited without overwriting `newchan` or clearing worker B's `loading`.
        let mid = cache.lock().unwrap().clone();
        assert_eq!(mid.requested_key, "newchan");
        assert_eq!(mid.channels, Vec::<KickChannelStatus>::new());
        assert!(mid.loading);

        // Now run worker B and verify it commits cleanly and treats `is_live: false` as offline.
        let work_b = queued_new_worker
            .lock()
            .unwrap()
            .take()
            .expect("worker B must have been spawned");
        work_b();
        let final_snap = cache.lock().unwrap().clone();
        assert_eq!(final_snap.requested_key, "newchan");
        assert!(!final_snap.loading);
        assert_eq!(final_snap.channels.len(), 1);
        assert_eq!(final_snap.channels[0].slug, "newchan");
        assert!(!final_snap.channels[0].is_live);
        assert_eq!(final_snap.channels[0].followers, Some(42_000));
    }

    #[test]
    fn fetched_channels_are_shared_with_short_and_long_windows() {
        let now = Instant::now();
        let channel = KickChannelStatus {
            slug: "share-test-slug".to_owned(),
            display_name: "Share Test".to_owned(),
            followers: Some(42),
            ..KickChannelStatus::default()
        };
        publish_kick_channels_at(std::slice::from_ref(&channel), now);
        let short = Duration::from_secs(KICK_CHANNEL_SHARE_SECS);
        assert_eq!(
            cached_kick_channel("share-test-slug", now, short),
            Some(channel.clone())
        );
        // The widget's short window has passed but the Social chip's longer one has not.
        assert_eq!(
            cached_kick_channel("share-test-slug", now + short, short),
            None
        );
        assert_eq!(
            cached_kick_channel("share-test-slug", now + short, channel_share_window()),
            Some(channel)
        );
        // Past every window the entry is dropped.
        assert_eq!(
            cached_kick_channel(
                "share-test-slug",
                now + channel_share_window(),
                channel_share_window()
            ),
            None
        );
        assert_eq!(
            cached_kick_channel("share-test-slug", now, channel_share_window()),
            None
        );
    }
}
