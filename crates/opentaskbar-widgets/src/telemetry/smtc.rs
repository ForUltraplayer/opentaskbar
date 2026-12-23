// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(clippy::map_unwrap_or, clippy::redundant_closure_for_method_calls)]
use std::sync::{Condvar, LazyLock};

use crate::telemetry::*;

pub const PKEY_DEVICE_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
    fmtid: windows::core::GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
    pid: 14,
};

/// Summary of one active or paused SMTC media session (used by the multi-session switcher).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SmtcSessionSummary {
    pub source_app_id: String,
    pub app_name: String,
    pub title: String,
    pub artist: String,
    pub playing: bool,
}

/// Platform-independent mirror of WinRT `GlobalSystemMediaTransportControlsSessionPlaybackStatus`
/// used by the multi-player session ranker and unit tests.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SmtcPlaybackStatus {
    #[default]
    Unknown,
    Closed,
    Opened,
    Changing,
    Stopped,
    Playing,
    Paused,
}

impl SmtcPlaybackStatus {
    pub const fn is_playing(self) -> bool {
        matches!(self, Self::Playing)
    }

    pub const fn is_alive(self) -> bool {
        matches!(self, Self::Playing | Self::Paused | Self::Changing)
    }
}

/// Pure candidate metadata fed to [`select_best_session_index`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionCandidate {
    pub source_app_id: String,
    pub title: String,
    pub artist: String,
    pub status: SmtcPlaybackStatus,
    pub is_windows_current: bool,
}

impl SessionCandidate {
    pub fn has_metadata(&self) -> bool {
        !self.title.trim().is_empty() || !self.artist.trim().is_empty()
    }
}

/// Tracks the last actively playing SMTC source so brief `< 1.5 s` `Changing`/`Paused`
/// track-skip transitions do not flap back to an unrelated paused player.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActiveSessionSticky {
    pub source_app_id: String,
    pub last_playing_at: Instant,
}

/// Hysteresis window guarding an actively playing player during brief track-skip buffering.
pub const SESSION_SWITCH_HYSTERESIS: Duration = Duration::from_millis(1500);

/// Returns `true` for Spotify/player advertisement placeholders (e.g. `"Advertisement"` with
/// empty artist) so lyrics fetches never waste requests or corrupt previous-track caches.
pub fn is_advertisement_track(title: &str, artist: &str) -> bool {
    let t = title.trim().to_lowercase();
    if t.is_empty() {
        return false;
    }
    let a = artist.trim().to_lowercase();
    let empty_or_player_artist =
        a.is_empty() || matches!(a.as_str(), "spotify" | "deezer" | "tidal");
    empty_or_player_artist
        && matches!(
            t.as_str(),
            "advertisement" | "reklam" | "ad" | "spotify" | "spotify free"
        )
}

fn candidate_rank_key(
    cand: &SessionCandidate,
    sticky: Option<&ActiveSessionSticky>,
    now: Instant,
) -> (u8, bool, bool, bool, bool) {
    let has_metadata = cand.has_metadata();
    let is_ad = is_advertisement_track(&cand.title, &cand.artist);
    let is_sticky = sticky.is_some_and(|s| {
        !s.source_app_id.is_empty() && s.source_app_id.eq_ignore_ascii_case(&cand.source_app_id)
    });
    let within_hysteresis = is_sticky
        && sticky.is_some_and(|s| {
            now.saturating_duration_since(s.last_playing_at) < SESSION_SWITCH_HYSTERESIS
        });

    let tier = match cand.status {
        SmtcPlaybackStatus::Playing if has_metadata => 6,
        SmtcPlaybackStatus::Changing | SmtcPlaybackStatus::Paused | SmtcPlaybackStatus::Playing
            if within_hysteresis =>
        {
            5
        }
        SmtcPlaybackStatus::Paused if has_metadata => 4,
        SmtcPlaybackStatus::Changing if has_metadata => 3,
        SmtcPlaybackStatus::Playing => 2,
        _ if has_metadata => 1,
        _ => 0,
    };
    let dedicated = crate::media_ext::is_dedicated_media_player(&cand.source_app_id);
    // Prefer non-ad real tracks over ads within the same tier, then Windows current, sticky, dedicated.
    (tier, !is_ad, cand.is_windows_current, is_sticky, dedicated)
}

/// Pure, deterministic multi-player session selector:
/// 1. Honors an explicit user selection (`selected_source_id`) when that player still has a
///    live or metadata-bearing session, preferring its actively playing tab/instance.
/// 2. Otherwise ranks actively `Playing` sessions with valid metadata cleanly ahead of
///    `Paused`/ghost/empty sessions, preserving the sticky active player during brief
///    (`< 1.5 s`) `Changing`/`Paused` track-skip buffering so the widget never flaps to a
///    stale paused session.
pub fn select_best_session_index(
    candidates: &[SessionCandidate],
    selected_source_id: Option<&str>,
    sticky: Option<&ActiveSessionSticky>,
    now: Instant,
) -> Option<usize> {
    if candidates.is_empty() {
        return None;
    }

    if let Some(selected) = selected_source_id.map(str::trim).filter(|s| !s.is_empty()) {
        let best_selected = candidates
            .iter()
            .enumerate()
            .filter(|(_, c)| {
                c.source_app_id.eq_ignore_ascii_case(selected)
                    && (c.status.is_alive() || c.has_metadata())
            })
            .max_by(|(idx_a, a), (idx_b, b)| {
                candidate_rank_key(a, sticky, now)
                    .cmp(&candidate_rank_key(b, sticky, now))
                    .then_with(|| idx_b.cmp(idx_a))
            })
            .map(|(idx, _)| idx);
        if best_selected.is_some() {
            return best_selected;
        }
    }

    candidates
        .iter()
        .enumerate()
        .filter(|(_, c)| c.status.is_alive() || c.has_metadata() || c.is_windows_current)
        .max_by(|(idx_a, a), (idx_b, b)| {
            candidate_rank_key(a, sticky, now)
                .cmp(&candidate_rank_key(b, sticky, now))
                .then_with(|| idx_b.cmp(idx_a))
        })
        .map(|(idx, _)| idx)
}

/// Explicit timeline availability state distinguishing ready timelines, live streams,
/// pending initial startup, transient WinRT errors, and genuinely duration-less media.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TimelineStatus {
    #[default]
    Unknown,
    Pending,
    TransientError,
    LiveStream,
    Ready,
}

impl TimelineStatus {
    pub const fn is_ready(self) -> bool {
        matches!(self, Self::Ready)
    }

    pub const fn is_live(self) -> bool {
        matches!(self, Self::LiveStream)
    }
}

/// Raw SMTC timeline properties in fractional seconds before classification.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RawTimelineReading {
    pub start_secs: f64,
    pub end_secs: f64,
    pub position_secs: Option<f64>,
    pub max_seek_secs: f64,
    pub last_updated_100ns: Option<i64>,
}

/// Classified timeline snapshot produced from a raw SMTC reading.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ClassifiedTimeline {
    pub status: TimelineStatus,
    pub start_secs: f64,
    pub position_secs: f64,
    pub duration_secs: f64,
    pub last_updated_100ns: Option<i64>,
}

/// Live Windows SMTC (System Media Transport Controls) session snapshot.
#[derive(Clone, Debug, Default)]
#[allow(clippy::struct_excessive_bools)]
pub struct MediaSessionSnapshot {
    pub title: String,
    pub artist: String,
    /// SMTC `SourceAppUserModelId`; used by `media_ext::librewolf_timeline` to gate the UIA scan.
    pub source_app_id: String,
    /// Stable per-session discriminator (derived from the active SMTC session identity) so two
    /// sessions playing identically named tracks do not share timeline or seek-hold state.
    pub session_id: String,
    pub playing: bool,
    pub position_secs: u64,
    pub duration_secs: u64,
    /// Fractional-second playback position preserved from SMTC `TimeSpan` ticks (100ns) / UIA.
    pub position_secs_f64: f64,
    /// Fractional-second track duration preserved from SMTC `TimeSpan` ticks (100ns) / UIA.
    pub duration_secs_f64: f64,
    /// Raw SMTC `StartTime` offset in seconds (non-zero for some streams/players).
    pub start_secs_f64: f64,
    /// Provider-reported playback rate (e.g. 0.5x, 1.0x, 1.5x, 2.0x), or `None` when omitted.
    pub playback_rate: Option<f64>,
    /// Whether the active SMTC session advertises `IsPlaybackPositionEnabled` (seek support).
    pub can_seek: bool,
    /// Explicit timeline readiness/error/live classification.
    pub timeline_status: TimelineStatus,
    /// Raw SMTC `LastUpdatedTime.UniversalTime` (100ns ticks since 1601-01-01 UTC), or `None`
    /// for unstamped providers and UIA live readouts.
    pub timeline_updated_100ns: Option<i64>,
    /// Monotonic instant corresponding to `timeline_updated_100ns`, preserved across repeated
    /// polls of an unchanged SMTC timeline so `MediaTimeline` does not rewind on every refresh.
    pub timeline_updated_at: Option<Instant>,
    /// Decoded, downsampled (<= `widget_icons::ARTWORK_MAX_EDGE`) artwork shared by every
    /// consumer; cloning the snapshot only bumps the `Arc` refcount.
    pub cover_pixels: Option<Arc<(u32, u32, Vec<u8>)>>,
    /// Monotonic revision bumped whenever `cover_pixels` is replaced or cleared, so consumers can
    /// cheaply detect "same artwork" without comparing pixels.
    pub artwork_revision: u64,
    /// Active/paused SMTC sessions reported by Windows for multi-session switching in the flyout.
    pub active_sessions: Vec<SmtcSessionSummary>,
    pub fetched_at: Option<Instant>,
    pub in_flight: bool,
    /// Set when a forced refresh (media key, source switch, or WinRT SMTC event) arrives
    /// while a refresh is already `in_flight`; drained immediately by the persistent worker
    /// upon finishing the current pass so no forced update is lost and no extra thread spawns.
    pub(crate) pending_force: bool,
    /// Consecutive polls that found no SMTC session. Drives the exponential poll backoff
    /// (3 s -> 10 s -> 30 s); reset to 0 by any live session or a forced refresh.
    pub empty_poll_streak: u32,
    pub(crate) artwork: ArtworkState,
    pub(crate) refresh_generation: u64,
    /// Brief optimistic Play/Pause override so a pre-command SMTC poll cannot flicker the
    /// transport icon back before the player publishes its updated state.
    pub optimistic_playing: Option<(bool, Instant)>,
    /// Last time a valid timeline was received for the current track.
    pub(crate) last_valid_timeline_at: Option<Instant>,
    /// First consecutive timeline failure on the current verified track.
    pub(crate) timeline_failure_since: Option<Instant>,
    /// First consecutive failure to query the current media session.
    pub(crate) session_query_failure_since: Option<Instant>,
    /// Bounded retry counter for initially pending/failing timelines on a new track.
    pub(crate) timeline_retry_count: u8,
    /// Guards against spawning duplicate concurrent timeline retry timers for the same track.
    pub(crate) timeline_retry_scheduled: bool,
    /// Set when a preserved `Ready` timeline saw a transient error/stale zero so a bounded
    /// recovery refresh is still scheduled instead of waiting for the 15 s hold to expire.
    pub(crate) timeline_needs_recovery: bool,
    /// Timestamp of the first suspicious mid-track `0.0` reading while playing so a
    /// brief burst of transient `0.0` events is suppressed, while a sustained `0.0`
    /// past `ZERO_CONFIRM_MIN_WINDOW` confirms a genuine seek-to-zero or replay.
    pub(crate) pending_zero_confirm_at: Option<Instant>,
}

pub type SmtcCoverPixels = Arc<(u32, u32, Vec<u8>)>;
pub type SmtcSession = windows::Media::Control::GlobalSystemMediaTransportControlsSession;

pub const ARTWORK_RECHECK_INTERVAL: Duration = Duration::from_secs(30);
pub const ARTWORK_MISSING_RETRY: Duration = Duration::from_millis(500);
const OPTIMISTIC_PLAYING_HOLD: Duration = Duration::from_millis(1200);
const ZERO_CONFIRM_MIN_WINDOW: Duration = Duration::from_millis(600);
/// Bound how long a transient provider failure may reuse the prior track timeline.
pub const TIMELINE_PRESERVE_TTL: Duration = Duration::from_secs(15);
/// Bounded startup retry schedule (ms) when a new track arrives before its SMTC timeline is ready.
pub const TIMELINE_RETRY_DELAYS_MS: [u64; 3] = [300, 700, 1500];
pub const MAX_TIMELINE_RETRIES: u8 = TIMELINE_RETRY_DELAYS_MS.len() as u8;
/// Minimum spacing between event-driven SMTC refreshes to prevent callback storms.
const SMTC_EVENT_COALESCE: Duration = Duration::from_millis(80);
/// Fallback poll cadence when WinRT SMTC event subscriptions are active (non-LibreWolf).
const SMTC_EVENT_FALLBACK_POLL_SECS: u64 = 3;

static FAST_MEDIA_REFRESH_GEN: AtomicU64 = AtomicU64::new(0);
static TIMELINE_RETRY_GEN: AtomicU64 = AtomicU64::new(0);
static SMTC_EVENTS_ACTIVE: AtomicBool = AtomicBool::new(false);

/// Classifies a raw SMTC timeline query result without conflating API failures, initial startup
/// latency, live streams, and genuinely unknown durations.
///
/// Normal media that briefly publishes `position > 0` before `EndTime` arrives stays `Pending`
/// until startup retries are exhausted (or if `can_seek` is advertised), preventing false
/// `LiveStream` classification.
pub fn classify_timeline_reading(
    reading: Result<RawTimelineReading, ()>,
    retry_count: u8,
    can_seek: bool,
) -> ClassifiedTimeline {
    let Ok(raw) = reading else {
        return ClassifiedTimeline {
            status: TimelineStatus::TransientError,
            ..ClassifiedTimeline::default()
        };
    };
    let start = if raw.start_secs.is_finite() && raw.start_secs > 0.0 {
        raw.start_secs
    } else {
        0.0
    };
    let end = if raw.end_secs.is_finite() && raw.end_secs > 0.0 {
        raw.end_secs
    } else {
        0.0
    };
    let position = raw
        .position_secs
        .filter(|position| position.is_finite() && *position >= start);
    let max_seek = if raw.max_seek_secs.is_finite() && raw.max_seek_secs > 0.0 {
        raw.max_seek_secs
    } else {
        0.0
    };
    let duration = (end - start).max(0.0);
    if duration > 0.0 && duration.is_finite() {
        let Some(pos) = position else {
            return ClassifiedTimeline {
                status: TimelineStatus::TransientError,
                start_secs: start,
                duration_secs: duration,
                last_updated_100ns: raw.last_updated_100ns,
                ..ClassifiedTimeline::default()
            };
        };
        let rel_pos = (pos - start).clamp(0.0, duration);
        return ClassifiedTimeline {
            status: TimelineStatus::Ready,
            start_secs: start,
            position_secs: rel_pos,
            duration_secs: duration,
            last_updated_100ns: raw.last_updated_100ns,
        };
    }
    // Positive playback position with no bounded end/seek window is classified as a live stream
    // only after startup retries have had a chance to observe a late-published `EndTime` and
    // only when the session does not advertise seekable playback position.
    if let Some(pos) = position.filter(|pos| *pos > start)
        && max_seek <= start
        && !can_seek
        && retry_count >= MAX_TIMELINE_RETRIES
    {
        return ClassifiedTimeline {
            status: TimelineStatus::LiveStream,
            start_secs: start,
            position_secs: (pos - start).max(0.0),
            duration_secs: 0.0,
            last_updated_100ns: raw.last_updated_100ns,
        };
    }
    let status = if retry_count < MAX_TIMELINE_RETRIES {
        TimelineStatus::Pending
    } else {
        TimelineStatus::Unknown
    };
    ClassifiedTimeline {
        status,
        start_secs: start,
        position_secs: 0.0,
        duration_secs: 0.0,
        last_updated_100ns: raw.last_updated_100ns,
    }
}

/// Converts a WinRT `TimeSpan` (100ns ticks) to non-negative fractional seconds.
pub(crate) fn ticks_100ns_to_secs_f64(ticks: i64) -> f64 {
    if ticks <= 0 {
        0.0
    } else {
        ticks as f64 / 10_000_000.0
    }
}

/// Strict gate for the LibreWolf UIA timeline fallback so `EnumProcesses` + UIA never runs
/// for Spotify, Chrome, Edge, Firefox, or any other media app.
pub(crate) fn is_librewolf_source(source_app_id: &str) -> bool {
    source_app_id.to_ascii_lowercase().contains("librewolf")
}

#[derive(Clone, Debug, Default)]
pub struct ArtworkState {
    pub(crate) session: Option<Arc<SmtcSession>>,
    pub(crate) checked_at: Option<Instant>,
    pub(crate) thumbnail_fingerprint: Option<crate::artwork::ArtworkFingerprint>,
}

