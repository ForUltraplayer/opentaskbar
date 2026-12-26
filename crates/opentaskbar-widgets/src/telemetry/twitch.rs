// Tokenless Twitch live telemetry.
//
// Uses Twitch's public web GraphQL endpoint with the publicly shipped web
// `Client-Id`, so no OAuth login, user token or account linking is ever needed.
// The widget makes zero network requests until it is enabled *and* the user has
// configured at least one channel login; polling is a single-operation `users(logins:)`
// query every three minutes with `Retry-After` aware backoff.
use crate::telemetry::loc;
use crate::telemetry::*;

/// Public web GraphQL client id used by twitch.tv itself (no user token required).
pub const TWITCH_GQL_CLIENT_ID: &str = "kimne78kx3ncx6brgo4mv6wki5h1ko";
pub const TWITCH_GQL_HOST: &str = "gql.twitch.tv";
pub const TWITCH_GQL_PATH: &str = "/gql";
pub const TWITCH_POLL_SECS: u64 = 180;
pub const TWITCH_MAX_CHANNELS: usize = 12;

/// Single-operation GraphQL query fetching live stream state and follower counts for all
/// configured channel logins in one request.
const TWITCH_GQL_QUERY: &str = "query($logins:[String!]!){users(logins:$logins){login displayName profileImageURL(width:300) followers{totalCount} stream{id title viewersCount createdAt game{name}}}}";

/// Parsed live state for one configured Twitch channel.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TwitchChannelStatus {
    pub login: String,
    pub display_name: String,
    pub is_live: bool,
    pub title: String,
    pub game_name: String,
    pub viewers: u64,
    /// The channel is live but its viewer count is missing, so `viewers` is no reading.
    pub viewers_unknown: bool,
    pub followers: Option<u64>,
    /// UTC Unix seconds the current broadcast started (`stream.createdAt`); `None` while
    /// offline or when the field is missing or malformed.
    pub started_at_unix: Option<i64>,
    /// Validated HTTPS channel avatar URL (`profileImageURL(width: 300)`), when provided.
    pub avatar_url: Option<String>,
}

/// Validates a bare lowercase Twitch channel login against `[a-z0-9_]{1,25}`.
fn is_valid_twitch_login(login: &str) -> bool {
    !login.is_empty()
        && login.len() <= 25
        && login
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// Normalizes a user-entered channel login (or `twitch.tv/<login>` URL / `@nick` / `#nick`)
/// to the Twitch rules `[a-z0-9_]{1,25}`.
pub fn normalize_twitch_channel(raw: &str) -> Option<String> {
    let lower = raw.trim().to_ascii_lowercase();
    let stripped = lower
        .strip_prefix("https://www.twitch.tv/")
        .or_else(|| lower.strip_prefix("http://www.twitch.tv/"))
        .or_else(|| lower.strip_prefix("https://twitch.tv/"))
        .or_else(|| lower.strip_prefix("http://twitch.tv/"))
        .or_else(|| lower.strip_prefix("www.twitch.tv/"))
        .or_else(|| lower.strip_prefix("twitch.tv/"))
        .unwrap_or(lower.as_str());
    let candidate = stripped
        .trim_end_matches('/')
        .trim_start_matches(['@', '#']);
    is_valid_twitch_login(candidate).then(|| candidate.to_owned())
}

/// Normalizes, de-duplicates and caps a channel list at [`TWITCH_MAX_CHANNELS`].
pub fn normalize_twitch_channels<S: AsRef<str>>(channels: &[S]) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(channels.len());
    for raw in channels {
        if let Some(login) = normalize_twitch_channel(raw.as_ref())
            && !out.iter().any(|existing| existing == &login)
        {
            out.push(login);
            if out.len() >= TWITCH_MAX_CHANNELS {
                break;
            }
        }
    }
    out
}

/// Reads the configured channels from the `TwitchChannels` setting value. Accepts
/// either a JSON array of logins or a single comma-separated string.
pub fn twitch_channels_from_value(value: Option<&serde_json::Value>) -> Vec<String> {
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
            normalize_twitch_channels(&owned)
        }
        serde_json::Value::String(text) => {
            let parts: Vec<String> = text.split(',').map(str::to_owned).collect();
            normalize_twitch_channels(&parts)
        }
        _ => Vec::new(),
    }
}