pub fn now_filetime_100ns() -> Option<i64> {
    const UNIX_EPOCH_FILETIME_100NS: i64 = 116_444_736_000_000_000;
    let since_unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?;
    let ticks = i64::try_from(since_unix.as_nanos() / 100).ok()?;
    UNIX_EPOCH_FILETIME_100NS.checked_add(ticks)
}

pub fn smtc_updated_instant(
    last_updated_100ns: Option<i64>,
    now_ft_100ns: i64,
    now_mono: Instant,
) -> Option<Instant> {
    // 2000-01-01T00:00:00Z in Windows FILETIME (100ns ticks since 1601-01-01 UTC).
    // Rejects zero/1601/sentinel provider timestamps cleanly regardless of OS uptime.
    const MIN_VALID_FILETIME_100NS: i64 = 125_911_584_000_000_000;
    const SMALL_FUTURE_SKEW_100NS: i64 = 20_000_000; // 2 seconds
    const MAX_VALID_AGE_100NS: i64 = 86_400 * 10_000_000; // 24 hours

    let ticks = last_updated_100ns.filter(|&t| t >= MIN_VALID_FILETIME_100NS)?;
    let age_100ns = now_ft_100ns.checked_sub(ticks)?;
    if age_100ns < 0 {
        // Minor clock skew between WinRT and SystemTime::now() should clamp to now
        // rather than discarding the timestamp and dropping extrapolation back to 0.
        return (age_100ns >= -SMALL_FUTURE_SKEW_100NS).then_some(now_mono);
    }
    if age_100ns > MAX_VALID_AGE_100NS {
        return None;
    }
    let age_nanos = (age_100ns as u64).checked_mul(100)?;
    now_mono.checked_sub(Duration::from_nanos(age_nanos))
}

impl MediaSessionSnapshot {
    /// Effective playback rate for timeline extrapolation: `0.0` while paused, otherwise the
    /// clamped provider-reported playback rate (defaulting to `1.0` when omitted).
    pub fn effective_playback_rate(&self) -> f64 {
        if !self.playing {
            0.0
        } else {
            crate::media_ext::apply_rate(self.playback_rate.unwrap_or(1.0))
        }
    }

    /// Stable track + source + session identity so identically titled media from different
    /// apps or sessions never share timeline anchors or seek-hold windows.
    pub fn session_identity(&self) -> String {
        format!(
            "{}\u{1f}{}\u{1f}{}\u{1f}{}",
            self.source_app_id, self.session_id, self.title, self.artist
        )
    }

    /// Fractional playback position, falling back to the integer field for tests/callers
    /// that only populate `position_secs`.
    pub fn effective_position_secs_f64(&self) -> f64 {
        if self.timeline_status.is_ready() && self.position_secs_f64.is_finite() {
            return self.position_secs_f64.max(0.0);
        }
        if self.position_secs_f64.is_finite() && self.position_secs_f64 > 0.0 {
            self.position_secs_f64
        } else {
            self.position_secs as f64
        }
    }

    /// Fractional track duration, falling back to the integer field for tests/callers
    /// that only populate `duration_secs`.
    pub fn effective_duration_secs_f64(&self) -> f64 {
        if self.duration_secs_f64.is_finite() && self.duration_secs_f64 > 0.0 {
            self.duration_secs_f64
        } else {
            self.duration_secs as f64
        }
    }

    /// Best estimate of the current playback position at `now`, extrapolating from
    /// `timeline_updated_at` (or `fetched_at`) while playing. Needed so providers that
    /// keep raw `Position == 0.0` and rely on `LastUpdatedTime` are still recognized as
    /// mid-track when a transient `0.0` arrives.
    pub fn estimated_position_at(&self, now: Instant) -> f64 {
        let reported = self.effective_position_secs_f64();
        let duration = self.effective_duration_secs_f64();
        if !self.playing || duration <= 0.0 {
            return reported;
        }
        let Some(anchor_at) = self.timeline_updated_at.or(self.fetched_at) else {
            return reported;
        };
        let elapsed = now.saturating_duration_since(anchor_at).as_secs_f64();
        let rate = self.effective_playback_rate();
        (reported + elapsed * rate).clamp(0.0, duration)
    }

    pub(crate) fn apply_artwork(&mut self, cover: Option<SmtcCoverPixels>, state: ArtworkState) {
        let same_pixels = match (&self.cover_pixels, &cover) {
            (None, None) => true,
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            _ => false,
        };
        if !same_pixels {
            self.cover_pixels = cover;
            self.artwork_revision = self.artwork_revision.saturating_add(1);
        }
        self.artwork = state;
    }

    pub(crate) fn publish(&mut self, next: Self) {
        self.publish_at(next, Instant::now());
    }

    /// Deterministic timestamped variant of [`Self::publish`] for unit tests.
    pub fn publish_at(&mut self, mut next: Self, now: Instant) {
        // Normalize integer/fractional mirrors for callers/tests that set only one pair.
        if next.duration_secs_f64 <= 0.0 && next.duration_secs > 0 {
            next.duration_secs_f64 = next.duration_secs as f64;
        }
        let valid_zero_position = next.timeline_status.is_ready()
            && next.position_secs_f64.is_finite()
            && next.position_secs_f64 == 0.0;
        if valid_zero_position {
            next.position_secs = 0;
        } else if next.position_secs_f64 <= 0.0 && next.position_secs > 0 {
            next.position_secs_f64 = next.position_secs as f64;
        }
        if next.duration_secs == 0 && next.duration_secs_f64 > 0.0 {
            next.duration_secs = next.duration_secs_f64.round().max(0.0) as u64;
        }
        if next.position_secs == 0 && next.position_secs_f64 > 0.0 {
            next.position_secs = next.position_secs_f64.floor().max(0.0) as u64;
        }
        if next.timeline_status == TimelineStatus::Unknown && next.duration_secs_f64 > 0.0 {
            next.timeline_status = TimelineStatus::Ready;
        }

        // An empty title means this poll found no SMTC session: grow the empty-session
        // backoff. Any live session resets it so playback is picked up at the fast cadence.
        let had_session = !next.title.is_empty();
        let same_session = self.session_id.is_empty()
            || next.session_id.is_empty()
            || self.session_id == next.session_id;
        let same_track = had_session
            && self.title == next.title
            && self.artist == next.artist
            && self.source_app_id == next.source_app_id
            && same_session;

        self.session_query_failure_since = None;

        // Track-change race guard: Spotify, YouTube Music, and Deezer often publish new
        // `MediaProperties` (title/artist) before updating `TimelineProperties`. When the same
        // player switches tracks while reporting the exact previous `LastUpdatedTime`:
        // - If duration and position also still match Track A, mark Track B `Pending` so Track A's
        //   timeline never flashes onto Track B and bounded retries grab Track B's real timeline.
        // - If duration already updated for Track B (provider forgot to bump `LastUpdatedTime`),
        //   anchor Track B at `now` instead of extrapolating from Track A's stale timestamp.
        let same_player_track_switch = !same_track
            && had_session
            && !self.title.is_empty()
            && !self.source_app_id.is_empty()
            && self.source_app_id.eq_ignore_ascii_case(&next.source_app_id);
        let carried_stale_stamp = same_player_track_switch
            && next.timeline_updated_100ns.is_some()
            && next.timeline_updated_100ns == self.timeline_updated_100ns;
        if carried_stale_stamp {
            let identical_bounds =
                (next.duration_secs_f64 - self.effective_duration_secs_f64()).abs() < 1e-6
                    && (next.position_secs_f64 - self.effective_position_secs_f64()).abs() < 1e-6
                    && self.effective_duration_secs_f64() > 0.0;
            if identical_bounds {
                next.timeline_status = TimelineStatus::Pending;
                next.position_secs = 0;
                next.duration_secs = 0;
                next.position_secs_f64 = 0.0;
                next.duration_secs_f64 = 0.0;
                next.timeline_updated_at = None;
            } else {
                next.timeline_updated_at = Some(now);
            }
        }

        // Missing bounds do not prove that a previously finite track became live.
        if same_track
            && self.last_valid_timeline_at.is_some()
            && next.timeline_status == TimelineStatus::LiveStream
        {
            next.timeline_status = TimelineStatus::TransientError;
        }

        // An unchanged `0.0 -> 0.0` sample with the same timestamp (including unstamped `None`
        // browser sessions such as YouTube Music / Deezer / SoundCloud) is simply a repeated poll
        // of a frozen-zero provider, NOT a mid-track rewind to zero.
        let unchanged_zero_sample = same_track
            && self.effective_position_secs_f64() == 0.0
            && next.position_secs_f64 == 0.0
            && self.timeline_updated_100ns == next.timeline_updated_100ns;

        // A provider timestamp that did not advance cannot validate a rewind to zero.
        let current_pos = self.estimated_position_at(now);
        let is_zero_rewind = same_track
            && !unchanged_zero_sample
            && next.timeline_status == TimelineStatus::Ready
            && self.timeline_status == TimelineStatus::Ready
            && (next.duration_secs_f64 - self.effective_duration_secs_f64()).abs() < 1e-6
            && next.position_secs_f64 == 0.0
            && current_pos > 0.0;
        let stale_zero_position = is_zero_rewind
            && next
                .timeline_updated_100ns
                .zip(self.timeline_updated_100ns)
                .is_some_and(|(next, previous)| next <= previous);
        // When a playing track suddenly reports 0.0 mid-track without an older timestamp
        // (unstamped provider or newer-timestamp glitch), require 0.0 to persist across
        // ZERO_CONFIRM_MIN_WINDOW before rewinding so bursty transient glitches never flash
        // the bar to 0 while genuine seeks-to-zero and replays are still accepted cleanly.
        let unconfirmed_midtrack_zero = is_zero_rewind
            && !stale_zero_position
            && self.playing
            && current_pos > 2.0
            && self
                .pending_zero_confirm_at
                .is_none_or(|first| now.saturating_duration_since(first) < ZERO_CONFIRM_MIN_WINDOW);

        let transient_unknown =
            next.timeline_status == TimelineStatus::Unknown && next.duration_secs_f64 <= 0.0;
        let transient_failure = matches!(
            next.timeline_status,
            TimelineStatus::TransientError | TimelineStatus::Pending
        ) || transient_unknown;
        let preserve_transient_error = if same_track && transient_failure {
            let since = *self.timeline_failure_since.get_or_insert(now);
            now.saturating_duration_since(since) <= TIMELINE_PRESERVE_TTL
        } else {
            self.timeline_failure_since = None;
            false
        };
        // Stale or unconfirmed mid-track 0.0 readings are rejected regardless of poll gap
        // so long quiet intervals on event-driven providers cannot bypass zero protection.
        let preserve_rejected_zero = stale_zero_position || unconfirmed_midtrack_zero;
        let preserve_previous_timeline = same_track
            && (preserve_transient_error || preserve_rejected_zero)
            && self.timeline_status == TimelineStatus::Ready
            && self.effective_duration_secs_f64() > 0.0;

        let same_timeline = same_track
            && (preserve_previous_timeline
                || ((self.effective_position_secs_f64() - next.position_secs_f64).abs() < 1e-6
                    && (self.effective_duration_secs_f64() - next.duration_secs_f64).abs() < 1e-6
                    && self.timeline_updated_100ns == next.timeline_updated_100ns
                    && self.timeline_status == next.timeline_status));

        self.apply_artwork(next.cover_pixels, next.artwork);
        self.title = next.title;
        self.artist = next.artist;
        self.source_app_id = next.source_app_id;
        self.session_id = next.session_id;
        if let Some((expected, at)) = self.optimistic_playing {
            if !same_track
                || !had_session
                || next.playing == expected
                || now.saturating_duration_since(at) >= OPTIMISTIC_PLAYING_HOLD
            {
                self.optimistic_playing = None;
                self.playing = next.playing;
            } else {
                self.playing = expected;
            }
        } else {
            self.playing = next.playing;
        }
        self.playback_rate = next.playback_rate;
        self.active_sessions = next.active_sessions;

        if !same_track {
            TIMELINE_RETRY_GEN.fetch_add(1, Ordering::AcqRel);
            self.last_valid_timeline_at = None;
            self.timeline_failure_since = None;
            self.timeline_retry_count = 0;
            self.timeline_retry_scheduled = false;
            self.timeline_needs_recovery = false;
            self.pending_zero_confirm_at = None;
        }

        if preserve_previous_timeline {
            // Timeline validity and current transport capability are independent signals.
            self.can_seek = next.can_seek;
            self.timeline_needs_recovery = true;
            if unconfirmed_midtrack_zero {
                self.pending_zero_confirm_at.get_or_insert(now);
            }
        } else {
            self.position_secs = next.position_secs;
            self.duration_secs = next.duration_secs;
            self.position_secs_f64 = next.position_secs_f64;
            self.duration_secs_f64 = next.duration_secs_f64;
            self.start_secs_f64 = next.start_secs_f64;
            self.can_seek = next.can_seek;
            self.pending_zero_confirm_at = None;
            self.timeline_status = if !had_session
                || (next.timeline_status == TimelineStatus::Pending
                    && self.last_valid_timeline_at.is_none()
                    && self.timeline_retry_count >= MAX_TIMELINE_RETRIES)
            {
                TimelineStatus::Unknown
            } else {
                next.timeline_status
            };
            if self.timeline_status == TimelineStatus::Ready && self.duration_secs_f64 > 0.0 {
                TIMELINE_RETRY_GEN.fetch_add(1, Ordering::AcqRel);
                self.last_valid_timeline_at = Some(now);
                self.timeline_retry_count = 0;
                self.timeline_retry_scheduled = false;
                self.timeline_needs_recovery = false;
            } else if !had_session || self.timeline_status == TimelineStatus::LiveStream {
                TIMELINE_RETRY_GEN.fetch_add(1, Ordering::AcqRel);
                self.last_valid_timeline_at = None;
                self.timeline_retry_count = 0;
                self.timeline_retry_scheduled = false;
                self.timeline_needs_recovery = false;
            }
            if !same_timeline {
                self.timeline_updated_100ns = next.timeline_updated_100ns;
                let resolved_updated_at = next.timeline_updated_at.or_else(|| {
                    now_filetime_100ns()
                        .and_then(|ft| smtc_updated_instant(next.timeline_updated_100ns, ft, now))
                });
                // Guard against stale provider timestamps that already overshoot the entire
                // track duration upon arrival (common on Chromium/Deezer/Spotify resume or skip).
                let rate = self.effective_playback_rate();
                self.timeline_updated_at = resolved_updated_at.filter(|&at| {
                    if self.duration_secs_f64 <= 0.0 || rate <= 0.0 {
                        return true;
                    }
                    let age_advance = now.saturating_duration_since(at).as_secs_f64() * rate;
                    self.position_secs_f64 + age_advance <= self.duration_secs_f64 + 2.0
                });
            }
        }

        self.fetched_at = Some(now);
        self.empty_poll_streak = if had_session {
            0
        } else {
            self.empty_poll_streak.saturating_add(1)
        };
    }

    /// Keep a known session briefly when a provider query fails, not when the
    /// manager successfully reports that no session exists.
    fn session_query_failed_at(&mut self, now: Instant) {
        let since = *self.session_query_failure_since.get_or_insert(now);
        if !self.title.is_empty() && now.saturating_duration_since(since) <= TIMELINE_PRESERVE_TTL {
            self.can_seek = false;
            self.fetched_at = Some(now);
        } else {
            self.publish_at(Self::default(), now);
        }
    }

    /// Returns the next bounded retry delay when a live session's timeline is still pending,
    /// transiently unavailable, or preserving a prior `Ready` timeline after a transient error,
    /// advancing the retry counter atomically.
    pub fn claim_timeline_retry_delay(&mut self) -> Option<Duration> {
        let needs_retry = self.timeline_needs_recovery
            || matches!(
                self.timeline_status,
                TimelineStatus::Pending | TimelineStatus::TransientError
            );
        if self.title.is_empty() || self.timeline_retry_scheduled || !needs_retry {
            return None;
        }
        let idx = usize::from(self.timeline_retry_count);
        let delay_ms = *TIMELINE_RETRY_DELAYS_MS.get(idx)?;
        self.timeline_retry_count = self.timeline_retry_count.saturating_add(1);
        self.timeline_retry_scheduled = true;
        Some(Duration::from_millis(delay_ms))
    }
}

pub fn clear_media_session(cache: &Mutex<MediaSessionSnapshot>) {
    let was_empty = {
        let mut snapshot = cache.lock().unwrap_or_else(|e| e.into_inner());
        if !snapshot.in_flight && snapshot.fetched_at.is_none() && snapshot.cover_pixels.is_none() {
            true
        } else {
            crate::artwork::clear_artwork_cache();
            clear_source_covers();
            if let Ok(mut sticky) = ACTIVE_SESSION_STICKY.lock() {
                *sticky = None;
            }
            TIMELINE_RETRY_GEN.fetch_add(1, Ordering::AcqRel);
            FAST_MEDIA_REFRESH_GEN.fetch_add(1, Ordering::AcqRel);
            let empty = MediaSessionSnapshot {
                artwork_revision: snapshot
                    .artwork_revision
                    .saturating_add(u64::from(snapshot.cover_pixels.is_some())),
                refresh_generation: snapshot.refresh_generation.wrapping_add(1),
                in_flight: snapshot.in_flight,
                ..MediaSessionSnapshot::default()
            };
            let previous = std::mem::replace(&mut *snapshot, empty);
            drop(snapshot);
            drop(previous);
            false
        }
    };
    let _ = was_empty;
    unsubscribe_smtc_events();
}

/// Result of attempting to claim the in-flight slot for an SMTC refresh.
#[derive(Debug)]
pub(crate) enum RefreshClaim {
    /// Caller owns the in-flight slot and must run a refresh with this prior snapshot.
    Started(Box<MediaSessionSnapshot>),
    /// A refresh is already in flight; a forced refresh was coalesced into `pending_force`.
    Coalesced,
    /// Refresh was throttled or a non-forced refresh arrived while already in flight.
    Skipped,
}

impl MediaSessionSnapshot {
    /// Atomically evaluates throttle / in-flight state for a refresh request.
    ///
    /// Forced refreshes arriving while `in_flight` are coalesced into `pending_force`
    /// instead of being dropped or spawning another thread.
    pub(crate) fn claim_refresh_at(
        &mut self,
        force: bool,
        now: Instant,
        events_active: bool,
    ) -> RefreshClaim {
        let has_session = !self.title.is_empty();
        let interval = effective_smtc_poll_interval_with_events(
            has_session,
            self.empty_poll_streak,
            events_active,
            is_librewolf_source(&self.source_app_id),
        );
        if self.in_flight {
            if force {
                self.pending_force = true;
                self.empty_poll_streak = 0;
                return RefreshClaim::Coalesced;
            }
            return RefreshClaim::Skipped;
        }
        if !force
            && self
                .fetched_at
                .is_some_and(|t| now.saturating_duration_since(t) < interval)
        {
            return RefreshClaim::Skipped;
        }
        let previous = self.clone();
        if force {
            // A user-visible action (media key, controls, explicit refresh) must observe
            // playback immediately; also reset the empty-session backoff.
            self.empty_poll_streak = 0;
        }
        self.pending_force = false;
        self.in_flight = true;
        RefreshClaim::Started(Box::new(previous))
    }
}

/// RAII reset of `in_flight`: runs on thread-spawn failure (closure dropped), early return and
/// panic unwinding, so the media refresh can never stay wedged.
pub struct MediaInFlightGuard(pub Arc<Mutex<MediaSessionSnapshot>>);

impl Drop for MediaInFlightGuard {
    fn drop(&mut self) {
        let mut guard = self.0.lock().unwrap_or_else(|e| e.into_inner());
        guard.in_flight = false;
    }
}

/// Internal worker guard that atomically drains `pending_force` or clears `in_flight`
/// under a single lock acquisition, while still guaranteeing cleanup on drop/unwind.
struct WorkerInFlightGuard {
    cache: Arc<Mutex<MediaSessionSnapshot>>,
    armed: bool,
}

impl WorkerInFlightGuard {
    fn new(cache: Arc<Mutex<MediaSessionSnapshot>>) -> Self {
        Self { cache, armed: true }
    }

    fn finish_or_take_pending(&mut self) -> Option<MediaSessionSnapshot> {
        let mut snapshot = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        if std::mem::take(&mut snapshot.pending_force) {
            snapshot.empty_poll_streak = 0;
            Some(snapshot.clone())
        } else {
            snapshot.in_flight = false;
            drop(snapshot);
            self.armed = false;
            None
        }
    }
}

impl Drop for WorkerInFlightGuard {
    fn drop(&mut self) {
        if self.armed {
            let mut snapshot = self.cache.lock().unwrap_or_else(|e| e.into_inner());
            snapshot.in_flight = false;
            snapshot.pending_force = false;
        }
    }
}

/// Minimum seconds between background SMTC polls when idle (no active session). Grown
/// exponentially while consecutive polls find no session so an idle desktop stops paying the
/// WinRT session-manager cost. Any live session — or a forced refresh — resets the streak.
pub(crate) fn smtc_poll_interval_secs(empty_poll_streak: u32) -> u64 {
    match empty_poll_streak {
        0 => 3,
        1 => 10,
        _ => 30,
    }
}

/// Effective SMTC poll cadence: 1 s while a live session is active without event push (or for
/// LibreWolf UIA fallback), 3 s low-cost safety fallback while WinRT SMTC event subscriptions
/// are active, and exponential backoff (`3 s -> 10 s -> 30 s`) when idle.
#[cfg(test)]
pub(crate) fn effective_smtc_poll_interval(has_session: bool, empty_poll_streak: u32) -> Duration {
    effective_smtc_poll_interval_with_events(has_session, empty_poll_streak, false, false)
}

pub(crate) fn effective_smtc_poll_interval_with_events(
    has_session: bool,
    empty_poll_streak: u32,
    events_active: bool,
    is_librewolf: bool,
) -> Duration {
    if has_session && empty_poll_streak == 0 {
        if events_active && !is_librewolf {
            Duration::from_secs(SMTC_EVENT_FALLBACK_POLL_SECS)
        } else {
            Duration::from_secs(1)
        }
    } else {
        Duration::from_secs(smtc_poll_interval_secs(empty_poll_streak))
    }
}

/// Detached WinRT session event handles released strictly outside `SMTC_EVENT_BRIDGE`.
struct DetachedSessionSubscriptions {
    session: SmtcSession,
    timeline_token: Option<i64>,
    playback_token: Option<i64>,
    media_props_token: Option<i64>,
}

impl DetachedSessionSubscriptions {
    fn unsubscribe(self) {
        if let Some(token) = self.timeline_token {
            let _ = self.session.RemoveTimelinePropertiesChanged(token);
        }
        if let Some(token) = self.playback_token {
            let _ = self.session.RemovePlaybackInfoChanged(token);
        }
        if let Some(token) = self.media_props_token {
            let _ = self.session.RemoveMediaPropertiesChanged(token);
        }
    }
}

/// Detached WinRT manager event handles released strictly outside `SMTC_EVENT_BRIDGE`.
struct DetachedManagerSubscriptions {
    manager: windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager,
    current_token: Option<i64>,
    sessions_token: Option<i64>,
}

impl DetachedManagerSubscriptions {
    fn unsubscribe(self) {
        if let Some(token) = self.current_token {
            let _ = self.manager.RemoveCurrentSessionChanged(token);
        }
        if let Some(token) = self.sessions_token {
            let _ = self.manager.RemoveSessionsChanged(token);
        }
    }
}

/// Counts live/selectable SMTC candidates sharing `aumid` (case-insensitively).
pub(crate) fn count_live_sessions_for_aumid(candidates: &[SessionCandidate], aumid: &str) -> usize {
    if aumid.is_empty() {
        return 0;
    }
    candidates
        .iter()
        .filter(|c| {
            (c.status.is_alive() || c.has_metadata() || c.is_windows_current)
                && c.source_app_id.eq_ignore_ascii_case(aumid)
        })
        .count()
}

/// Pure policy deciding whether WinRT session event handlers must be torn down and
/// re-registered.
///
/// Preserves existing subscriptions when `generation_matches` and `has_all_tokens` hold and
/// either the COM proxy pointer matches directly OR a non-empty `source_app_id` matches
/// case-insensitively AND is unique among the currently collected live sessions (breaking
/// WinRT proxy-pointer resubscription churn while still tracking multi-tab browser switches).
pub(crate) fn should_resubscribe_session(
    generation_matches: bool,
    has_all_tokens: bool,
    com_proxy_matches: bool,
    subscribed_source_app_id: Option<&str>,
    active_source_app_id: Option<&str>,
    matching_live_session_count: usize,
) -> bool {
    let Some(active_aumid) = active_source_app_id else {
        return subscribed_source_app_id.is_some();
    };
    let Some(subscribed_aumid) = subscribed_source_app_id else {
        return true;
    };
    if !generation_matches || !has_all_tokens {
        return true;
    }
    if com_proxy_matches {
        return false;
    }
    let same_non_empty_aumid = !subscribed_aumid.is_empty()
        && !active_aumid.is_empty()
        && subscribed_aumid.eq_ignore_ascii_case(active_aumid);
    !(same_non_empty_aumid && matching_live_session_count == 1)
}

/// Manages WinRT SMTC event subscriptions and unsubscribes cleanly on session change or widget
/// disable. Event handlers never perform blocking COM calls; they coalesce bursts and trigger
/// the existing non-blocking `refresh_media_session` worker.
#[derive(Default)]
struct SmtcEventBridge {
    manager: Option<windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager>,
    manager_current_token: Option<i64>,
    manager_sessions_token: Option<i64>,
    session: Option<SmtcSession>,
    session_source_app_id: Option<String>,
    timeline_token: Option<i64>,
    playback_token: Option<i64>,
    media_props_token: Option<i64>,
    last_trigger: Arc<Mutex<Option<Instant>>>,
    generation: u64,
    bridge_epoch: u64,
}

impl SmtcEventBridge {
    fn detach_session(&mut self) -> Option<DetachedSessionSubscriptions> {
        self.session_source_app_id = None;
        let timeline_token = self.timeline_token.take();
        let playback_token = self.playback_token.take();
        let media_props_token = self.media_props_token.take();
        self.session
            .take()
            .map(|session| DetachedSessionSubscriptions {
                session,
                timeline_token,
                playback_token,
                media_props_token,
            })
    }

    fn detach_manager(&mut self) -> Option<DetachedManagerSubscriptions> {
        let current_token = self.manager_current_token.take();
        let sessions_token = self.manager_sessions_token.take();
        self.manager
            .take()
            .map(|manager| DetachedManagerSubscriptions {
                manager,
                current_token,
                sessions_token,
            })
    }

    fn has_all_session_tokens(&self) -> bool {
        self.timeline_token.is_some()
            && self.playback_token.is_some()
            && self.media_props_token.is_some()
    }

    fn is_subscribed(&self) -> bool {
        self.manager.is_some()
            && self.manager_current_token.is_some()
            && (self.session.is_none() || self.has_all_session_tokens())
    }
}

static SMTC_EVENT_BRIDGE: LazyLock<Mutex<SmtcEventBridge>> =
    LazyLock::new(|| Mutex::new(SmtcEventBridge::default()));

/// Coalesced event-trigger policy used by WinRT SMTC callbacks and unit tests.
pub(crate) fn should_dispatch_smtc_event(
    last_trigger: &Mutex<Option<Instant>>,
    now: Instant,
    min_spacing: Duration,
) -> bool {
    let mut guard = last_trigger.lock().unwrap_or_else(|e| e.into_inner());
    if guard.is_some_and(|prev| now.saturating_duration_since(prev) < min_spacing) {
        return false;
    }
    *guard = Some(now);
    true
}

/// Detaches and removes all WinRT SMTC event subscriptions outside `SMTC_EVENT_BRIDGE`
/// without requesting a cached-manager reset (used during internal WinRT/RPC recovery).
fn clear_smtc_event_subscriptions_only() {
    let (detached_session, detached_manager) = {
        let mut bridge = SMTC_EVENT_BRIDGE.lock().unwrap_or_else(|e| e.into_inner());
        bridge.generation = bridge.generation.wrapping_add(1);
        bridge.bridge_epoch = bridge.bridge_epoch.wrapping_add(1);
        let session = bridge.detach_session();
        let manager = bridge.detach_manager();
        drop(bridge);
        SMTC_EVENTS_ACTIVE.store(false, Ordering::Release);
        (session, manager)
    };
    if let Some(session) = detached_session {
        session.unsubscribe();
    }
    if let Some(manager) = detached_manager {
        manager.unsubscribe();
    }
}

/// Removes all active WinRT SMTC event subscriptions, drops COM references outside the
/// bridge lock, and marks the persistent worker's cached session manager for reset.
pub fn unsubscribe_smtc_events() {
    clear_smtc_event_subscriptions_only();
    request_smtc_worker_manager_reset();
}

/// Returns whether WinRT SMTC event subscriptions are currently active.
pub fn smtc_events_active() -> bool {
    SMTC_EVENTS_ACTIVE.load(Ordering::Acquire)
}

fn trigger_smtc_event_refresh(
    cache: &Arc<Mutex<MediaSessionSnapshot>>,
    last_trigger: &Arc<Mutex<Option<Instant>>>,
    expected_refresh_gen: u64,
) {
    if !should_dispatch_smtc_event(last_trigger, Instant::now(), SMTC_EVENT_COALESCE) {
        return;
    }
    let still_current = cache
        .lock()
        .is_ok_and(|snap| snap.refresh_generation == expected_refresh_gen);
    if !still_current {
        return;
    }
    refresh_media_session(cache, true);
}