/// Builds the single-operation GraphQL request body for the configured logins.
pub fn build_twitch_gql_body(channels: &[String]) -> String {
    serde_json::json!({
        "query": TWITCH_GQL_QUERY,
        "variables": { "logins": channels },
    })
    .to_string()
}

/// Sorts channels live-first, then by descending viewer count, descending follower count,
/// and ascending login.
pub fn sort_twitch_live_first(channels: &mut [TwitchChannelStatus]) {
    channels.sort_by(|a, b| {
        b.is_live
            .cmp(&a.is_live)
            .then_with(|| b.viewers.cmp(&a.viewers))
            .then_with(|| b.followers.cmp(&a.followers))
            .then_with(|| a.login.cmp(&b.login))
    });
}

fn validated_response_login(user: &serde_json::Value) -> Option<String> {
    let raw = user.get("login")?.as_str()?.trim().to_ascii_lowercase();
    is_valid_twitch_login(&raw).then_some(raw)
}

/// Parses a `users(logins:)` GraphQL response into channel statuses. `requested` supplies
/// the login for null/unknown channel entries so missing channels still appear offline with
/// `followers: None` instead of silently disappearing. Returns an empty `Vec` when the
/// response lacks a `data.users` array (e.g. cold-edge `{"data":{}}`).
pub fn parse_twitch_gql(body: &str, requested: &[String]) -> Vec<TwitchChannelStatus> {
    if requested.is_empty() {
        return Vec::new();
    }
    let root: serde_json::Value = match serde_json::from_str(body) {
        Ok(value) => value,
        Err(_) => return Vec::new(),
    };
    let Some(users) = root
        .get("data")
        .and_then(|data| data.get("users"))
        .and_then(serde_json::Value::as_array)
    else {
        return Vec::new();
    };
    let mut out: Vec<TwitchChannelStatus> = Vec::with_capacity(requested.len());
    for (index, requested_login) in requested.iter().enumerate() {
        let user = users
            .iter()
            .find(|entry| {
                !entry.is_null()
                    && validated_response_login(entry)
                        .as_deref()
                        .is_some_and(|login| login == requested_login.as_str())
            })
            .or_else(|| {
                users
                    .get(index)
                    .filter(|entry| !entry.is_null() && validated_response_login(entry).is_none())
            });
        let Some(user) = user else {
            out.push(TwitchChannelStatus {
                login: requested_login.clone(),
                display_name: requested_login.clone(),
                followers: None,
                ..Default::default()
            });
            continue;
        };
        let login = validated_response_login(user).unwrap_or_else(|| requested_login.clone());
        let display_name = user
            .get("displayName")
            .and_then(|value| value.as_str())
            .map(str::to_owned)
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| login.clone());
        let followers = user
            .get("followers")
            .and_then(|followers| followers.get("totalCount"))
            .and_then(serde_json::Value::as_u64);
        let stream = user.get("stream").filter(|stream| !stream.is_null());
        let (is_live, title, game_name, viewers) = match stream {
            Some(stream) => (
                true,
                stream
                    .get("title")
                    .and_then(|value| value.as_str())
                    .unwrap_or_default()
                    .to_owned(),
                stream
                    .get("game")
                    .and_then(|game| game.get("name"))
                    .and_then(|value| value.as_str())
                    .unwrap_or_default()
                    .to_owned(),
                stream
                    .get("viewersCount")
                    .and_then(serde_json::Value::as_u64),
            ),
            None => (false, String::new(), String::new(), None),
        };
        let started_at_unix = stream
            .and_then(|stream| stream.get("createdAt"))
            .and_then(serde_json::Value::as_str)
            .and_then(parse_iso8601_unix_secs);
        let avatar_url = crate::telemetry::social::sanitize_https_avatar_url(
            user.get("profileImageURL")
                .and_then(serde_json::Value::as_str),
        );
        out.push(TwitchChannelStatus {
            login,
            display_name,
            is_live,
            title,
            game_name,
            viewers: viewers.unwrap_or(0),
            viewers_unknown: is_live && viewers.is_none(),
            followers,
            started_at_unix,
            avatar_url,
        });
    }
    sort_twitch_live_first(&mut out);
    out
}

/// Compact viewer / follower count in the active locale (`12.4K`, `4.8M`, `987`).
/// Delegates to the shared locale-aware formatter so Twitch no longer hardcodes
/// the `.` separator while the other social chips localise it.
pub fn format_twitch_count(count: u64) -> String {
    format_social_compact_count_for_locale(count, loc::language())
}