fn sync_smtc_event_subscriptions(
    manager: &windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager,
    session: Option<&SmtcSession>,
    session_source_app_id: Option<&str>,
    matching_live_session_count: usize,
    cache: &Arc<Mutex<MediaSessionSnapshot>>,
    refresh_generation: u64,
) {
    use windows::Foundation::TypedEventHandler;
    use windows::Media::Control::{
        CurrentSessionChangedEventArgs, GlobalSystemMediaTransportControlsSession,
        GlobalSystemMediaTransportControlsSessionManager, MediaPropertiesChangedEventArgs,
        PlaybackInfoChangedEventArgs, SessionsChangedEventArgs, TimelinePropertiesChangedEventArgs,
    };

    // Reject late subscription attempts from an in-flight worker that started before
    // `clear_media_session` bumped `refresh_generation`, preventing leaked WinRT handlers.
    let cache_still_current = cache
        .lock()
        .is_ok_and(|snap| snap.refresh_generation == refresh_generation);
    if !cache_still_current {
        return;
    }

    let (
        manager_changed,
        session_changed,
        expected_epoch,
        last_trigger,
        detached_session,
        detached_manager,
    ) = {
        let mut bridge = SMTC_EVENT_BRIDGE.lock().unwrap_or_else(|e| e.into_inner());
        let generation_matches = bridge.generation == refresh_generation;
        let manager_changed = !generation_matches
            || bridge.manager.as_ref() != Some(manager)
            || bridge.manager_current_token.is_none();
        let active_aumid = session.map(|_| session_source_app_id.unwrap_or(""));
        let subscribed_aumid = bridge
            .session
            .as_ref()
            .map(|_| bridge.session_source_app_id.as_deref().unwrap_or(""));
        let session_changed = manager_changed
            || should_resubscribe_session(
                generation_matches,
                bridge.has_all_session_tokens(),
                bridge.session.as_ref() == session,
                subscribed_aumid,
                active_aumid,
                matching_live_session_count,
            );
        if !manager_changed && !session_changed {
            SMTC_EVENTS_ACTIVE.store(bridge.is_subscribed(), Ordering::Release);
            return;
        }
        bridge.bridge_epoch = bridge.bridge_epoch.wrapping_add(1);
        let expected_epoch = bridge.bridge_epoch;
        let detached_session = bridge.detach_session();
        let detached_manager = if manager_changed {
            bridge.generation = refresh_generation;
            bridge.detach_manager()
        } else {
            None
        };
        let last_trigger = Arc::clone(&bridge.last_trigger);
        let is_subscribed = bridge.is_subscribed();
        drop(bridge);
        SMTC_EVENTS_ACTIVE.store(is_subscribed, Ordering::Release);
        (
            manager_changed,
            session_changed,
            expected_epoch,
            last_trigger,
            detached_session,
            detached_manager,
        )
    };

    // Release old WinRT event tokens strictly outside `SMTC_EVENT_BRIDGE`.
    if let Some(old_session) = detached_session {
        old_session.unsubscribe();
    }
    if let Some(old_manager) = detached_manager {
        old_manager.unsubscribe();
    }

    // Re-check snapshot generation before registering fresh WinRT callbacks.
    if !cache
        .lock()
        .is_ok_and(|snap| snap.refresh_generation == refresh_generation)
    {
        return;
    }

    // Register new WinRT handlers strictly outside `SMTC_EVENT_BRIDGE`.
    let new_manager = if manager_changed {
        let cache_current = Arc::clone(cache);
        let lt_current = Arc::clone(&last_trigger);
        let current_handler = TypedEventHandler::<
            GlobalSystemMediaTransportControlsSessionManager,
            CurrentSessionChangedEventArgs,
        >::new(move |_, _| {
            trigger_smtc_event_refresh(&cache_current, &lt_current, refresh_generation);
            Ok(())
        });
        let current_token = manager.CurrentSessionChanged(&current_handler).ok();

        let cache_sessions = Arc::clone(cache);
        let lt_sessions = Arc::clone(&last_trigger);
        let sessions_handler = TypedEventHandler::<
            GlobalSystemMediaTransportControlsSessionManager,
            SessionsChangedEventArgs,
        >::new(move |_, _| {
            trigger_smtc_event_refresh(&cache_sessions, &lt_sessions, refresh_generation);
            Ok(())
        });
        let sessions_token = manager.SessionsChanged(&sessions_handler).ok();

        Some(DetachedManagerSubscriptions {
            manager: manager.clone(),
            current_token,
            sessions_token,
        })
    } else {
        None
    };

    let new_session = if session_changed {
        session.map(|active| {
            let cache_tl = Arc::clone(cache);
            let lt_tl = Arc::clone(&last_trigger);
            let tl_handler = TypedEventHandler::<
                GlobalSystemMediaTransportControlsSession,
                TimelinePropertiesChangedEventArgs,
            >::new(move |_, _| {
                trigger_smtc_event_refresh(&cache_tl, &lt_tl, refresh_generation);
                Ok(())
            });
            let timeline_token = active.TimelinePropertiesChanged(&tl_handler).ok();

            let cache_pb = Arc::clone(cache);
            let lt_pb = Arc::clone(&last_trigger);
            let pb_handler = TypedEventHandler::<
                GlobalSystemMediaTransportControlsSession,
                PlaybackInfoChangedEventArgs,
            >::new(move |_, _| {
                trigger_smtc_event_refresh(&cache_pb, &lt_pb, refresh_generation);
                Ok(())
            });
            let playback_token = active.PlaybackInfoChanged(&pb_handler).ok();

            let cache_mp = Arc::clone(cache);
            let lt_mp = Arc::clone(&last_trigger);
            let mp_handler = TypedEventHandler::<
                GlobalSystemMediaTransportControlsSession,
                MediaPropertiesChangedEventArgs,
            >::new(move |_, _| {
                trigger_smtc_event_refresh(&cache_mp, &lt_mp, refresh_generation);
                Ok(())
            });
            let media_props_token = active.MediaPropertiesChanged(&mp_handler).ok();

            DetachedSessionSubscriptions {
                session: active.clone(),
                timeline_token,
                playback_token,
                media_props_token,
            }
        })
    } else {
        None
    };

    let cache_still_current = cache
        .lock()
        .is_ok_and(|snap| snap.refresh_generation == refresh_generation);

    // Commit new handles only if neither the snapshot generation nor the bridge epoch
    // advanced while COM registrations were running; otherwise unsubscribe outside the lock.
    let (stale_session, stale_manager) = {
        let mut bridge = SMTC_EVENT_BRIDGE.lock().unwrap_or_else(|e| e.into_inner());
        let still_current = cache_still_current
            && bridge.bridge_epoch == expected_epoch
            && bridge.generation == refresh_generation;
        let stale = if still_current {
            if let Some(mgr) = new_manager {
                bridge.manager = Some(mgr.manager);
                bridge.manager_current_token = mgr.current_token;
                bridge.manager_sessions_token = mgr.sessions_token;
            }
            if let Some(sess) = new_session {
                bridge.session = Some(sess.session);
                bridge.session_source_app_id = Some(session_source_app_id.unwrap_or("").to_owned());
                bridge.timeline_token = sess.timeline_token;
                bridge.playback_token = sess.playback_token;
                bridge.media_props_token = sess.media_props_token;
            }
            (None, None)
        } else {
            (new_session, new_manager)
        };
        let is_subscribed = bridge.is_subscribed();
        drop(bridge);
        SMTC_EVENTS_ACTIVE.store(is_subscribed, Ordering::Release);
        stale
    };

    if let Some(stale) = stale_session {
        stale.unsubscribe();
    }
    if let Some(stale) = stale_manager {
        stale.unsubscribe();
    }
}

static ACTIVE_SESSION_STICKY: LazyLock<Mutex<Option<ActiveSessionSticky>>> =
    LazyLock::new(|| Mutex::new(None));

fn map_winrt_playback_status(
    status: windows::Media::Control::GlobalSystemMediaTransportControlsSessionPlaybackStatus,
) -> SmtcPlaybackStatus {
    use windows::Media::Control::GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status;
    match status {
        Status::Closed => SmtcPlaybackStatus::Closed,
        Status::Opened => SmtcPlaybackStatus::Opened,
        Status::Changing => SmtcPlaybackStatus::Changing,
        Status::Stopped => SmtcPlaybackStatus::Stopped,
        Status::Playing => SmtcPlaybackStatus::Playing,
        Status::Paused => SmtcPlaybackStatus::Paused,
        _ => SmtcPlaybackStatus::Unknown,
    }
}

struct CollectedSmtcSession {
    session: SmtcSession,
    candidate: SessionCandidate,
    props:
        Option<windows::Media::Control::GlobalSystemMediaTransportControlsSessionMediaProperties>,
}

fn collect_current_session_fallback(
    current: SmtcSession,
    want_props: bool,
) -> CollectedSmtcSession {
    let source_app_id = current
        .SourceAppUserModelId()
        .map(|s| s.to_string())
        .unwrap_or_default();
    let status = current
        .GetPlaybackInfo()
        .ok()
        .and_then(|info| info.PlaybackStatus().ok())
        .map_or(SmtcPlaybackStatus::Unknown, map_winrt_playback_status);
    let props = if want_props {
        current
            .TryGetMediaPropertiesAsync()
            .ok()
            .and_then(|op| op.join().ok())
    } else {
        None
    };
    let (title, artist) = props
        .as_ref()
        .map(|p| {
            (
                p.Title().map(|s| s.to_string()).unwrap_or_default(),
                p.Artist().map(|s| s.to_string()).unwrap_or_default(),
            )
        })
        .unwrap_or_default();
    CollectedSmtcSession {
        session: current,
        candidate: SessionCandidate {
            source_app_id,
            title,
            artist,
            status,
            is_windows_current: true,
        },
        props,
    }
}

/// Collects all SMTC sessions once per poll, propagating WinRT/RPC errors from `GetSessions` /
/// `Size` so the persistent worker can drop a stale cached manager and recover once.
fn collect_smtc_sessions_checked(
    manager: &windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager,
    want_props: bool,
) -> windows::core::Result<Vec<CollectedSmtcSession>> {
    let sessions = manager.GetSessions()?;
    let count = sessions.Size()?;
    let current = manager.GetCurrentSession().ok();
    let current_aumid = current
        .as_ref()
        .and_then(|s| s.SourceAppUserModelId().ok())
        .map(|s| s.to_string());
    let mut collected = Vec::new();
    for i in 0..count {
        let Ok(session) = sessions.GetAt(i) else {
            continue;
        };
        let source_app_id = session
            .SourceAppUserModelId()
            .map(|s| s.to_string())
            .unwrap_or_default();
        let status = session
            .GetPlaybackInfo()
            .ok()
            .and_then(|info| info.PlaybackStatus().ok())
            .map_or(SmtcPlaybackStatus::Unknown, map_winrt_playback_status);
        let is_windows_current = current.as_ref().is_some_and(|cur| {
            cur == &session
                || (!source_app_id.is_empty()
                    && current_aumid
                        .as_deref()
                        .is_some_and(|id| id.eq_ignore_ascii_case(&source_app_id)))
        });
        let props = if want_props && (status.is_alive() || is_windows_current) {
            session
                .TryGetMediaPropertiesAsync()
                .ok()
                .and_then(|op| op.join().ok())
        } else {
            None
        };
        let (title, artist) = props
            .as_ref()
            .map(|p| {
                (
                    p.Title().map(|s| s.to_string()).unwrap_or_default(),
                    p.Artist().map(|s| s.to_string()).unwrap_or_default(),
                )
            })
            .unwrap_or_default();
        collected.push(CollectedSmtcSession {
            session,
            candidate: SessionCandidate {
                source_app_id,
                title,
                artist,
                status,
                is_windows_current,
            },
            props,
        });
    }
    if collected.is_empty()
        && let Some(session) = current
    {
        collected.push(collect_current_session_fallback(session, want_props));
    }
    Ok(collected)
}

/// Collects all SMTC sessions once per poll with playback status and optional media properties.
/// Transport control selection passes `want_props = false` to avoid blocking WinRT IPC per
/// session before Play/Pause/Next/Prev/Seek, while snapshot refreshes pass `true`.
fn collect_smtc_sessions(
    manager: &windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager,
    want_props: bool,
) -> Vec<CollectedSmtcSession> {
    collect_smtc_sessions_checked(manager, want_props).unwrap_or_else(|_| {
        manager
            .GetCurrentSession()
            .ok()
            .map(|session| vec![collect_current_session_fallback(session, want_props)])
            .unwrap_or_default()
    })
}

/// Builds deduplicated, playing-first session summaries for the multi-session switcher.
pub(crate) fn build_session_summaries(candidates: &[SessionCandidate]) -> Vec<SmtcSessionSummary> {
    let mut out: Vec<SmtcSessionSummary> = Vec::new();
    for cand in candidates {
        if !cand.status.is_alive() || cand.source_app_id.is_empty() || !cand.has_metadata() {
            continue;
        }
        let playing = cand.status.is_playing();
        let summary = SmtcSessionSummary {
            source_app_id: cand.source_app_id.clone(),
            app_name: crate::media_ext::friendly_source_app_name(&cand.source_app_id),
            title: cand.title.clone(),
            artist: cand.artist.clone(),
            playing,
        };
        if let Some(existing) = out
            .iter_mut()
            .find(|s| s.source_app_id.eq_ignore_ascii_case(&cand.source_app_id))
        {
            if playing && !existing.playing {
                *existing = summary;
            }
            continue;
        }
        out.push(summary);
    }
    out.sort_by_key(|a| std::cmp::Reverse(a.playing));
    out
}

/// Shows a source picked in the media switcher at once: the cached snapshot takes the title,
/// artist and play state that Windows already listed for that session, and drops the previous
/// player's artwork and timeline, until the SMTC refresh fills in the rest. Returns `false`
/// when the source is unknown or already shown.
pub fn preview_media_source(cache: &Arc<Mutex<MediaSessionSnapshot>>, source_app_id: &str) -> bool {
    let mut snapshot = cache.lock().unwrap_or_else(|e| e.into_inner());
    preview_media_source_in(&mut snapshot, source_app_id)
}

pub(crate) fn preview_media_source_in(
    snapshot: &mut MediaSessionSnapshot,
    source_app_id: &str,
) -> bool {
    if snapshot.source_app_id.eq_ignore_ascii_case(source_app_id) {
        return false;
    }
    let Some(session) = snapshot
        .active_sessions
        .iter()
        .find(|s| s.source_app_id.eq_ignore_ascii_case(source_app_id))
        .cloned()
    else {
        return false;
    };
    snapshot.title = session.title;
    snapshot.artist = session.artist;
    snapshot.source_app_id = session.source_app_id;
    snapshot.session_id.clear();
    snapshot.playing = session.playing;
    snapshot.optimistic_playing = None;
    snapshot.position_secs = 0;
    snapshot.duration_secs = 0;
    snapshot.position_secs_f64 = 0.0;
    snapshot.duration_secs_f64 = 0.0;
    snapshot.start_secs_f64 = 0.0;
    snapshot.playback_rate = None;
    snapshot.can_seek = false;
    snapshot.timeline_status = TimelineStatus::Pending;
    snapshot.timeline_updated_100ns = None;
    snapshot.timeline_updated_at = None;
    // The SMTC refresh sees the previewed track as unchanged and keeps this artwork, so
    // either restore the picked track's cached cover or force a fresh thumbnail read.
    let cached = cached_source_cover(&SourceCoverKey::new(
        &snapshot.source_app_id,
        &snapshot.title,
        &snapshot.artist,
    ));
    let (cover, artwork) = cached.unwrap_or_default();
    snapshot.apply_artwork(cover, artwork);
    true
}

/// Identity of one player's current track, for [`SOURCE_COVERS`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SourceCoverKey {
    source_app_id: String,
    title: String,
    artist: String,
}

impl SourceCoverKey {
    pub(crate) fn new(source_app_id: &str, title: &str, artist: &str) -> Self {
        Self {
            source_app_id: source_app_id.to_ascii_lowercase(),
            title: title.to_owned(),
            artist: artist.to_owned(),
        }
    }
}

type CachedCover = (Option<SmtcCoverPixels>, ArtworkState);

/// Last decoded cover of each player's current track (one entry per player), so switching
/// sources in the media flyout shows the picked player's artwork without waiting for SMTC.
static SOURCE_COVERS: std::sync::LazyLock<Mutex<Vec<(SourceCoverKey, CachedCover)>>> =
    std::sync::LazyLock::new(|| Mutex::new(Vec::new()));

/// Players whose covers are kept; older entries are dropped first.
const SOURCE_COVER_LIMIT: usize = 8;

#[cfg(test)]
pub(crate) fn source_cover_test_guard() -> std::sync::MutexGuard<'static, ()> {
    // Tests that clear the process-wide media cache must not race tests that populate it.
    static GUARD: Mutex<()> = Mutex::new(());
    GUARD
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub(crate) fn cached_source_cover(key: &SourceCoverKey) -> Option<CachedCover> {
    SOURCE_COVERS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .find(|(cached, _)| cached == key)
        .map(|(_, cover)| cover.clone())
}

pub(crate) fn clear_source_covers() {
    let mut covers = SOURCE_COVERS.lock().unwrap_or_else(|e| e.into_inner());
    if !covers.is_empty() {
        covers.clear();
        covers.shrink_to_fit();
    }
}

pub(crate) fn remember_source_cover(
    key: SourceCoverKey,
    cover: Option<SmtcCoverPixels>,
    artwork: ArtworkState,
) {
    let mut covers = SOURCE_COVERS.lock().unwrap_or_else(|e| e.into_inner());
    covers.retain(|(cached, _)| cached.source_app_id != key.source_app_id);
    if covers.len() >= SOURCE_COVER_LIMIT {
        covers.remove(0);
    }
    covers.push((key, (cover, artwork)));
}

fn current_sticky_session() -> Option<ActiveSessionSticky> {
    ACTIVE_SESSION_STICKY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

fn record_sticky_session(candidate: &SessionCandidate, now: Instant) {
    if candidate.status.is_playing()
        && candidate.has_metadata()
        && !candidate.source_app_id.is_empty()
    {
        let mut guard = ACTIVE_SESSION_STICKY
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = Some(ActiveSessionSticky {
            source_app_id: candidate.source_app_id.clone(),
            last_playing_at: now,
        });
    }
}

/// Resolves the user-selected SMTC session (when chosen via the multi-session switcher)
/// or selects the highest-ranked active session with brief track-skip hysteresis.
pub fn select_smtc_session(
    manager: &windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager,
) -> Option<SmtcSession> {
    let collected = collect_smtc_sessions(manager, false);
    let candidates: Vec<SessionCandidate> = collected.iter().map(|c| c.candidate.clone()).collect();
    let selected_id = crate::media_ext::selected_media_source_id();
    let sticky = current_sticky_session();
    let now = Instant::now();
    let idx = select_best_session_index(&candidates, selected_id.as_deref(), sticky.as_ref(), now)?;
    record_sticky_session(&candidates[idx], now);
    collected.into_iter().nth(idx).map(|c| c.session)
}

struct PendingRefreshJob {
    guard: WorkerInFlightGuard,
    previous: MediaSessionSnapshot,
}

struct ScheduledTimelineRetry {
    due_at: Instant,
    cache: Arc<Mutex<MediaSessionSnapshot>>,
    retry_gen: u64,
    expected_refresh_gen: u64,
}

struct ScheduledFastRefresh {
    next_due_at: Instant,
    second_due_at: Option<Instant>,
    cache: Arc<Mutex<MediaSessionSnapshot>>,
    generation: u64,
}

#[derive(Default)]
struct SmtcWorkerState {
    jobs: VecDeque<PendingRefreshJob>,
    timeline_retry: Option<ScheduledTimelineRetry>,
    fast_refresh: Option<ScheduledFastRefresh>,
    manager_reset_epoch: u64,
    has_cached_manager: bool,
    busy: bool,
    shutdown: bool,
}

impl SmtcWorkerState {
    fn next_deadline(&self) -> Option<Instant> {
        match (
            self.timeline_retry.as_ref().map(|r| r.due_at),
            self.fast_refresh.as_ref().map(|f| f.next_due_at),
        ) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        }
    }
}

struct SmtcWorkerShared {
    state: Mutex<SmtcWorkerState>,
    cvar: Condvar,
    timeline_retry_gen: &'static AtomicU64,
    fast_refresh_gen: &'static AtomicU64,
}

impl SmtcWorkerShared {
    fn new(
        timeline_retry_gen: &'static AtomicU64,
        fast_refresh_gen: &'static AtomicU64,
    ) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(SmtcWorkerState::default()),
            cvar: Condvar::new(),
            timeline_retry_gen,
            fast_refresh_gen,
        })
    }

    fn enqueue_job(&self, guard: WorkerInFlightGuard, previous: MediaSessionSnapshot) {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .jobs
            .push_back(PendingRefreshJob { guard, previous });
        self.cvar.notify_one();
    }

    fn enqueue_refresh(&self, cache: &Arc<Mutex<MediaSessionSnapshot>>, force: bool) {
        let claim = {
            let mut snapshot = cache.lock().unwrap_or_else(|e| e.into_inner());
            snapshot.claim_refresh_at(force, Instant::now(), smtc_events_active())
        };
        if let RefreshClaim::Started(previous) = claim {
            self.enqueue_job(WorkerInFlightGuard::new(Arc::clone(cache)), *previous);
        }
    }

    fn schedule_timeline_retry(
        &self,
        cache: &Arc<Mutex<MediaSessionSnapshot>>,
        delay: Duration,
        expected_refresh_gen: u64,
    ) {
        let retry_gen = self.timeline_retry_gen.fetch_add(1, Ordering::AcqRel) + 1;
        let due_at = Instant::now() + delay;
        {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            state.timeline_retry = Some(ScheduledTimelineRetry {
                due_at,
                cache: Arc::clone(cache),
                retry_gen,
                expected_refresh_gen,
            });
        }
        self.cvar.notify_one();
    }

    fn schedule_fast_refresh_delays(
        &self,
        cache: &Arc<Mutex<MediaSessionSnapshot>>,
        first_delay: Duration,
        second_delay: Option<Duration>,
    ) {
        {
            let mut snapshot = cache.lock().unwrap_or_else(|e| e.into_inner());
            snapshot.fetched_at = None;
            snapshot.empty_poll_streak = 0;
        }
        let generation = self.fast_refresh_gen.fetch_add(1, Ordering::AcqRel) + 1;
        let now = Instant::now();
        {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            state.fast_refresh = Some(ScheduledFastRefresh {
                next_due_at: now + first_delay,
                second_due_at: second_delay.map(|d| now + d),
                cache: Arc::clone(cache),
                generation,
            });
        }
        self.cvar.notify_one();
    }

    fn request_manager_reset(&self) {
        let should_notify = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if state.has_cached_manager || state.busy || !state.jobs.is_empty() {
                state.manager_reset_epoch = state.manager_reset_epoch.wrapping_add(1);
                true
            } else {
                false
            }
        };
        if should_notify {
            self.cvar.notify_one();
        }
    }
}

trait SmtcWorkerExecutor: Send + 'static {
    fn execute(
        &mut self,
        worker: &Arc<SmtcWorkerShared>,
        cache: &Arc<Mutex<MediaSessionSnapshot>>,
        previous: &MediaSessionSnapshot,
    );
    fn reset_manager(&mut self);
    fn has_cached_manager(&self) -> bool;
}

enum WorkerAction {
    ResetManager,
    RunJob(Box<PendingRefreshJob>),
    FireTimelineRetry(ScheduledTimelineRetry),
    FireFastRefresh(Arc<Mutex<MediaSessionSnapshot>>),
    Shutdown,
}

fn next_worker_action(shared: &SmtcWorkerShared, observed_reset_epoch: &mut u64) -> WorkerAction {
    let mut state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        if state.shutdown {
            return WorkerAction::Shutdown;
        }
        if *observed_reset_epoch != state.manager_reset_epoch {
            *observed_reset_epoch = state.manager_reset_epoch;
            state.has_cached_manager = false;
            return WorkerAction::ResetManager;
        }
        if let Some(job) = state.jobs.pop_front() {
            state.busy = true;
            return WorkerAction::RunJob(Box::new(job));
        }
        let now = Instant::now();
        if state
            .timeline_retry
            .as_ref()
            .is_some_and(|retry| retry.due_at <= now)
            && let Some(retry) = state.timeline_retry.take()
        {
            return WorkerAction::FireTimelineRetry(retry);
        }
        if state
            .fast_refresh
            .as_ref()
            .is_some_and(|fast| fast.next_due_at <= now)
            && let Some(mut fast) = state.fast_refresh.take()
        {
            if shared.fast_refresh_gen.load(Ordering::Acquire) == fast.generation {
                if let Some(second_due_at) = fast.second_due_at.take() {
                    state.fast_refresh = Some(ScheduledFastRefresh {
                        next_due_at: second_due_at,
                        second_due_at: None,
                        cache: Arc::clone(&fast.cache),
                        generation: fast.generation,
                    });
                }
                return WorkerAction::FireFastRefresh(fast.cache);
            }
            continue;
        }
        if let Some(deadline) = state.next_deadline() {
            let wait = deadline.saturating_duration_since(Instant::now());
            if !wait.is_zero() {
                let (next_state, _) = shared
                    .cvar
                    .wait_timeout(state, wait)
                    .unwrap_or_else(|e| e.into_inner());
                state = next_state;
            }
        } else {
            state = shared.cvar.wait(state).unwrap_or_else(|e| e.into_inner());
        }
    }
}

fn run_smtc_worker_loop<E: SmtcWorkerExecutor>(shared: Arc<SmtcWorkerShared>, mut executor: E) {
    let mut observed_reset_epoch = 0u64;
    loop {
        match next_worker_action(&shared, &mut observed_reset_epoch) {
            WorkerAction::Shutdown => {
                executor.reset_manager();
                break;
            }
            WorkerAction::ResetManager => {
                executor.reset_manager();
            }
            WorkerAction::FireTimelineRetry(retry) => {
                if shared.timeline_retry_gen.load(Ordering::Acquire) != retry.retry_gen {
                    continue;
                }
                let should_refresh = {
                    let mut snap = retry.cache.lock().unwrap_or_else(|e| e.into_inner());
                    snap.timeline_retry_scheduled = false;
                    snap.refresh_generation == retry.expected_refresh_gen
                        && !snap.title.is_empty()
                        && (snap.timeline_needs_recovery
                            || matches!(
                                snap.timeline_status,
                                TimelineStatus::Pending | TimelineStatus::TransientError
                            ))
                };
                if should_refresh {
                    shared.enqueue_refresh(&retry.cache, true);
                }
            }
            WorkerAction::FireFastRefresh(cache) => {
                shared.enqueue_refresh(&cache, true);
            }
            WorkerAction::RunJob(job) => {
                let PendingRefreshJob {
                    mut guard,
                    mut previous,
                } = *job;
                loop {
                    let need_reset = {
                        let mut state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                        if observed_reset_epoch != state.manager_reset_epoch {
                            observed_reset_epoch = state.manager_reset_epoch;
                            state.has_cached_manager = false;
                            true
                        } else {
                            false
                        }
                    };
                    if need_reset {
                        executor.reset_manager();
                    }

                    executor.execute(&shared, &guard.cache, &previous);

                    if let Some(next_previous) = guard.finish_or_take_pending() {
                        previous = next_previous;
                    } else {
                        break;
                    }
                }
                drop(guard);

                let need_post_reset = {
                    let mut state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                    state.busy = false;
                    if observed_reset_epoch != state.manager_reset_epoch {
                        observed_reset_epoch = state.manager_reset_epoch;
                        state.has_cached_manager = false;
                        true
                    } else {
                        state.has_cached_manager = executor.has_cached_manager();
                        false
                    }
                };
                if need_post_reset {
                    executor.reset_manager();
                }
            }
        }
    }
}

struct SmtcWorkerHandle {
    shared: Arc<SmtcWorkerShared>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl SmtcWorkerHandle {
    fn spawn_with<E: SmtcWorkerExecutor>(
        thread_name: &str,
        timeline_retry_gen: &'static AtomicU64,
        fast_refresh_gen: &'static AtomicU64,
        executor: E,
    ) -> Option<Self> {
        let shared = SmtcWorkerShared::new(timeline_retry_gen, fast_refresh_gen);
        let worker_shared = Arc::clone(&shared);
        let join = std::thread::Builder::new()
            .name(thread_name.to_owned())
            .spawn(move || run_smtc_worker_loop(worker_shared, executor))
            .ok()?;
        Some(Self {
            shared,
            join: Some(join),
        })
    }

    /// Stops the worker and joins it within `timeout`. Returns whether the
    /// thread exited before the deadline; a wedged worker is detached.
    fn shutdown(mut self, timeout: Duration) -> bool {
        self.shared
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .shutdown = true;
        self.shared.cvar.notify_all();
        let Some(handle) = self.join.take() else {
            return true;
        };
        opentaskbar_core::threads::join_with_deadline(handle, timeout)
    }
}

struct WinRtSmtcExecutor {
    cached_manager:
        Option<windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager>,
}

impl WinRtSmtcExecutor {
    fn new() -> Self {
        Self {
            cached_manager: None,
        }
    }

    fn acquire_and_collect_sessions(
        &mut self,
    ) -> Option<(
        windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager,
        Vec<CollectedSmtcSession>,
    )> {
        use windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager;

        let used_cached = self.cached_manager.is_some();
        let manager = if let Some(existing) = self.cached_manager.clone() {
            existing
        } else {
            let fresh = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
                .and_then(|op| op.join())
                .ok()?;
            self.cached_manager = Some(fresh.clone());
            fresh
        };

        match collect_smtc_sessions_checked(&manager, true) {
            Ok(collected) => Some((manager, collected)),
            Err(_) if used_cached => {
                // Cached WinRT/RPC session manager became unhealthy (e.g. NPSMSvc restart):
                // clear cached manager and subscriptions and recover once via RequestAsync.
                self.cached_manager = None;
                clear_smtc_event_subscriptions_only();
                let fresh = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
                    .and_then(|op| op.join())
                    .ok()?;
                let collected = collect_smtc_sessions_checked(&fresh, true).ok()?;
                self.cached_manager = Some(fresh.clone());
                Some((fresh, collected))
            }
            Err(_) => {
                self.cached_manager = None;
                clear_smtc_event_subscriptions_only();
                None
            }
        }
    }
}

impl SmtcWorkerExecutor for WinRtSmtcExecutor {
    fn execute(
        &mut self,
        worker: &Arc<SmtcWorkerShared>,
        cache: &Arc<Mutex<MediaSessionSnapshot>>,
        previous: &MediaSessionSnapshot,
    ) {
        let still_current = cache
            .lock()
            .is_ok_and(|snap| snap.refresh_generation == previous.refresh_generation);
        if !still_current {
            return;
        }

        let selected_before = crate::media_ext::selected_media_source_id();
        let next = if let Some((manager, mut collected)) = self.acquire_and_collect_sessions() {
            let candidates: Vec<SessionCandidate> =
                collected.iter().map(|c| c.candidate.clone()).collect();
            let active_sessions = build_session_summaries(&candidates);
            let sticky = current_sticky_session();
            let now = Instant::now();
            let selected_idx = select_best_session_index(
                &candidates,
                selected_before.as_deref(),
                sticky.as_ref(),
                now,
            );
            let chosen = selected_idx.map(|idx| collected.swap_remove(idx));
            if let Some(ref item) = chosen {
                record_sticky_session(&item.candidate, now);
            }
            let session = chosen.as_ref().map(|item| item.session.clone());
            let session_source_app_id = chosen
                .as_ref()
                .map(|item| item.candidate.source_app_id.as_str());
            let matching_live_session_count = session_source_app_id
                .map_or(0, |aumid| count_live_sessions_for_aumid(&candidates, aumid));
            sync_smtc_event_subscriptions(
                &manager,
                session.as_ref(),
                session_source_app_id,
                matching_live_session_count,
                cache,
                previous.refresh_generation,
            );
            let mut next = if let Some(item) = chosen {
                if let Some(queried) =
                    query_smtc_session_with_props(&item.session, item.props, previous)
                {
                    queried
                } else {
                    // A live SMTC session transiently failed TryGetMediaPropertiesAsync
                    // or briefly returned empty strings during an update. Preserve the
                    // previous snapshot within TTL rather than wiping the timeline to 0.
                    let same_source = !item.candidate.source_app_id.is_empty()
                        && item
                            .candidate
                            .source_app_id
                            .eq_ignore_ascii_case(&previous.source_app_id);
                    if same_source && !previous.title.is_empty() {
                        let mut snapshot = cache.lock().unwrap_or_else(|e| e.into_inner());
                        if snapshot.refresh_generation == previous.refresh_generation {
                            snapshot.session_query_failed_at(Instant::now());
                        }
                        drop(snapshot);
                        return;
                    }
                    MediaSessionSnapshot::default()
                }
            } else {
                MediaSessionSnapshot::default()
            };
            next.active_sessions = active_sessions;
            // LibreWolf can publish a frozen SMTC timeline. Strictly gate the UIA
            // scan on LibreWolf so `EnumProcesses` + UIA never runs for Spotify,
            // Chrome, Edge, Firefox, or any other player.
            if !next.title.is_empty()
                && is_librewolf_source(&next.source_app_id)
                && let Some((pos, dur)) =
                    crate::media_ext::librewolf_timeline(&next.source_app_id, &next.title)
            {
                next.position_secs_f64 = pos.max(0.0);
                next.duration_secs_f64 = dur.max(0.0);
                next.position_secs = pos.floor().max(0.0) as u64;
                next.duration_secs = dur.round().max(0.0) as u64;
                next.start_secs_f64 = 0.0;
                next.timeline_status = if dur > 0.0 {
                    TimelineStatus::Ready
                } else {
                    TimelineStatus::Unknown
                };
                next.timeline_updated_100ns = None;
                next.timeline_updated_at = None;
            }
            if crate::media_ext::selected_media_source_id() != selected_before {
                return;
            }
            next
        } else {
            let mut snapshot = cache.lock().unwrap_or_else(|e| e.into_inner());
            if snapshot.refresh_generation == previous.refresh_generation {
                snapshot.session_query_failed_at(Instant::now());
            }
            drop(snapshot);
            return;
        };

        let retry_delay = {
            let mut snapshot = cache.lock().unwrap_or_else(|e| e.into_inner());
            if snapshot.refresh_generation == previous.refresh_generation {
                // The worker holds an extra reference to the previous session until unlock.
                snapshot.publish(next);
                snapshot.claim_timeline_retry_delay()
            } else {
                None
            }
        };
        if let Some(delay) = retry_delay {
            worker.schedule_timeline_retry(cache, delay, previous.refresh_generation);
        }
    }

    fn reset_manager(&mut self) {
        self.cached_manager = None;
    }