/// Compact viewer count (`12.4K`, `1.2M`, `987`).
pub fn format_twitch_viewers(viewers: u64) -> String {
    format_twitch_count(viewers)
}

/// Returns `true` when an HTTP 200 GraphQL response contains a `"data"` object without a
/// `"users"` array (e.g. cold-edge `{"data":{}}`), which warrants a single automatic retry.
pub(crate) fn is_empty_twitch_gql_users_payload(body: &str) -> bool {
    let Ok(root) = serde_json::from_str::<serde_json::Value>(body) else {
        return false;
    };
    let Some(data) = root.get("data").and_then(serde_json::Value::as_object) else {
        return false;
    };
    !data.get("users").is_some_and(serde_json::Value::is_array)
}

/// Runs the Twitch GraphQL POST through `post`, retrying automatically at most once when
/// HTTP 200 returns an empty `{"data":{}}` object with no `users` array.
pub(crate) fn fetch_twitch_statuses_with<F>(
    requested: &[String],
    mut post: F,
) -> (Option<Vec<TwitchChannelStatus>>, Option<u32>)
where
    F: FnMut() -> Option<(u32, String, Option<u32>)>,
{
    let mut retry_after = None;
    for attempt in 0..2 {
        let Some((status, text, retry)) = post() else {
            return (None, retry_after);
        };
        retry_after = retry;
        if status != 200 {
            return (None, retry_after);
        }
        let statuses = parse_twitch_gql(&text, requested);
        if !statuses.is_empty() {
            return (Some(statuses), retry_after);
        }
        if attempt == 0 && is_empty_twitch_gql_users_payload(&text) {
            continue;
        }
        return (None, retry_after);
    }
    (None, retry_after)
}

/// Cached Twitch live state. Its contents stay empty until the widget is enabled and
/// configured, so a disabled widget never starts a thread, timer or HTTP request.
#[derive(Clone, Default)]
pub struct TwitchCache {
    pub channels: Vec<TwitchChannelStatus>,
    /// Normalized comma-joined login list this cache belongs to.
    pub requested_key: String,
    pub last_fetch: Option<Instant>,
    pub loading: bool,
    /// A non-empty error marker (localized in the flyout, not stored translated here).
    pub error: bool,
    /// Earliest automatic retry after a rate limit or failure.
    pub retry_at: Option<Instant>,
    /// Monotonic fetch generation so a stale worker never clears a newer worker's `loading` flag.
    pub generation: u64,
}

impl TwitchCache {
    pub fn live_count(&self) -> u16 {
        let count = self.channels.iter().filter(|c| c.is_live).count();
        u16::try_from(count).unwrap_or(u16::MAX)
    }

    pub fn live_channels(&self) -> impl Iterator<Item = &TwitchChannelStatus> {
        self.channels.iter().filter(|c| c.is_live)
    }

    pub fn offline_channels(&self) -> impl Iterator<Item = &TwitchChannelStatus> {
        self.channels.iter().filter(|c| !c.is_live)
    }
}

fn twitch_cache_key(channels: &[String]) -> String {
    channels.join(",")
}

/// Follower counts fetched within the last poll interval, shared with the Social chip so a
/// login configured in both widgets is not requested twice. Only counts are kept; live state
/// still comes from each widget's own cache.
static RECENT_FOLLOWERS: OnceLock<Mutex<HashMap<String, RecentTwitchFollowers>>> = OnceLock::new();

struct RecentTwitchFollowers {
    fetched_at: Instant,
    followers: u64,
    display_name: String,
}

fn recent_followers() -> &'static Mutex<HashMap<String, RecentTwitchFollowers>> {
    RECENT_FOLLOWERS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn follower_share_window() -> Duration {
    Duration::from_secs(TWITCH_POLL_SECS)
}

/// Publishes the follower counts of a completed widget fetch for the Social chip.
pub(crate) fn publish_twitch_followers(channels: &[TwitchChannelStatus]) {
    publish_twitch_followers_at(channels, Instant::now());
}

fn publish_twitch_followers_at(channels: &[TwitchChannelStatus], now: Instant) {
    let Ok(mut cache) = recent_followers().lock() else {
        return;
    };
    cache.retain(|_, entry| {
        now.saturating_duration_since(entry.fetched_at) < follower_share_window()
    });
    for channel in channels {
        if let Some(followers) = channel.followers {
            cache.insert(
                channel.login.clone(),
                RecentTwitchFollowers {
                    fetched_at: now,
                    followers,
                    display_name: channel.display_name.clone(),
                },
            );
        }
    }
}