    fn has_cached_manager(&self) -> bool {
        self.cached_manager.is_some()
    }
}

static SMTC_WORKER_STARTED: AtomicBool = AtomicBool::new(false);
static SMTC_WORKER: Mutex<Option<SmtcWorkerHandle>> = Mutex::new(None);

/// Stops the process-wide SMTC worker, if one started, and joins it within
/// `timeout`. A later media refresh starts a fresh worker, so this is meant for
/// process teardown: it releases the worker's COM apartment deterministically
/// instead of abandoning the thread at process exit. Returns whether the
/// worker exited before the deadline.
pub fn shutdown_media_worker(timeout: Duration) -> bool {
    let handle = SMTC_WORKER.lock().unwrap_or_else(|e| e.into_inner()).take();
    let Some(handle) = handle else {
        return true;
    };
    handle.shutdown(timeout)
}

fn smtc_worker_or_start() -> Option<Arc<SmtcWorkerShared>> {
    let mut slot = SMTC_WORKER.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(ref handle) = *slot {
        return Some(Arc::clone(&handle.shared));
    }
    let handle = SmtcWorkerHandle::spawn_with(
        "media-smtc",
        &TIMELINE_RETRY_GEN,
        &FAST_MEDIA_REFRESH_GEN,
        WinRtSmtcExecutor::new(),
    )?;
    let shared = Arc::clone(&handle.shared);
    *slot = Some(handle);
    drop(slot);
    SMTC_WORKER_STARTED.store(true, Ordering::Release);
    Some(shared)
}

fn request_smtc_worker_manager_reset() {
    if !SMTC_WORKER_STARTED.load(Ordering::Acquire) {
        return;
    }
    let shared = {
        let slot = SMTC_WORKER.lock().unwrap_or_else(|e| e.into_inner());
        slot.as_ref().map(|handle| Arc::clone(&handle.shared))
    };
    if let Some(shared) = shared {
        shared.request_manager_reset();
    }
}

/// Clears the poll throttle and schedules fast coalesced follow-up SMTC refreshes (~200 ms and
/// ~600 ms) after a transport command (Play/Pause/Next/Prev) so new track metadata and cover
/// art appear immediately instead of waiting for the next background tick.
pub fn schedule_fast_media_refresh(cache: &Arc<Mutex<MediaSessionSnapshot>>) {
    if let Some(worker) = smtc_worker_or_start() {
        worker.schedule_fast_refresh_delays(
            cache,
            Duration::from_millis(200),
            Some(Duration::from_millis(600)),
        );
    } else {
        let mut snapshot = cache.lock().unwrap_or_else(|e| e.into_inner());
        snapshot.fetched_at = None;
        snapshot.empty_poll_streak = 0;
    }
}

/// Queries the active Windows SMTC media session on the persistent background worker (non-blocking).
///
/// The worker computes the *entire* snapshot (SMTC, thumbnail decode and the LibreWolf UIA
/// fallback) without holding the cache mutex; the lock is taken only briefly to claim the
/// in-flight slot and to publish the result, so UI snapshot reads never wait on UIA walks.
pub fn refresh_media_session(cache: &Arc<Mutex<MediaSessionSnapshot>>, force: bool) {
    let claim = {
        let mut snapshot = cache.lock().unwrap_or_else(|e| e.into_inner());
        snapshot.claim_refresh_at(force, Instant::now(), smtc_events_active())
    };
    let RefreshClaim::Started(previous) = claim else {
        return;
    };
    let guard = WorkerInFlightGuard::new(Arc::clone(cache));
    if let Some(worker) = smtc_worker_or_start() {
        worker.enqueue_job(guard, *previous);
    }
    // If worker startup failed, dropping `guard` resets `in_flight` cleanly.
}

/// Reads at most 5 MiB of compressed thumbnail data.
pub fn read_smtc_thumbnail(
    props: &windows::Media::Control::GlobalSystemMediaTransportControlsSessionMediaProperties,
) -> Option<Vec<u8>> {
    use windows::Storage::Streams::DataReader;
    let stream = props.Thumbnail().ok()?.OpenReadAsync().ok()?.join().ok()?;
    let size = stream.Size().ok()?;
    if size == 0 || size > crate::artwork::ARTWORK_MAX_ENCODED_BYTES as u64 {
        return None;
    }
    let input = stream.GetInputStreamAt(0).ok()?;
    let reader = DataReader::CreateDataReader(&input).ok()?;
    let loaded = reader.LoadAsync(size as u32).ok()?.join().ok()?;
    if u64::from(loaded) != size {
        return None;
    }
    let mut bytes = vec![0; size as usize];
    reader.ReadBytes(&mut bytes).ok()?;
    Some(bytes)
}

fn query_smtc_session_with_props(
    session: &SmtcSession,
    prefetched_props: Option<
        windows::Media::Control::GlobalSystemMediaTransportControlsSessionMediaProperties,
    >,
    previous: &MediaSessionSnapshot,
) -> Option<MediaSessionSnapshot> {
    use windows::Media::Control::GlobalSystemMediaTransportControlsSessionPlaybackStatus;
    let props = match prefetched_props {
        Some(p) => p,
        None => session.TryGetMediaPropertiesAsync().ok()?.join().ok()?,
    };
    let title = props.Title().map(|s| s.to_string()).unwrap_or_default();
    let artist = props.Artist().map(|s| s.to_string()).unwrap_or_default();
    if title.is_empty() && artist.is_empty() {
        return None;
    }
    let source_app_id = session
        .SourceAppUserModelId()
        .map(|s| s.to_string())
        .unwrap_or_default();
    let same_track = title == previous.title
        && artist == previous.artist
        && source_app_id == previous.source_app_id;
    let recheck = if previous.artwork.thumbnail_fingerprint.is_some() {
        ARTWORK_RECHECK_INTERVAL
    } else {
        ARTWORK_MISSING_RETRY
    };
    let (artwork, cover_pixels) = if same_track
        && previous
            .artwork
            .checked_at
            .is_some_and(|at| at.elapsed() < recheck)
    {
        (previous.artwork.clone(), previous.cover_pixels.clone())
    } else {
        let bytes = read_smtc_thumbnail(&props);
        let (thumbnail_fingerprint, cover) = if let Some(raw) = bytes.as_deref() {
            let fp = crate::artwork::artwork_fingerprint(raw);
            if previous.artwork.thumbnail_fingerprint == Some(fp) && previous.cover_pixels.is_some()
            {
                // Same album cover across polls or consecutive album tracks: reuse the exact
                // `Arc` without re-decoding, bumping `artwork_revision`, or re-extracting palette.
                (Some(fp), previous.cover_pixels.clone())
            } else if let Some((cached_fp, decoded)) = crate::artwork::decode_artwork_cached(raw) {
                (Some(cached_fp), Some(decoded))
            } else {
                (None, None)
            }
        } else {
            (None, None)
        };
        let session = if same_track {
            previous.artwork.session.clone()
        } else {
            Some(Arc::new(session.clone()))
        };
        (
            ArtworkState {
                session,
                checked_at: Some(Instant::now()),
                thumbnail_fingerprint,
            },
            cover,
        )
    };
    remember_source_cover(
        SourceCoverKey::new(&source_app_id, &title, &artist),
        cover_pixels.clone(),
        artwork.clone(),
    );
    // Use the stable source AUMID rather than the raw COM proxy pointer address:
    // each background worker calls `RequestAsync()` and may receive a different
    // COM proxy pointer for the exact same logical session.
    let session_id = if source_app_id.is_empty() {
        "smtc".to_owned()
    } else {
        source_app_id.clone()
    };
    let playback_info = session.GetPlaybackInfo().ok();
    let playing = playback_info
        .as_ref()
        .and_then(|info| info.PlaybackStatus().ok())
        .is_some_and(|st| st == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing);
    let playback_rate = playback_info
        .as_ref()
        .and_then(|info| info.PlaybackRate().ok())
        .and_then(|rate_ref| rate_ref.Value().ok())
        .filter(|rate| rate.is_finite() && *rate > 0.0);
    let can_seek = playback_info
        .as_ref()
        .and_then(|info| info.Controls().ok())
        .and_then(|controls| controls.IsPlaybackPositionEnabled().ok())
        .unwrap_or(false);

    let raw_timeline = session.GetTimelineProperties().map_err(|_| ()).map(|tl| {
        let start_secs = tl
            .StartTime()
            .map(|t| ticks_100ns_to_secs_f64(t.Duration))
            .unwrap_or(0.0);
        let end_secs = tl
            .EndTime()
            .map(|t| ticks_100ns_to_secs_f64(t.Duration))
            .unwrap_or(0.0);
        let position_secs = tl
            .Position()
            .ok()
            .map(|t| ticks_100ns_to_secs_f64(t.Duration));
        let max_seek_secs = tl
            .MaxSeekTime()
            .map(|t| ticks_100ns_to_secs_f64(t.Duration))
            .unwrap_or(0.0);
        let last_updated_100ns = tl
            .LastUpdatedTime()
            .ok()
            .map(|dt| dt.UniversalTime)
            .filter(|&ticks| ticks > 0);
        RawTimelineReading {
            start_secs,
            end_secs,
            position_secs,
            max_seek_secs,
            last_updated_100ns,
        }
    });
    let retry_count = if same_track {
        previous.timeline_retry_count
    } else {
        0
    };
    let classified = classify_timeline_reading(raw_timeline, retry_count, can_seek);
    let pos_secs = classified.position_secs.floor().max(0.0) as u64;
    let dur_secs = classified.duration_secs.round().max(0.0) as u64;
    Some(MediaSessionSnapshot {
        title,
        artist,
        source_app_id,
        session_id,
        playing,
        position_secs: pos_secs,
        duration_secs: dur_secs,
        position_secs_f64: classified.position_secs,
        duration_secs_f64: classified.duration_secs,
        start_secs_f64: classified.start_secs,
        playback_rate,
        can_seek,
        timeline_status: classified.status,
        timeline_updated_100ns: classified.last_updated_100ns,
        artwork,
        cover_pixels,
        ..MediaSessionSnapshot::default()
    })
}

#[cfg(test)]
mod smtc_policy_tests {
    use super::*;

    #[test]
    fn librewolf_gate_strictly_matches_only_librewolf() {
        assert!(is_librewolf_source("LibreWolf.exe"));
        assert!(is_librewolf_source("org.librewolf.browser"));
        assert!(!is_librewolf_source("Spotify.exe"));
        assert!(!is_librewolf_source("chrome.exe"));
        assert!(!is_librewolf_source("msedge.exe"));
        assert!(!is_librewolf_source("firefox.exe"));
        assert!(!is_librewolf_source(""));
    }

    #[test]
    fn active_session_polls_every_1s_while_idle_backs_off() {
        assert_eq!(
            effective_smtc_poll_interval(true, 0),
            Duration::from_secs(1)
        );
        assert_eq!(
            effective_smtc_poll_interval(false, 0),
            Duration::from_secs(3)
        );
        assert_eq!(
            effective_smtc_poll_interval(false, 1),
            Duration::from_secs(10)
        );
        assert_eq!(
            effective_smtc_poll_interval(false, 2),
            Duration::from_secs(30)
        );
    }

    #[test]
    fn optimistic_playing_holds_against_stale_smtc_echo() {
        let mut snap = MediaSessionSnapshot {
            title: "Song".into(),
            artist: "Artist".into(),
            source_app_id: "Spotify.exe".into(),
            playing: false,
            optimistic_playing: Some((false, Instant::now())),
            ..Default::default()
        };
        // Stale pre-command poll still says playing == true: hold optimistic false.
        snap.publish(MediaSessionSnapshot {
            title: "Song".into(),
            artist: "Artist".into(),
            source_app_id: "Spotify.exe".into(),
            playing: true,
            ..Default::default()
        });
        assert!(!snap.playing);
        assert!(snap.optimistic_playing.is_some());

        // Real confirmation clears the hold.
        snap.publish(MediaSessionSnapshot {
            title: "Song".into(),
            artist: "Artist".into(),
            source_app_id: "Spotify.exe".into(),
            playing: false,
            ..Default::default()
        });
        assert!(!snap.playing);
        assert!(snap.optimistic_playing.is_none());
    }

    #[test]
    fn timeline_classification_distinguishes_ready_pending_unknown_live_and_error() {
        let ready = classify_timeline_reading(
            Ok(RawTimelineReading {
                start_secs: 10.0,
                end_secs: 190.5,
                position_secs: Some(42.25),
                max_seek_secs: 190.5,
                last_updated_100ns: Some(123),
            }),
            0,
            true,
        );
        assert_eq!(ready.status, TimelineStatus::Ready);
        assert!((ready.duration_secs - 180.5).abs() < 1e-6);
        assert!((ready.position_secs - 32.25).abs() < 1e-6);

        let valid_zero = classify_timeline_reading(
            Ok(RawTimelineReading {
                start_secs: 0.0,
                end_secs: 180.0,
                position_secs: Some(0.0),
                ..Default::default()
            }),
            0,
            true,
        );
        assert_eq!(valid_zero.status, TimelineStatus::Ready);
        assert_eq!(valid_zero.position_secs, 0.0);

        let missing_position = classify_timeline_reading(
            Ok(RawTimelineReading {
                start_secs: 0.0,
                end_secs: 180.0,
                position_secs: None,
                ..Default::default()
            }),
            0,
            true,
        );
        assert_eq!(missing_position.status, TimelineStatus::TransientError);

        let err = classify_timeline_reading(Err(()), 0, false);
        assert_eq!(err.status, TimelineStatus::TransientError);

        let pending = classify_timeline_reading(Ok(RawTimelineReading::default()), 0, false);
        assert_eq!(pending.status, TimelineStatus::Pending);

        let unknown = classify_timeline_reading(
            Ok(RawTimelineReading::default()),
            MAX_TIMELINE_RETRIES,
            false,
        );
        assert_eq!(unknown.status, TimelineStatus::Unknown);

        let pos_without_end = RawTimelineReading {
            start_secs: 0.0,
            end_secs: 0.0,
            position_secs: Some(12.5),
            max_seek_secs: 0.0,
            last_updated_100ns: Some(123),
        };
        // Normal media that publishes position before EndTime stays Pending while retries remain.
        assert_eq!(
            classify_timeline_reading(Ok(pos_without_end), 0, false).status,
            TimelineStatus::Pending
        );
        // Seekable media without EndTime yet is never misclassified as a live stream.
        assert_eq!(
            classify_timeline_reading(Ok(pos_without_end), MAX_TIMELINE_RETRIES, true).status,
            TimelineStatus::Unknown
        );
        // Only non-seekable media that still lacks EndTime after startup retries is LiveStream.
        let live = classify_timeline_reading(Ok(pos_without_end), MAX_TIMELINE_RETRIES, false);
        assert_eq!(live.status, TimelineStatus::LiveStream);
        assert!((live.position_secs - 12.5).abs() < 1e-6);
        assert_eq!(live.duration_secs, 0.0);
    }

    #[test]
    fn initial_missing_timeline_retries_boundedly_and_recovers_without_play_pause() {
        let t0 = Instant::now();
        let mut snap = MediaSessionSnapshot::default();
        snap.publish_at(
            MediaSessionSnapshot {
                title: "Opening Track".into(),
                artist: "Artist".into(),
                source_app_id: "Spotify.exe".into(),
                session_id: "Spotify.exe#1".into(),
                playing: true,
                timeline_status: TimelineStatus::Pending,
                ..Default::default()
            },
            t0,
        );
        assert_eq!(snap.timeline_status, TimelineStatus::Pending);

        for expected_ms in TIMELINE_RETRY_DELAYS_MS {
            assert_eq!(
                snap.claim_timeline_retry_delay(),
                Some(Duration::from_millis(expected_ms))
            );
            // Duplicate claim while a retry is already scheduled is rejected.
            assert_eq!(snap.claim_timeline_retry_delay(), None);
            snap.timeline_retry_scheduled = false;
        }
        // Bounded: no infinite retries after MAX_TIMELINE_RETRIES.
        assert_eq!(snap.claim_timeline_retry_delay(), None);

        // Once the provider finally publishes a ready timeline, duration appears automatically.
        snap.publish_at(
            MediaSessionSnapshot {
                title: "Opening Track".into(),
                artist: "Artist".into(),
                source_app_id: "Spotify.exe".into(),
                session_id: "Spotify.exe#1".into(),
                playing: true,
                position_secs_f64: 1.75,
                duration_secs_f64: 215.5,
                can_seek: true,
                timeline_status: TimelineStatus::Ready,
                ..Default::default()
            },
            t0 + Duration::from_secs(2),
        );
        assert_eq!(snap.timeline_status, TimelineStatus::Ready);
        assert!((snap.duration_secs_f64 - 215.5).abs() < 1e-6);
        assert_eq!(snap.timeline_retry_count, 0);
    }

    #[test]
    fn session_query_failure_is_bounded_and_confirmed_absence_clears_immediately() {
        let t0 = Instant::now();
        let mut snap = MediaSessionSnapshot::default();
        snap.publish_at(
            MediaSessionSnapshot {
                title: "Track".into(),
                duration_secs_f64: 180.0,
                timeline_status: TimelineStatus::Ready,
                can_seek: true,
                ..Default::default()
            },
            t0,
        );
        let first_failure = t0 + Duration::from_secs(40);
        snap.session_query_failed_at(first_failure);
        assert_eq!(snap.timeline_status, TimelineStatus::Ready);
        assert_eq!(snap.duration_secs_f64, 180.0);
        assert!(!snap.can_seek);
        let mut absent = snap.clone();
        absent.publish_at(MediaSessionSnapshot::default(), first_failure);
        assert_eq!(absent.title, "");
        snap.session_query_failed_at(
            first_failure + TIMELINE_PRESERVE_TTL + Duration::from_secs(1),
        );
        assert_eq!(snap.title, "");
    }