/// Follower count of `login` when the Twitch widget fetched it within the share window.
pub(crate) fn cached_twitch_followers(login: &str, now: Instant) -> Option<(u64, String)> {
    let mut cache = recent_followers().lock().ok()?;
    let entry = cache.get(login)?;
    if now.saturating_duration_since(entry.fetched_at) >= follower_share_window() {
        cache.remove(login);
        return None;
    }
    let followers = (entry.followers, entry.display_name.clone());
    drop(cache);
    Some(followers)
}

/// Refreshes the Twitch cache off the UI thread. Returns immediately (touching no
/// network) while disabled/unconfigured, cooling down after a failure, or before the
/// three-minute polling interval elapses.
pub fn refresh_twitch(cache: &Arc<Mutex<TwitchCache>>, channels: &[String], force: bool) {
    refresh_twitch_with_spawner(cache, channels, force, spawn_named);
}

pub(crate) fn refresh_twitch_with_spawner<S>(
    cache: &Arc<Mutex<TwitchCache>>,
    channels: &[String],
    force: bool,
    spawn: S,
) where
    S: FnOnce(String, Box<dyn FnOnce() + Send + 'static>) -> std::io::Result<()>,
{
    let channels = normalize_twitch_channels(channels);
    if channels.is_empty() {
        if let Ok(mut guard) = cache.lock() {
            let next_gen = guard.generation.wrapping_add(1);
            *guard = TwitchCache {
                generation: next_gen,
                ..TwitchCache::default()
            };
        }
        return;
    }
    let key = twitch_cache_key(&channels);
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
            .is_none_or(|at| at.elapsed().as_secs() >= TWITCH_POLL_SECS);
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
    let body = build_twitch_gql_body(&channels);
    let requested = channels.clone();
    let spawned = spawn(
        "opentaskbar-twitch".into(),
        Box::new(move || {
            let headers = [
                ("Client-Id", TWITCH_GQL_CLIENT_ID),
                ("Content-Type", "application/json"),
                ("Accept", "application/json"),
            ];
            let (parsed, retry_after) = fetch_twitch_statuses_with(&requested, || {
                super::http::winhttp_auth_json(
                    "POST",
                    TWITCH_GQL_HOST,
                    TWITCH_GQL_PATH,
                    &headers,
                    Some(&body),
                )
            });
            let now = Instant::now();
            let failed = parsed.is_none();
            let mut committed: Option<Vec<TwitchChannelStatus>> = None;
            if let Ok(mut guard) = worker_cache.lock() {
                // A different configured list or newer fetch started while this fetch was in flight:
                // never publish stale results or clear the newer worker's `loading` flag.
                if guard.generation != generation || guard.requested_key != key {
                    return;
                }
                guard.loading = false;
                guard.error = failed;
                if let Some(statuses) = parsed {
                    guard.channels = statuses;
                    guard.last_fetch = Some(now);
                    guard.retry_at = None;
                    committed = Some(guard.channels.clone());
                } else {
                    let backoff = retry_after.map_or(120, u64::from).clamp(30, 900);
                    guard.retry_at = Some(now + Duration::from_secs(backoff));
                }
            }
            if let Some(channels) = committed {
                publish_twitch_followers_at(&channels, now);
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

    #[test]
    fn normalizes_valid_logins_urls_and_prefixes_and_rejects_invalid() {
        assert_eq!(
            normalize_twitch_channel("  Elraenn "),
            Some("elraenn".to_owned())
        );
        assert_eq!(
            normalize_twitch_channel("@elraenn"),
            Some("elraenn".to_owned())
        );
        assert_eq!(
            normalize_twitch_channel("#shroud"),
            Some("shroud".to_owned())
        );
        assert_eq!(
            normalize_twitch_channel("lirik_123"),
            Some("lirik_123".to_owned())
        );
        assert_eq!(
            normalize_twitch_channel("twitch.tv/elraenn"),
            Some("elraenn".to_owned())
        );
        assert_eq!(
            normalize_twitch_channel("twitch.tv/elraenn/"),
            Some("elraenn".to_owned())
        );
        assert_eq!(
            normalize_twitch_channel("www.twitch.tv/Elraenn/"),
            Some("elraenn".to_owned())
        );
        assert_eq!(
            normalize_twitch_channel("https://twitch.tv/elraenn"),
            Some("elraenn".to_owned())
        );
        assert_eq!(
            normalize_twitch_channel("https://www.twitch.tv/Elraenn/"),
            Some("elraenn".to_owned())
        );
        assert_eq!(
            normalize_twitch_channel("http://twitch.tv/@Elraenn/"),
            Some("elraenn".to_owned())
        );
        assert_eq!(normalize_twitch_channel("https://evil.com/elraenn"), None);
        assert_eq!(
            normalize_twitch_channel("https://twitch.tv/elraenn/videos"),
            None
        );
        assert_eq!(normalize_twitch_channel("bad name"), None);
        assert_eq!(normalize_twitch_channel("toolonglogin_toolonglogins"), None);
        assert_eq!(normalize_twitch_channel("@"), None);
        assert_eq!(normalize_twitch_channel("https://twitch.tv/"), None);
        assert_eq!(normalize_twitch_channel(""), None);
    }

    #[test]
    fn normalizes_dedupes_and_caps_channel_lists() {
        let input = vec![
            "Elraenn",
            "@shroud",
            "https://www.twitch.tv/elraenn/",
            "bad name",
            "#lirik",
        ];
        let out = normalize_twitch_channels(&input);
        assert_eq!(out, vec!["elraenn", "shroud", "lirik"]);
        let many: Vec<String> = (0..20).map(|i| format!("channel{i}")).collect();
        assert_eq!(normalize_twitch_channels(&many).len(), TWITCH_MAX_CHANNELS);
    }

    #[test]
    fn parses_comma_string_and_array_settings() {
        let string = serde_json::json!("@elraenn, twitch.tv/shroud ,#lirik");
        assert_eq!(
            twitch_channels_from_value(Some(&string)),
            vec!["elraenn", "shroud", "lirik"]
        );
        let array = serde_json::json!(["elraenn", "Shroud", "bad name"]);
        assert_eq!(
            twitch_channels_from_value(Some(&array)),
            vec!["elraenn", "shroud"]
        );
        assert_eq!(twitch_channels_from_value(None), Vec::<String>::new());
    }

    #[test]
    fn parses_users_logins_response_with_followers_and_sorts_live_first() {
        let body = serde_json::json!({
            "data": {
                "users": [
                    {
                        "login": "offlinech",
                        "displayName": "OfflineCh",
                        "followers": { "totalCount": 4_812_345 },
                        "stream": null
                    },
                    {
                        "login": "livech",
                        "displayName": "LiveCh",
                        "followers": { "totalCount": 1_250_000 },
                        "stream": {
                            "id": "1",
                            "title": "Ranked grind",
                            "viewersCount": 12450,
                            "createdAt": "2024-05-01T18:30:00Z",
                            "game": { "name": "Valorant" }
                        }
                    }
                ]
            }
        })
        .to_string();
        let requested = vec!["offlinech".to_owned(), "livech".to_owned()];
        let parsed = parse_twitch_gql(&body, &requested);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].login, "livech");
        assert!(parsed[0].is_live);
        assert_eq!(parsed[0].game_name, "Valorant");
        assert_eq!(parsed[0].viewers, 12450);
        assert_eq!(parsed[0].followers, Some(1_250_000));
        assert_eq!(parsed[0].started_at_unix, Some(1_714_588_200));
        assert_eq!(parsed[1].started_at_unix, None);
        assert_eq!(parsed[1].login, "offlinech");
        assert!(!parsed[1].is_live);
        assert_eq!(parsed[1].followers, Some(4_812_345));
    }

    #[test]
    fn a_missing_viewer_count_is_not_read_as_zero() {
        let read = |stream: serde_json::Value| {
            let body = serde_json::json!({
                "data": { "users": [{ "login": "deniz", "stream": stream }] }
            })
            .to_string();
            let parsed = parse_twitch_gql(&body, &["deniz".to_owned()]);
            (parsed[0].viewers, parsed[0].viewers_unknown)
        };
        assert_eq!(read(serde_json::json!({ "viewersCount": 0 })), (0, false));
        assert_eq!(read(serde_json::json!({ "viewersCount": null })), (0, true));
        assert_eq!(read(serde_json::json!({})), (0, true));
        assert_eq!(read(serde_json::Value::Null), (0, false));
    }

    #[test]
    fn null_user_entry_still_reports_offline_channel_with_none_followers() {
        let body = serde_json::json!({
            "data": {
                "users": [
                    null,
                    {
                        "login": "elraenn",
                        "displayName": "Elraenn",
                        "followers": { "totalCount": 4_800_000 },
                        "stream": null
                    }
                ]
            }
        })
        .to_string();
        let requested = vec!["ghost".to_owned(), "elraenn".to_owned()];
        let parsed = parse_twitch_gql(&body, &requested);
        assert_eq!(parsed.len(), 2);
        // Known followers sort ahead of unknown (`None`) among offline channels.
        assert_eq!(parsed[0].login, "elraenn");
        assert!(!parsed[0].is_live);
        assert_eq!(parsed[0].followers, Some(4_800_000));
        assert_eq!(parsed[1].login, "ghost");
        assert!(!parsed[1].is_live);
        assert_eq!(parsed[1].followers, None);
    }

    #[test]
    fn empty_data_object_returns_empty_result() {
        let parsed = parse_twitch_gql(r#"{"data":{}}"#, &["elraenn".to_owned()]);
        assert_eq!(parsed, Vec::<TwitchChannelStatus>::new());
        assert!(is_empty_twitch_gql_users_payload(r#"{"data":{}}"#));
        assert!(!is_empty_twitch_gql_users_payload(
            r#"{"data":{"users":[]}}"#
        ));
        assert!(!is_empty_twitch_gql_users_payload(
            r#"{"errors":[{"message":"bad"}]}"#
        ));
    }

    #[test]
    fn retries_once_when_http_200_returns_empty_data_object() {
        let requested = vec!["elraenn".to_owned()];
        let valid_reply = serde_json::json!({
            "data": {
                "users": [{
                    "login": "elraenn",
                    "displayName": "Elraenn",
                    "followers": { "totalCount": 4_800_000 },
                    "stream": null
                }]
            }
        })
        .to_string();

        // First call returns cold-edge `{"data":{}}`, second call succeeds.
        let mut calls = 0usize;
        let (statuses, retry_after) = fetch_twitch_statuses_with(&requested, || {
            calls += 1;
            if calls == 1 {
                Some((200, r#"{"data":{}}"#.to_owned(), None))
            } else {
                Some((200, valid_reply.clone(), None))
            }
        });
        assert_eq!(calls, 2);
        assert_eq!(retry_after, None);
        let statuses = statuses.expect("second attempt should succeed");
        assert_eq!(statuses.len(), 1);
        assert_eq!(statuses[0].login, "elraenn");
        assert_eq!(statuses[0].followers, Some(4_800_000));

        // Never retries more than once when both responses are empty `{"data":{}}`.
        let mut empty_calls = 0usize;
        let (statuses, _) = fetch_twitch_statuses_with(&requested, || {
            empty_calls += 1;
            Some((200, r#"{"data":{}}"#.to_owned(), None))
        });
        assert_eq!(empty_calls, 2);
        assert!(statuses.is_none());

        // Does not retry on HTTP 429 and preserves Retry-After.
        let mut rate_limit_calls = 0usize;
        let (statuses, retry_after) = fetch_twitch_statuses_with(&requested, || {
            rate_limit_calls += 1;
            Some((429, String::new(), Some(60)))
        });
        assert_eq!(rate_limit_calls, 1);
        assert!(statuses.is_none());
        assert_eq!(retry_after, Some(60));
    }

    #[test]
    fn sorts_live_first_then_viewers_then_followers_then_login() {
        let mut channels = vec![
            TwitchChannelStatus {
                login: "a".into(),
                is_live: true,
                viewers: 10,
                followers: Some(1_000),
                ..Default::default()
            },
            TwitchChannelStatus {
                login: "b".into(),
                is_live: true,
                viewers: 500,
                followers: Some(100),
                ..Default::default()
            },
            TwitchChannelStatus {
                login: "c".into(),
                is_live: false,
                followers: Some(50_000),
                ..Default::default()
            },
            TwitchChannelStatus {
                login: "d".into(),
                is_live: false,
                followers: Some(500_000),
                ..Default::default()
            },
            TwitchChannelStatus {
                login: "e".into(),
                is_live: false,
                followers: None,
                ..Default::default()
            },
            TwitchChannelStatus {
                login: "f".into(),
                is_live: false,
                followers: Some(50_000),
                ..Default::default()
            },
        ];
        sort_twitch_live_first(&mut channels);
        assert_eq!(
            channels
                .iter()
                .map(|c| c.login.as_str())
                .collect::<Vec<_>>(),
            vec!["b", "a", "d", "c", "f", "e"]
        );
    }

    #[test]
    fn formats_viewer_and_follower_counts_compactly() {
        assert_eq!(format_twitch_viewers(987), "987");
        assert_eq!(format_twitch_viewers(12_400), "12.4K");
        assert_eq!(format_twitch_viewers(999_999), "1M");
        assert_eq!(format_twitch_viewers(1_200_000), "1.2M");
        assert_eq!(format_twitch_count(4_800_000), "4.8M");
    }

    #[test]
    fn changing_channel_list_clears_stale_error_and_preserves_new_loading_flag() {
        let cache = Arc::new(Mutex::new(TwitchCache {
            requested_key: "oldchan".to_owned(),
            error: true,
            loading: true,
            generation: 1,
            ..Default::default()
        }));
        let spawned = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = Arc::clone(&spawned);
        refresh_twitch_with_spawner(
            &cache,
            &["elraenn".to_owned()],
            false,
            move |_name, _work| {
                flag.store(true, std::sync::atomic::Ordering::SeqCst);
                Ok(())
            },
        );
        assert!(spawned.load(std::sync::atomic::Ordering::SeqCst));
        let snap = cache.lock().unwrap().clone();
        assert_eq!(snap.requested_key, "elraenn");
        assert!(!snap.error);
        assert!(snap.loading);
        assert!(snap.generation > 1);
    }

    #[test]
    fn builds_single_operation_users_logins_body() {
        let body = build_twitch_gql_body(&["elraenn".to_owned(), "shroud".to_owned()]);
        let parsed: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert!(parsed.is_object());
        assert_eq!(parsed["query"], TWITCH_GQL_QUERY);
        assert_eq!(
            parsed["variables"]["logins"],
            serde_json::json!(["elraenn", "shroud"])
        );
    }

    #[test]
    fn empty_channel_list_makes_no_request() {
        let cache = Arc::new(Mutex::new(TwitchCache::default()));
        let spawned = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = Arc::clone(&spawned);
        refresh_twitch_with_spawner(&cache, &[], true, move |_name, _work| {
            flag.store(true, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        });
        assert!(!spawned.load(std::sync::atomic::Ordering::SeqCst));
        assert_eq!(
            cache.lock().unwrap().channels,
            Vec::<TwitchChannelStatus>::new()
        );
    }

    #[test]
    fn rejects_invalid_response_login_and_falls_back_to_requested() {
        let raw = r#"{"data":{"users":[{"login":"../evil?x=1","displayName":"Bad","followers":{"totalCount":42},"stream":null}]}}"#;
        let parsed = parse_twitch_gql(raw, &["elraenn".to_owned()]);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].login, "elraenn");
        assert_eq!(parsed[0].followers, Some(42));
    }

    #[test]
    fn forced_refresh_runs_immediately_after_a_successful_fetch() {
        let cache = Arc::new(Mutex::new(TwitchCache {
            requested_key: "elraenn".to_owned(),
            last_fetch: Some(Instant::now()),
            retry_at: None,
            ..Default::default()
        }));
        let spawned = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = Arc::clone(&spawned);
        refresh_twitch_with_spawner(
            &cache,
            &["elraenn".to_owned()],
            true,
            move |_name, _work| {
                flag.store(true, std::sync::atomic::Ordering::SeqCst);
                Ok(())
            },
        );
        assert!(spawned.load(std::sync::atomic::Ordering::SeqCst));
    }

    #[test]
    fn follower_counts_are_shared_for_one_poll_interval() {
        let now = Instant::now();
        let channel = TwitchChannelStatus {
            login: "share_test_login".to_owned(),
            display_name: "Share Test".to_owned(),
            followers: Some(42),
            ..TwitchChannelStatus::default()
        };
        publish_twitch_followers_at(std::slice::from_ref(&channel), now);
        assert_eq!(
            cached_twitch_followers("share_test_login", now),
            Some((42, "Share Test".to_owned()))
        );
        // Expired entries are dropped instead of served.
        assert_eq!(
            cached_twitch_followers("share_test_login", now + follower_share_window()),
            None
        );
        assert_eq!(cached_twitch_followers("share_test_login", now), None);
    }
}