    #[test]
    fn transient_timeline_error_preserves_valid_duration_within_ttl_but_resets_on_track_change() {
        let t0 = Instant::now();
        let mut snap = MediaSessionSnapshot::default();
        snap.publish_at(
            MediaSessionSnapshot {
                title: "Track A".into(),
                artist: "Artist".into(),
                source_app_id: "Spotify.exe".into(),
                session_id: "Spotify.exe#1".into(),
                playing: true,
                position_secs_f64: 45.25,
                duration_secs_f64: 180.0,
                can_seek: true,
                timeline_status: TimelineStatus::Ready,
                ..Default::default()
            },
            t0,
        );

        // Transient errors on the same verified track keep the last timeline,
        // but the failed poll cannot make old seek support authoritative.
        snap.publish_at(
            MediaSessionSnapshot {
                title: "Track A".into(),
                artist: "Artist".into(),
                source_app_id: "Spotify.exe".into(),
                session_id: "Spotify.exe#1".into(),
                playing: true,
                can_seek: false,
                timeline_status: TimelineStatus::TransientError,
                ..Default::default()
            },
            t0 + Duration::from_secs(30),
        );
        assert_eq!(snap.timeline_status, TimelineStatus::Ready);
        assert!(!snap.can_seek);
        assert!((snap.duration_secs_f64 - 180.0).abs() < 1e-6);
        assert!((snap.position_secs_f64 - 45.25).abs() < 1e-6);

        // A persistent error beyond the bounded grace period drops stale timeline data,
        // while the current transport capability remains independent.
        let mut expired = snap.clone();
        expired.publish_at(
            MediaSessionSnapshot {
                title: "Track A".into(),
                artist: "Artist".into(),
                source_app_id: "Spotify.exe".into(),
                session_id: "Spotify.exe#1".into(),
                playing: true,
                can_seek: true,
                timeline_status: TimelineStatus::TransientError,
                ..Default::default()
            },
            t0 + TIMELINE_PRESERVE_TTL + Duration::from_secs(31),
        );
        assert_eq!(expired.timeline_status, TimelineStatus::TransientError);
        assert!(expired.can_seek);
        assert_eq!(expired.duration_secs_f64, 0.0);

        // Exhausted retries can misclassify missing duration as live. A known
        // finite track must not lose its timeline on that basis.
        let mut false_live = snap.clone();
        false_live.publish_at(
            MediaSessionSnapshot {
                title: "Track A".into(),
                artist: "Artist".into(),
                source_app_id: "Spotify.exe".into(),
                session_id: "Spotify.exe#1".into(),
                playing: true,
                timeline_status: TimelineStatus::LiveStream,
                ..Default::default()
            },
            t0 + Duration::from_secs(31),
        );
        assert_eq!(false_live.timeline_status, TimelineStatus::Ready);
        assert_eq!(false_live.duration_secs_f64, 180.0);

        // Switching to a different track (or same title in another app) never carries old duration.
        snap.publish_at(
            MediaSessionSnapshot {
                title: "Track A".into(),
                artist: "Artist".into(),
                source_app_id: "chrome.exe".into(),
                session_id: "chrome.exe#2".into(),
                playing: true,
                timeline_status: TimelineStatus::Pending,
                ..Default::default()
            },
            t0 + Duration::from_secs(32),
        );
        assert_eq!(snap.timeline_status, TimelineStatus::Pending);
        assert_eq!(snap.duration_secs_f64, 0.0);
        assert_eq!(snap.position_secs_f64, 0.0);
    }

    #[test]
    fn stale_zero_position_is_ignored_but_a_newer_zero_is_a_valid_seek() {
        let now = Instant::now();
        let mut snap = MediaSessionSnapshot::default();
        snap.publish_at(
            MediaSessionSnapshot {
                title: "Track".into(),
                artist: "Artist".into(),
                source_app_id: "Player.exe".into(),
                session_id: "Player.exe#1".into(),
                position_secs_f64: 40.0,
                duration_secs_f64: 180.0,
                can_seek: true,
                timeline_status: TimelineStatus::Ready,
                timeline_updated_100ns: Some(100),
                ..Default::default()
            },
            now,
        );

        let zero = MediaSessionSnapshot {
            position_secs: 0,
            position_secs_f64: 0.0,
            timeline_status: TimelineStatus::Ready,
            ..snap.clone()
        };
        snap.publish_at(zero.clone(), now + Duration::from_secs(1));
        assert_eq!(snap.position_secs_f64, 40.0);

        snap.publish_at(
            MediaSessionSnapshot {
                timeline_updated_100ns: Some(101),
                ..zero
            },
            now + Duration::from_secs(2),
        );
        assert_eq!(snap.position_secs_f64, 0.0);
        assert_eq!(snap.timeline_status, TimelineStatus::Ready);
    }

    #[test]
    fn ready_zero_position_does_not_fall_back_to_stale_integer_mirror() {
        let now = Instant::now();
        let mut snap = MediaSessionSnapshot::default();
        snap.publish_at(
            MediaSessionSnapshot {
                title: "Track".into(),
                source_app_id: "Player.exe".into(),
                position_secs: 40,
                position_secs_f64: 0.0,
                duration_secs_f64: 180.0,
                timeline_status: TimelineStatus::Ready,
                ..Default::default()
            },
            now,
        );
        assert_eq!(snap.position_secs, 0);
        assert_eq!(snap.effective_position_secs_f64(), 0.0);
    }

    #[test]
    fn preserved_ready_timeline_schedules_recovery_and_confirms_ambiguous_zero() {
        let t0 = Instant::now();
        let mut snap = MediaSessionSnapshot::default();
        snap.publish_at(
            MediaSessionSnapshot {
                title: "Song".into(),
                artist: "Artist".into(),
                source_app_id: "Spotify.exe".into(),
                session_id: "Spotify.exe#1".into(),
                playing: true,
                position_secs_f64: 50.0,
                duration_secs_f64: 200.0,
                can_seek: true,
                timeline_status: TimelineStatus::Ready,
                timeline_updated_100ns: Some(100),
                ..Default::default()
            },
            t0,
        );

        // A transient error preserves Ready AND still allows a bounded recovery retry.
        snap.publish_at(
            MediaSessionSnapshot {
                title: "Song".into(),
                artist: "Artist".into(),
                source_app_id: "Spotify.exe".into(),
                session_id: "Spotify.exe#1".into(),
                playing: true,
                can_seek: true,
                timeline_status: TimelineStatus::TransientError,
                ..Default::default()
            },
            t0 + Duration::from_secs(2),
        );
        assert_eq!(snap.timeline_status, TimelineStatus::Ready);
        assert!(snap.claim_timeline_retry_delay().is_some());

        // A single playing mid-track 0.0 with a newer timestamp does not immediately drop to 0.
        snap.publish_at(
            MediaSessionSnapshot {
                title: "Song".into(),
                artist: "Artist".into(),
                source_app_id: "Spotify.exe".into(),
                session_id: "Spotify.exe#1".into(),
                playing: true,
                position_secs_f64: 0.0,
                duration_secs_f64: 200.0,
                can_seek: true,
                timeline_status: TimelineStatus::Ready,
                timeline_updated_100ns: Some(200),
                ..Default::default()
            },
            t0 + Duration::from_secs(3),
        );
        assert!((snap.position_secs_f64 - 50.0).abs() < 1e-6);

        // A second consecutive 0.0 confirms a genuine seek-to-zero.
        snap.publish_at(
            MediaSessionSnapshot {
                title: "Song".into(),
                artist: "Artist".into(),
                source_app_id: "Spotify.exe".into(),
                session_id: "Spotify.exe#1".into(),
                playing: true,
                position_secs_f64: 0.0,
                duration_secs_f64: 200.0,
                can_seek: true,
                timeline_status: TimelineStatus::Ready,
                timeline_updated_100ns: Some(201),
                ..Default::default()
            },
            t0 + Duration::from_secs(4),
        );
        assert_eq!(snap.position_secs_f64, 0.0);
        assert_eq!(snap.timeline_status, TimelineStatus::Ready);
    }

    #[test]
    fn extrapolated_zero_anchor_provider_rejects_bursty_zero_and_confirms_sustained_replay() {
        let t0 = Instant::now();
        let mut snap = MediaSessionSnapshot::default();
        // Provider anchors Position=0.0 at t0 and relies on LastUpdatedTime for progress.
        snap.publish_at(
            MediaSessionSnapshot {
                title: "Song".into(),
                artist: "Artist".into(),
                source_app_id: "Spotify.exe".into(),
                session_id: "Spotify.exe".into(),
                playing: true,
                position_secs_f64: 0.0,
                duration_secs_f64: 200.0,
                can_seek: true,
                timeline_status: TimelineStatus::Ready,
                timeline_updated_100ns: Some(1_000),
                timeline_updated_at: Some(t0),
                ..Default::default()
            },
            t0,
        );

        // At t0 + 40s, estimated position is 40s. A transient 0.0 burst 100ms apart must
        // preserve the original t0 anchor rather than re-anchoring to t0 + 40s (0:00).
        let glitch_1 = t0 + Duration::from_secs(40);
        snap.publish_at(
            MediaSessionSnapshot {
                title: "Song".into(),
                artist: "Artist".into(),
                source_app_id: "Spotify.exe".into(),
                session_id: "Spotify.exe".into(),
                playing: true,
                position_secs_f64: 0.0,
                duration_secs_f64: 200.0,
                can_seek: true,
                timeline_status: TimelineStatus::Ready,
                timeline_updated_100ns: Some(2_000),
                timeline_updated_at: Some(glitch_1),
                ..Default::default()
            },
            glitch_1,
        );
        assert_eq!(snap.timeline_updated_at, Some(t0));

        let glitch_2 = glitch_1 + Duration::from_millis(120);
        snap.publish_at(
            MediaSessionSnapshot {
                title: "Song".into(),
                artist: "Artist".into(),
                source_app_id: "Spotify.exe".into(),
                session_id: "Spotify.exe".into(),
                playing: true,
                position_secs_f64: 0.0,
                duration_secs_f64: 200.0,
                can_seek: true,
                timeline_status: TimelineStatus::Ready,
                timeline_updated_100ns: Some(2_100),
                timeline_updated_at: Some(glitch_2),
                ..Default::default()
            },
            glitch_2,
        );
        assert_eq!(snap.timeline_updated_at, Some(t0));

        // Sustained 0.0 past ZERO_CONFIRM_MIN_WINDOW confirms a genuine seek-to-zero / replay.
        let confirmed = glitch_1 + Duration::from_millis(750);
        snap.publish_at(
            MediaSessionSnapshot {
                title: "Song".into(),
                artist: "Artist".into(),
                source_app_id: "Spotify.exe".into(),
                session_id: "Spotify.exe".into(),
                playing: true,
                position_secs_f64: 0.0,
                duration_secs_f64: 200.0,
                can_seek: true,
                timeline_status: TimelineStatus::Ready,
                timeline_updated_100ns: Some(3_000),
                timeline_updated_at: Some(confirmed),
                ..Default::default()
            },
            confirmed,
        );
        assert_eq!(snap.timeline_updated_at, Some(confirmed));

        // Track change immediately resets to 0.0 without delay.
        let next_track = confirmed + Duration::from_secs(10);
        snap.publish_at(
            MediaSessionSnapshot {
                title: "Next Song".into(),
                artist: "Artist".into(),
                source_app_id: "Spotify.exe".into(),
                session_id: "Spotify.exe".into(),
                playing: true,
                position_secs_f64: 0.0,
                duration_secs_f64: 180.0,
                can_seek: true,
                timeline_status: TimelineStatus::Ready,
                timeline_updated_100ns: Some(4_000),
                timeline_updated_at: Some(next_track),
                ..Default::default()
            },
            next_track,
        );
        assert_eq!(snap.title, "Next Song");
        assert_eq!(snap.position_secs_f64, 0.0);
        assert_eq!(snap.timeline_updated_at, Some(next_track));
    }

    #[test]
    fn smtc_updated_instant_clamps_small_future_skew_and_rejects_wild_future() {
        let now_mono = Instant::now();
        let now_ft = 133_000_000_000_000_000i64;
        // 500 ms ahead -> clamped to now_mono instead of dropping to None.
        assert_eq!(
            smtc_updated_instant(Some(now_ft + 5_000_000), now_ft, now_mono),
            Some(now_mono)
        );
        // 60 s ahead -> still rejected as invalid future timestamp.
        assert_eq!(
            smtc_updated_instant(Some(now_ft + 600_000_000), now_ft, now_mono),
            None
        );
    }

    #[test]
    fn smtc_event_coalescing_and_fallback_poll_policy_prevent_storms() {
        let t0 = Instant::now();
        let last = Mutex::new(None);
        assert!(should_dispatch_smtc_event(&last, t0, SMTC_EVENT_COALESCE));
        assert!(!should_dispatch_smtc_event(
            &last,
            t0 + Duration::from_millis(20),
            SMTC_EVENT_COALESCE
        ));
        assert!(should_dispatch_smtc_event(
            &last,
            t0 + SMTC_EVENT_COALESCE,
            SMTC_EVENT_COALESCE
        ));

        assert_eq!(
            effective_smtc_poll_interval_with_events(true, 0, true, false),
            Duration::from_secs(SMTC_EVENT_FALLBACK_POLL_SECS)
        );
        assert_eq!(
            effective_smtc_poll_interval_with_events(true, 0, true, true),
            Duration::from_secs(1)
        );
    }

    #[test]
    fn clear_media_session_advances_generation_and_clears_event_state() {
        let _guard = source_cover_test_guard();
        let cache = Mutex::new(MediaSessionSnapshot {
            title: "Song".into(),
            fetched_at: Some(Instant::now()),
            refresh_generation: 7,
            ..Default::default()
        });
        clear_media_session(&cache);
        let snap = cache.lock().unwrap();
        assert_eq!(snap.title, "");
        assert_eq!(snap.refresh_generation, 8);
        drop(snap);
        assert!(!smtc_events_active());
    }

    fn candidate(
        source: &str,
        title: &str,
        artist: &str,
        status: SmtcPlaybackStatus,
        is_windows_current: bool,
    ) -> SessionCandidate {
        SessionCandidate {
            source_app_id: source.into(),
            title: title.into(),
            artist: artist.into(),
            status,
            is_windows_current,
        }
    }

    #[test]
    fn multi_player_ranking_prefers_playing_with_metadata_over_paused_and_ghost_sessions() {
        let now = Instant::now();
        // Spotify paused (even if Windows considers it current), YouTube Music actively playing.
        let candidates = vec![
            candidate(
                "Spotify.exe",
                "Old Song",
                "Artist A",
                SmtcPlaybackStatus::Paused,
                true,
            ),
            candidate(
                "Chrome._crx_cinhimbnkkaeohfgghhklpknlkffjgod",
                "New Song",
                "Artist B",
                SmtcPlaybackStatus::Playing,
                false,
            ),
            candidate(
                "Deezer.exe",
                "Other Song",
                "Artist C",
                SmtcPlaybackStatus::Paused,
                false,
            ),
        ];
        assert_eq!(
            select_best_session_index(&candidates, None, None, now),
            Some(1)
        );

        // Ghost empty playing session must NOT hijack a valid paused Spotify/Deezer session.
        let ghost_and_valid = vec![
            candidate("chrome.exe", "", "", SmtcPlaybackStatus::Playing, true),
            candidate(
                "Deezer.exe",
                "Instant Crush",
                "Daft Punk",
                SmtcPlaybackStatus::Paused,
                false,
            ),
        ];
        assert_eq!(
            select_best_session_index(&ghost_and_valid, None, None, now),
            Some(1)
        );

        // User-selected source with multiple browser tabs picks the playing tab; missing
        // selected source gracefully falls back to the active playing player.
        let multi_chrome = vec![
            candidate(
                "chrome.exe",
                "Paused Tab",
                "YouTube",
                SmtcPlaybackStatus::Paused,
                false,
            ),
            candidate(
                "chrome.exe",
                "Playing Tab",
                "SoundCloud",
                SmtcPlaybackStatus::Playing,
                false,
            ),
            candidate(
                "Spotify.exe",
                "Spotify Song",
                "Artist",
                SmtcPlaybackStatus::Playing,
                true,
            ),
        ];
        assert_eq!(
            select_best_session_index(&multi_chrome, Some("chrome.exe"), None, now),
            Some(1)
        );
        assert_eq!(
            select_best_session_index(&multi_chrome, Some("ClosedApp.exe"), None, now),
            Some(2)
        );
    }

    #[test]
    fn track_skip_hysteresis_prevents_flapping_to_paused_session_but_allows_new_playing_player() {
        let t0 = Instant::now();
        let sticky = ActiveSessionSticky {
            source_app_id: "Spotify.exe".into(),
            last_playing_at: t0,
        };

        // 500ms after Spotify was playing, Spotify reports Changing while Deezer is Paused
        // (even if Windows temporarily reports Deezer as current): keep Spotify.
        let skipping = vec![
            candidate(
                "Deezer.exe",
                "Paused Track",
                "Artist",
                SmtcPlaybackStatus::Paused,
                true,
            ),
            candidate("Spotify.exe", "", "", SmtcPlaybackStatus::Changing, false),
        ];
        assert_eq!(
            select_best_session_index(
                &skipping,
                None,
                Some(&sticky),
                t0 + Duration::from_millis(500)
            ),
            Some(1)
        );

        // Once hysteresis (> 1.5s) expires, valid paused Deezer cleanly takes over.
        assert_eq!(
            select_best_session_index(
                &skipping,
                None,
                Some(&sticky),
                t0 + SESSION_SWITCH_HYSTERESIS + Duration::from_millis(100)
            ),
            Some(0)
        );

        // If YouTube Music actively starts Playing while Spotify is Paused/Changing, switch
        // immediately without waiting for hysteresis.
        let switched = vec![
            candidate(
                "Spotify.exe",
                "Song A",
                "Artist A",
                SmtcPlaybackStatus::Paused,
                false,
            ),
            candidate(
                "ytmdesktop.exe",
                "Song B",
                "Artist B",
                SmtcPlaybackStatus::Playing,
                true,
            ),
        ];
        assert_eq!(
            select_best_session_index(
                &switched,
                None,
                Some(&sticky),
                t0 + Duration::from_millis(300)
            ),
            Some(1)
        );
    }

    #[test]
    fn advertisement_detection_and_session_summary_deduplication() {
        assert!(is_advertisement_track("Advertisement", ""));
        assert!(is_advertisement_track("advertisement", "Spotify"));
        assert!(is_advertisement_track("Reklam", ""));
        assert!(!is_advertisement_track("Advertisement", "Real Band"));
        assert!(!is_advertisement_track("Bohemian Rhapsody", "Queen"));

        let summaries = build_session_summaries(&[
            candidate(
                "chrome.exe",
                "Paused Video",
                "YT",
                SmtcPlaybackStatus::Paused,
                false,
            ),
            candidate(
                "chrome.exe",
                "Playing Song",
                "YouTube Music",
                SmtcPlaybackStatus::Playing,
                false,
            ),
            candidate(
                "Deezer.exe",
                "Buffering Track",
                "Artist",
                SmtcPlaybackStatus::Changing,
                false,
            ),
        ]);
        assert_eq!(summaries.len(), 2);
        assert_eq!(summaries[0].source_app_id, "chrome.exe");
        assert!(summaries[0].playing);
        assert_eq!(summaries[0].title, "Playing Song");
        assert_eq!(summaries[1].source_app_id, "Deezer.exe");
    }

    #[test]
    fn track_change_stale_last_updated_time_is_guarded_and_unstamped_zero_is_stable() {
        let t0 = Instant::now();
        let mut snap = MediaSessionSnapshot::default();
        snap.publish_at(
            MediaSessionSnapshot {
                title: "Track A".into(),
                artist: "Artist".into(),
                source_app_id: "Spotify.exe".into(),
                session_id: "Spotify.exe".into(),
                playing: true,
                position_secs_f64: 45.0,
                duration_secs_f64: 180.0,
                can_seek: true,
                timeline_status: TimelineStatus::Ready,
                timeline_updated_100ns: Some(133_500_000_000_000_000),
                timeline_updated_at: Some(t0),
                ..Default::default()
            },
            t0,
        );

        // Track B arrives 20s later carrying Track A's exact duration, position & LastUpdatedTime:
        // must become Pending (0/0) instead of flashing Track A's 45s/180s onto Track B.
        snap.publish_at(
            MediaSessionSnapshot {
                title: "Track B".into(),
                artist: "Artist".into(),
                source_app_id: "Spotify.exe".into(),
                session_id: "Spotify.exe".into(),
                playing: true,
                position_secs_f64: 45.0,
                duration_secs_f64: 180.0,
                can_seek: true,
                timeline_status: TimelineStatus::Ready,
                timeline_updated_100ns: Some(133_500_000_000_000_000),
                ..Default::default()
            },
            t0 + Duration::from_secs(20),
        );
        assert_eq!(snap.timeline_status, TimelineStatus::Pending);
        assert_eq!(snap.duration_secs_f64, 0.0);

        // Unstamped browser session (Position=0.0, LastUpdatedTime=None) stays Ready without
        // triggering false zero-rewind recovery retries across polls.
        let mut browser = MediaSessionSnapshot::default();
        browser.publish_at(
            MediaSessionSnapshot {
                title: "YTM Track".into(),
                artist: "Artist".into(),
                source_app_id: "chrome.exe".into(),
                session_id: "chrome.exe".into(),
                playing: true,
                position_secs_f64: 0.0,
                duration_secs_f64: 240.0,
                can_seek: true,
                timeline_status: TimelineStatus::Ready,
                ..Default::default()
            },
            t0,
        );
        browser.publish_at(
            MediaSessionSnapshot {
                title: "YTM Track".into(),
                artist: "Artist".into(),
                source_app_id: "chrome.exe".into(),
                session_id: "chrome.exe".into(),
                playing: true,
                position_secs_f64: 0.0,
                duration_secs_f64: 240.0,
                can_seek: true,
                timeline_status: TimelineStatus::Ready,
                ..Default::default()
            },
            t0 + Duration::from_secs(5),
        );
        assert_eq!(browser.timeline_status, TimelineStatus::Ready);
        assert!(!browser.timeline_needs_recovery);
        assert!(browser.pending_zero_confirm_at.is_none());
    }

    #[test]
    fn smtc_updated_instant_rejects_sentinel_and_ancient_timestamps() {
        let now_mono = Instant::now();
        let now_ft = 133_500_000_000_000_000i64;
        assert_eq!(smtc_updated_instant(None, now_ft, now_mono), None);
        assert_eq!(smtc_updated_instant(Some(0), now_ft, now_mono), None);
        // 1601 sentinel (+100 ticks) rejected cleanly.
        assert_eq!(smtc_updated_instant(Some(100), now_ft, now_mono), None);
        // > 24h old timestamp rejected cleanly.
        let two_days_ago = now_ft - 2 * 86_400 * 10_000_000;
        assert_eq!(
            smtc_updated_instant(Some(two_days_ago), now_ft, now_mono),
            None
        );
    }

    #[test]
    fn in_flight_coalesces_forced_refreshes_and_drains_atomically() {
        let now = Instant::now();
        let cache = Arc::new(Mutex::new(MediaSessionSnapshot {
            title: "Track".into(),
            empty_poll_streak: 2,
            fetched_at: Some(now),
            ..Default::default()
        }));

        // Non-forced poll within interval is skipped.
        {
            let mut snap = cache.lock().unwrap();
            let claim = snap.claim_refresh_at(false, now + Duration::from_millis(100), false);
            let (in_flight, pending_force) = (snap.in_flight, snap.pending_force);
            drop(snap);
            assert!(matches!(claim, RefreshClaim::Skipped));
            assert!(!in_flight);
            assert!(!pending_force);
        }

        // First forced refresh claims the in-flight slot and resets backoff.
        {
            let mut snap = cache.lock().unwrap();
            let claim = snap.claim_refresh_at(true, now + Duration::from_millis(100), false);
            let (in_flight, pending_force, streak) =
                (snap.in_flight, snap.pending_force, snap.empty_poll_streak);
            drop(snap);
            assert!(matches!(claim, RefreshClaim::Started(_)));
            assert!(in_flight);
            assert!(!pending_force);
            assert_eq!(streak, 0);
        }
        let mut guard = WorkerInFlightGuard::new(Arc::clone(&cache));

        // Non-forced refresh while in_flight is skipped without setting pending_force.
        {
            let mut snap = cache.lock().unwrap();
            let claim = snap.claim_refresh_at(false, now + Duration::from_secs(5), false);
            let pending_force = snap.pending_force;
            drop(snap);
            assert!(matches!(claim, RefreshClaim::Skipped));
            assert!(!pending_force);
        }

        // Multiple forced refreshes while in_flight coalesce into pending_force = true.
        {
            let mut snap = cache.lock().unwrap();
            snap.empty_poll_streak = 3;
            let claim_1 = snap.claim_refresh_at(true, now + Duration::from_millis(120), false);
            let claim_2 = snap.claim_refresh_at(true, now + Duration::from_millis(140), false);
            let (in_flight, pending_force, streak) =
                (snap.in_flight, snap.pending_force, snap.empty_poll_streak);
            drop(snap);
            assert!(matches!(claim_1, RefreshClaim::Coalesced));
            assert!(matches!(claim_2, RefreshClaim::Coalesced));
            assert!(in_flight);
            assert!(pending_force);
            assert_eq!(streak, 0);
        }

        // First finish drains pending_force while keeping in_flight held continuously.
        let follow_up = guard.finish_or_take_pending();
        assert!(follow_up.is_some());
        {
            let snap = cache.lock().unwrap();
            let (in_flight, pending_force) = (snap.in_flight, snap.pending_force);
            drop(snap);
            assert!(in_flight);
            assert!(!pending_force);
        }

        // Second finish clears in_flight atomically and disarms the guard.
        assert!(guard.finish_or_take_pending().is_none());
        assert!(!cache.lock().unwrap().in_flight);
        drop(guard);
        assert!(!cache.lock().unwrap().in_flight);
    }

    #[test]
    fn should_resubscribe_session_matrix_covers_proxy_aumid_tokens_generation_and_none() {
        // 1. Direct COM proxy equality keeps existing subscription even with duplicate AUMIDs.
        assert!(!should_resubscribe_session(
            true,
            true,
            true,
            Some("chrome.exe"),
            Some("chrome.exe"),
            2
        ));
        assert!(!should_resubscribe_session(
            true,
            true,
            true,
            Some(""),
            Some(""),
            0
        ));

        // 2. Unique non-empty AUMID case-insensitive match keeps subscription across proxy churn.
        assert!(!should_resubscribe_session(
            true,
            true,
            false,
            Some("Spotify.exe"),
            Some("spotify.EXE"),
            1
        ));

        // 3. Multi-tab / duplicate AUMID proxy change MUST resubscribe.
        assert!(should_resubscribe_session(
            true,
            true,
            false,
            Some("chrome.exe"),
            Some("chrome.exe"),
            2
        ));
        // Different AUMID MUST resubscribe.
        assert!(should_resubscribe_session(
            true,
            true,
            false,
            Some("Spotify.exe"),
            Some("Deezer.exe"),
            1
        ));

        // 4. Empty AUMID without COM proxy match MUST resubscribe.
        assert!(should_resubscribe_session(
            true,
            true,
            false,
            Some(""),
            Some(""),
            1
        ));

        // 5. Generation change MUST resubscribe even if COM proxy matches.
        assert!(should_resubscribe_session(
            false,
            true,
            true,
            Some("Spotify.exe"),
            Some("Spotify.exe"),
            1
        ));

        // 6. Missing event token MUST resubscribe even if COM proxy matches.
        assert!(should_resubscribe_session(
            true,
            false,
            true,
            Some("Spotify.exe"),
            Some("Spotify.exe"),
            1
        ));

        // 7. Transitions involving None.
        assert!(should_resubscribe_session(
            true,
            true,
            false,
            Some("Spotify.exe"),
            None,
            0
        ));
        assert!(!should_resubscribe_session(
            true, false, false, None, None, 0
        ));
        assert!(should_resubscribe_session(
            true,
            false,
            false,
            None,
            Some("Spotify.exe"),
            1
        ));

        // Live session uniqueness counter distinguishes single player vs multi-tab browser.
        let cands = vec![
            candidate(
                "chrome.exe",
                "Tab 1",
                "YT",
                SmtcPlaybackStatus::Playing,
                true,
            ),
            candidate(
                "chrome.exe",
                "Tab 2",
                "YT",
                SmtcPlaybackStatus::Paused,
                false,
            ),
            candidate(
                "Spotify.exe",
                "Song",
                "Band",
                SmtcPlaybackStatus::Paused,
                false,
            ),
            candidate("Spotify.exe", "", "", SmtcPlaybackStatus::Closed, false),
        ];
        assert_eq!(count_live_sessions_for_aumid(&cands, "chrome.exe"), 2);
        assert_eq!(count_live_sessions_for_aumid(&cands, "spotify.EXE"), 1);
        assert_eq!(count_live_sessions_for_aumid(&cands, ""), 0);
    }

    #[test]
    fn persistent_worker_reuses_single_thread_coalesces_in_flight_and_runs_delayed_wakeups() {
        static TEST_RETRY_GEN: AtomicU64 = AtomicU64::new(0);
        static TEST_FAST_GEN: AtomicU64 = AtomicU64::new(0);

        struct MockState {
            thread_ids: Vec<std::thread::ThreadId>,
            reset_count: usize,
            release_first: bool,
            first_entered: bool,
        }

        struct MockExecutor {
            shared: Arc<(Mutex<MockState>, Condvar)>,
            cached: bool,
        }

        impl SmtcWorkerExecutor for MockExecutor {
            fn execute(
                &mut self,
                _worker: &Arc<SmtcWorkerShared>,
                cache: &Arc<Mutex<MediaSessionSnapshot>>,
                _previous: &MediaSessionSnapshot,
            ) {
                self.cached = true;
                let (lock, cvar) = &*self.shared;
                let is_first = {
                    let mut st = lock.lock().unwrap();
                    st.thread_ids.push(std::thread::current().id());
                    let first = !st.first_entered;
                    st.first_entered = true;
                    drop(st);
                    cvar.notify_all();
                    first
                };
                if is_first {
                    let _released = cvar
                        .wait_while(lock.lock().unwrap(), |st| !st.release_first)
                        .unwrap();
                }
                cache.lock().unwrap().fetched_at = Some(Instant::now());
            }

            fn reset_manager(&mut self) {
                self.cached = false;
                let (lock, cvar) = &*self.shared;
                lock.lock().unwrap().reset_count += 1;
                cvar.notify_all();
            }

            fn has_cached_manager(&self) -> bool {
                self.cached
            }
        }

        fn wait_until(
            shared: &(Mutex<MockState>, Condvar),
            mut pred: impl FnMut(&MockState) -> bool,
            msg: &str,
        ) {
            let (lock, cvar) = shared;
            let (guard, timed_out) = cvar
                .wait_timeout_while(lock.lock().unwrap(), Duration::from_secs(2), |st| !pred(st))
                .unwrap();
            drop(guard);
            assert!(!timed_out.timed_out(), "{msg}");
        }

        let mock_state = Arc::new((
            Mutex::new(MockState {
                thread_ids: Vec::new(),
                reset_count: 0,
                release_first: false,
                first_entered: false,
            }),
            Condvar::new(),
        ));
        let worker = SmtcWorkerHandle::spawn_with(
            "test-media-smtc",
            &TEST_RETRY_GEN,
            &TEST_FAST_GEN,
            MockExecutor {
                shared: Arc::clone(&mock_state),
                cached: false,
            },
        )
        .expect("spawn test persistent worker");

        let cache = Arc::new(Mutex::new(MediaSessionSnapshot {
            title: "Song".into(),
            timeline_status: TimelineStatus::Pending,
            timeline_retry_scheduled: true,
            ..Default::default()
        }));

        // Start pass 1 and wait until the worker is actively executing it.
        worker.shared.enqueue_refresh(&cache, true);
        wait_until(
            &mock_state,
            |st| st.first_entered,
            "worker did not start first refresh",
        );

        // Burst of forced refreshes while in_flight coalesces into exactly one follow-up pass.
        worker.shared.enqueue_refresh(&cache, true);
        worker.shared.enqueue_refresh(&cache, true);
        worker.shared.enqueue_refresh(&cache, true);
        assert!(cache.lock().unwrap().pending_force);

        // Unblock pass 1 and wait for pass 1 + single coalesced follow-up pass (count == 2).
        mock_state.0.lock().unwrap().release_first = true;
        mock_state.1.notify_all();
        wait_until(
            &mock_state,
            |st| st.thread_ids.len() >= 2,
            "coalesced follow-up refresh did not run",
        );
        assert_eq!(mock_state.0.lock().unwrap().thread_ids.len(), 2);

        // Schedule a fast refresh, immediately supersede it, and verify both delayed wakeups
        // fire on the same persistent worker thread.
        worker.shared.schedule_fast_refresh_delays(
            &cache,
            Duration::from_millis(120),
            Some(Duration::from_millis(240)),
        );
        worker.shared.schedule_fast_refresh_delays(
            &cache,
            Duration::from_millis(15),
            Some(Duration::from_millis(35)),
        );
        wait_until(
            &mock_state,
            |st| st.thread_ids.len() >= 4,
            "delayed fast refreshes did not fire",
        );

        // Schedule a timeline retry via Condvar::wait_timeout and verify it fires on the same thread.
        worker
            .shared
            .schedule_timeline_retry(&cache, Duration::from_millis(15), 0);
        wait_until(
            &mock_state,
            |st| st.thread_ids.len() >= 5,
            "delayed timeline retry did not fire",
        );
        assert!(!cache.lock().unwrap().timeline_retry_scheduled);

        // Manager reset wakes the worker and invokes reset_manager() without spawning threads.
        worker.shared.request_manager_reset();
        wait_until(
            &mock_state,
            |st| st.reset_count >= 1,
            "manager reset did not run on worker",
        );

        // Every immediate, coalesced, fast-refresh, and timeline-retry pass ran on ONE thread.
        let ids = mock_state.0.lock().unwrap().thread_ids.clone();
        assert_eq!(ids.len(), 5);
        assert!(ids.iter().all(|&id| id == ids[0]));

        assert!(worker.shutdown(Duration::from_secs(2)));
    }

    #[test]
    fn clear_source_covers_releases_retained_buffers() {
        let _guard = source_cover_test_guard();
        let key = SourceCoverKey::new("test.player", "Track", "Artist");
        remember_source_cover(
            key.clone(),
            Some(Arc::new((4, 4, vec![0u8; 64]))),
            ArtworkState::default(),
        );
        assert!(cached_source_cover(&key).is_some());
        clear_source_covers();
        assert!(cached_source_cover(&key).is_none());
        assert_eq!(SOURCE_COVERS.lock().unwrap().capacity(), 0);
    }
}
