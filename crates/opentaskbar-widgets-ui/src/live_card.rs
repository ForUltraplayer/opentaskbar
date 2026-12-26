//! Presentation model for the Dynamic Island live-stream and video cards
//! (Twitch, Kick, YouTube): the expanded card content and the compact pill readouts.
//!
//! Everything here is pure data shaping over the existing telemetry caches so the
//! renderer, the hit tester and the tests share one source of truth.
use crate::*;
use media_ambient::AmbientPalette;
use opentaskbar_core::i18n::StrTranslationExt as _;

pub use opentaskbar_ui::chip_spec::{LiveAmbient, LiveChannelPill, VideoPlaybackPill};

/// Platform of a live card; drives the brand mark, link host and ambient wash.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LivePlatform {
    Twitch,
    Kick,
    YouTube,
}

impl LivePlatform {
    /// Maps a (canonical or alias) widget id to its live platform.
    pub fn from_widget_id(id: &str) -> Option<Self> {
        match canonical_widget_id(id) {
            "twitch" => Some(Self::Twitch),
            "kick" => Some(Self::Kick),
            telemetry::SOCIAL_YOUTUBE_ID => Some(Self::YouTube),
            _ => None,
        }
    }

    /// `brand_paths` id of the platform logo.
    pub fn brand_id(self) -> &'static str {
        match self {
            Self::Twitch => "twitch",
            Self::Kick => "kick",
            Self::YouTube => telemetry::SOCIAL_YOUTUBE_ID,
        }
    }
}

/// Elapsed / total readout and fill ratio of the card's progress bar.
#[derive(Clone, Debug, PartialEq)]
pub struct LiveTimeline {
    pub elapsed: String,
    pub total: String,
    pub ratio: f32,
}

/// Channel link shown under the card (`twitch.tv/login`) and the URL it opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveLink {
    pub label: String,
    pub url: String,
}

/// Decoded BGRA preview pixels shared with the media session snapshot.
pub type LiveThumbnail = Arc<(u32, u32, Vec<u8>)>;

/// Content of the expanded Twitch / Kick / YouTube Dynamic Island card.
#[derive(Clone)]
pub struct IslandLiveDetail {
    pub platform: LivePlatform,
    /// A live broadcast or a matched video playback. Offline, idle and setup/error cards
    /// are static (no ticking clock) and use the muted wash.
    pub active: bool,
    pub channel: String,
    /// One-letter fallback avatar shown in the circular channel avatar.
    pub monogram: String,
    /// Right-aligned meta line beside the channel (`Live · 01:24`, `Offline`, subscribers).
    pub meta: String,
    pub title: String,
    /// Category / game / channel totals line under the progress bar.
    pub eyebrow: String,
    /// Exact viewer count for the badge on the preview's bottom-right corner.
    pub viewers: Option<String>,
    pub timeline: Option<LiveTimeline>,
    pub link: Option<LiveLink>,
    pub thumbnail: Option<LiveThumbnail>,
    /// Bumped whenever `thumbnail` changes so caches never compare pixels.
    pub thumbnail_revision: u64,
}

impl std::fmt::Debug for IslandLiveDetail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Pixels are summarized by their revision: this Debug output is part of the
        // island detail cache key and must stay small.
        f.debug_struct("IslandLiveDetail")
            .field("platform", &self.platform)
            .field("active", &self.active)
            .field("channel", &self.channel)
            .field("meta", &self.meta)
            .field("title", &self.title)
            .field("eyebrow", &self.eyebrow)
            .field("viewers", &self.viewers)
            .field("timeline", &self.timeline)
            .field("link", &self.link)
            .field("thumbnail", &self.thumbnail.is_some())
            .field("thumbnail_revision", &self.thumbnail_revision)
            .finish_non_exhaustive()
    }
}

impl PartialEq for IslandLiveDetail {
    fn eq(&self, other: &Self) -> bool {
        self.platform == other.platform
            && self.active == other.active
            && self.channel == other.channel
            && self.monogram == other.monogram
            && self.meta == other.meta
            && self.title == other.title
            && self.eyebrow == other.eyebrow
            && self.viewers == other.viewers
            && self.timeline == other.timeline
            && self.link == other.link
            && self.thumbnail.is_some() == other.thumbnail.is_some()
            && self.thumbnail_revision == other.thumbnail_revision
    }
}

/// Ambient card wash: an opaque base fill plus two soft radial glows, with ink, muted
/// and accent colors that keep WCAG AA contrast against every wash stop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LiveWash {
    pub base: Rgb,
    pub glow_a: Rgb,
    pub glow_b: Rgb,
    pub ink: Rgb,
    pub muted: Rgb,
    /// Link and progress fill.
    pub accent: Rgb,
}

fn mix(color: Rgb, veil: Rgb, amount: f32) -> Rgb {
    let channel = |c: u8, v: u8| {
        (f32::from(c) * amount + f32::from(v) * (1.0 - amount))
            .round()
            .clamp(0.0, 255.0) as u8
    };
    (
        channel(color.0, veil.0),
        channel(color.1, veil.1),
        channel(color.2, veil.2),
    )
}

fn live_colors(platform: LivePlatform, active: bool, dark: bool) -> ([Rgb; 3], (Rgb, Rgb)) {
    // (base, glow_a, glow_b) seeds, then (light accent, dark accent).
    match (active, platform) {
        // Idle cards read as the themed surface, not a fixed slate.
        (false, _) => {
            let pal = opentaskbar_design::active_palette(dark);
            (
                [pal.elevated, pal.surface, pal.text_secondary],
                (pal.text_secondary, pal.text_primary),
            )
        }
        (true, LivePlatform::Twitch) => (
            [(0x91, 0x46, 0xff), (0x64, 0x41, 0xa5), (0xbf, 0x94, 0xff)],
            ((0x5b, 0x2b, 0xb5), (0xc9, 0xb0, 0xff)),
        ),
        (true, LivePlatform::Kick) => (
            [(0x53, 0xfc, 0x18), (0x1f, 0x8f, 0x3a), (0x0f, 0x5a, 0x24)],
            ((0x17, 0x56, 0x1b), (0x89, 0xdf, 0x78)),
        ),
        (true, LivePlatform::YouTube) => (
            [(0xff, 0x00, 0x33), (0x89, 0x08, 0x32), (0xff, 0x8a, 0x65)],
            ((0x91, 0x15, 0x18), (0xff, 0x9b, 0x94)),
        ),
    }
}

/// Use brand stops only until a valid thumbnail is available.
pub fn live_brand_palette(platform: LivePlatform) -> AmbientPalette {
    let (colors, _) = live_colors(platform, true, true);
    AmbientPalette {
        colors,
        accent: colors[0],
        is_monochrome: false,
    }
}

/// Foreground veil over arbitrary artwork, including the viewer badge and muted text.
pub fn live_scrim(dark: bool) -> (Rgb, f32) {
    let pal = opentaskbar_design::active_palette(dark);
    if dark {
        (pal.canvas, 0.70)
    } else {
        (pal.surface, 0.76)
    }
}

/// Brand wash for an active card, quiet slate for offline / idle / setup cards.
pub fn live_wash(platform: LivePlatform, active: bool, dark: bool) -> LiveWash {
    let (seeds, accents) = live_colors(platform, active, dark);
    let pal = opentaskbar_design::active_palette(dark);
    // Brand washes are content colours, so the muted ink must stay a faded
    // primary rather than the palette's secondary (which under-contrasts there).
    // Brand washes keep their own scrim so the platform hue and its AA ink stay
    // calibrated; the idle/setup wash is derived from the palette.
    let muted_ink = mix(pal.text_secondary, pal.text_primary, 0.1);
    let muted_light = mix(pal.text_secondary, pal.text_primary, 0.6);
    let (veil, base_amount, glow_amount, ink, muted, accent) = if !active {
        let veil = if dark { pal.canvas } else { pal.surface };
        (
            veil,
            if dark { 0.32 } else { 0.20 },
            if dark { 0.38 } else { 0.30 },
            pal.text_primary,
            if dark { muted_ink } else { pal.text_secondary },
            if dark { accents.1 } else { accents.0 },
        )
    } else if dark {
        (
            (0x09, 0x0b, 0x18),
            0.32,
            0.38,
            pal.text_primary,
            muted_ink,
            accents.1,
        )
    } else {
        (
            (255, 255, 255),
            0.20,
            0.30,
            pal.text_primary,
            muted_light,
            accents.0,
        )
    };
    LiveWash {
        base: mix(seeds[0], veil, base_amount),
        glow_a: mix(seeds[1], veil, glow_amount),
        glow_b: mix(seeds[2], veil, glow_amount),
        ink,
        muted,
        accent,
    }
}

/// `HH:MM:SS` with zero-padded hours (`01:24:10`).
pub fn format_stream_clock(secs: u64) -> String {
    format!(
        "{:02}:{:02}:{:02}",
        secs / 3600,
        (secs / 60) % 60,
        secs % 60
    )
}

/// `MM:SS`, or `H:MM:SS` from one hour (`04:18`, `1:02:03`).
pub fn format_video_clock(secs: u64) -> String {
    if secs >= 3600 {
        format!("{}:{:02}:{:02}", secs / 3600, (secs / 60) % 60, secs % 60)
    } else {
        format!("{:02}:{:02}", secs / 60, secs % 60)
    }
}

/// Elapsed broadcast timeline measured against the next whole hour, so the bar always
/// has headroom and never claims to know a planned end time.
pub fn stream_timeline(elapsed_secs: u64) -> LiveTimeline {
    let total = (elapsed_secs / 3600 + 1) * 3600;
    LiveTimeline {
        elapsed: format_stream_clock(elapsed_secs),
        total: format_stream_clock(total),
        ratio: (elapsed_secs as f64 / total as f64) as f32,
    }
}

/// Video timeline; `None` without a positive, finite duration.
pub fn video_timeline(position_secs: f64, duration_secs: f64) -> Option<LiveTimeline> {
    if !duration_secs.is_finite() || duration_secs <= 0.0 {
        return None;
    }
    let position = if position_secs.is_finite() {
        position_secs.clamp(0.0, duration_secs)
    } else {
        0.0
    };
    Some(LiveTimeline {
        elapsed: format_video_clock(position.floor() as u64),
        total: format_video_clock(duration_secs.round() as u64),
        ratio: (position / duration_secs) as f32,
    })
}

/// Seconds since `started_at_unix`, clamped so a skewed clock never shows a negative time.
pub fn elapsed_since(started_at_unix: Option<i64>, now_unix: i64) -> Option<u64> {
    started_at_unix.map(|start| u64::try_from(now_unix.saturating_sub(start)).unwrap_or(0))
}

/// Exact viewer readout: grouped below 100k (`2,418`), compact above (`125.4K`).
pub fn live_viewer_text(viewers: u64) -> String {
    if viewers < 100_000 {
        telemetry::format_grouped_count(viewers)
    } else {
        telemetry::format_twitch_count(viewers)
    }
}

/// First letter or digit of `name`, uppercased, for the fallback avatar.
pub fn channel_monogram(name: &str) -> String {
    name.chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_default()
}

/// `Live · 01:24` (hours:minutes since the broadcast started) or `Live` when unknown.
fn live_meta(elapsed: Option<u64>) -> String {
    let live = loc::t(loc::Key::MediaLive);
    match elapsed {
        Some(secs) => format!("{live} · {:02}:{:02}", secs / 3600, (secs / 60) % 60),
        None => live.to_owned(),
    }
}

fn link(host_path: String) -> LiveLink {
    LiveLink {
        url: format!("https://{host_path}"),
        label: host_path,
    }
}

/// Channel page for a configured YouTube channel id (`UC…`) or handle (`@name`).
/// Returns `None` for values that are not safe URL path segments.
pub fn youtube_channel_link(channel_id: &str) -> Option<LiveLink> {
    let id = channel_id.trim();
    let handle = id.strip_prefix('@').unwrap_or(id);
    let valid = !handle.is_empty()
        && handle.len() <= 100
        && handle
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
    if !valid {
        return None;
    }
    Some(
        if !id.starts_with('@') && handle.starts_with("UC") && handle.len() == 24 {
            link(format!("youtube.com/channel/{handle}"))
        } else {
            link(format!("youtube.com/@{handle}"))
        },
    )
}

fn status_card(
    platform: LivePlatform,
    channel: String,
    title: String,
    link: Option<LiveLink>,
) -> IslandLiveDetail {
    IslandLiveDetail {
        platform,
        active: false,
        monogram: channel_monogram(&channel),
        channel,
        meta: String::new(),
        title,
        eyebrow: String::new(),
        viewers: None,
        timeline: None,
        link,
        thumbnail: None,
        thumbnail_revision: 0,
    }
}

/// One normalized channel row shared by the Twitch and Kick builders.
struct StreamChannel<'a> {
    handle: &'a str,
    display_name: &'a str,
    is_live: bool,
    title: &'a str,
    category: &'a str,
    viewers: Option<u64>,
    followers: Option<u64>,
    started_at_unix: Option<i64>,
}

fn stream_card(
    platform: LivePlatform,
    primary: Option<StreamChannel<'_>>,
    configured: &[String],
    error: bool,
    now_unix: i64,
) -> IslandLiveDetail {
    let (unconfigured_key, offline_key, followers_key, host) = match platform {
        LivePlatform::Kick => (
            "KickUnconfigured",
            "KickOfflineSection",
            "KickFollowers",
            "kick.com",
        ),
        LivePlatform::Twitch | LivePlatform::YouTube => (
            "TwitchUnconfigured",
            "TwitchOfflineSection",
            "TwitchFollowers",
            "twitch.tv",
        ),
    };
    let brand_name = loc::t(match platform {
        LivePlatform::Kick => "WidgetKick",
        LivePlatform::Twitch | LivePlatform::YouTube => "WidgetTwitch",
    });
    let Some(first_configured) = configured.first() else {
        return status_card(
            platform,
            brand_name.to_owned(),
            loc::t(unconfigured_key).to_owned(),
            None,
        );
    };
    let Some(channel) = primary else {
        let status = loc::t(if error {
            "SystemDataUnavailable"
        } else {
            "AiUsageStatusLoading"
        });
        return status_card(
            platform,
            first_configured.clone(),
            status.to_owned(),
            Some(link(format!("{host}/{first_configured}"))),
        );
    };
    let link = Some(link(format!("{host}/{}", channel.handle)));
    let name = channel.display_name.to_owned();
    let followers_text = channel
        .followers
        .map(|followers| loc::t(followers_key.arg(&telemetry::format_twitch_count(followers))));
    if !channel.is_live {
        return IslandLiveDetail {
            meta: loc::t(offline_key).to_owned(),
            eyebrow: followers_text.unwrap_or_default(),
            ..status_card(platform, name.clone(), name, link)
        };
    }
    let elapsed = elapsed_since(channel.started_at_unix, now_unix);
    let title = if channel.title.trim().is_empty() {
        name.clone()
    } else {
        channel.title.trim().to_owned()
    };
    IslandLiveDetail {
        active: true,
        meta: live_meta(elapsed),
        eyebrow: channel.category.trim().to_owned(),
        viewers: channel.viewers.map(live_viewer_text),
        timeline: elapsed.map(stream_timeline),
        ..status_card(platform, name, title, link)
    }
}

/// Expanded Twitch card from the configured logins and the live-first sorted cache.
pub fn twitch_live_detail(
    configured: &[String],
    cache: &telemetry::TwitchCache,
    now_unix: i64,
) -> IslandLiveDetail {
    let primary = cache.channels.first().map(|c| StreamChannel {
        handle: &c.login,
        display_name: &c.display_name,
        is_live: c.is_live,
        title: &c.title,
        category: &c.game_name,
        viewers: (!c.viewers_unknown).then_some(c.viewers),
        followers: c.followers,
        started_at_unix: c.started_at_unix,
    });
    stream_card(
        LivePlatform::Twitch,
        primary,
        configured,
        cache.error,
        now_unix,
    )
}

/// Expanded Kick card from the configured slugs and the live-first sorted cache.
pub fn kick_live_detail(
    configured: &[String],
    cache: &telemetry::KickCache,
    now_unix: i64,
) -> IslandLiveDetail {
    let primary = cache.primary_channel().map(|c| StreamChannel {
        handle: &c.slug,
        display_name: &c.display_name,
        is_live: c.is_live,
        title: &c.title,
        category: &c.category_name,
        viewers: (!c.viewers_unknown).then_some(c.viewers),
        followers: c.followers,
        started_at_unix: c.started_at_unix,
    });
    stream_card(
        LivePlatform::Kick,
        primary,
        configured,
        cache.error,
        now_unix,
    )
}

/// The SMTC session plays a video from the configured channel: browsers publish the
/// YouTube channel name as the session artist.
pub fn media_matches_youtube_channel(
    media: &telemetry::MediaSessionSnapshot,
    channel_title: &str,
) -> bool {
    let channel = channel_title.trim();
    !channel.is_empty()
        && !media.title.is_empty()
        && media.artist.trim().to_lowercase() == channel.to_lowercase()
}

/// Expanded YouTube card: channel stats plus the matching SMTC playback (preview
/// artwork and timeline) when a video from the channel is playing.
pub fn youtube_live_detail(
    configured: bool,
    channel_id: &str,
    snap: &telemetry::SocialWidgetSnapshot<telemetry::YouTubeStats>,
    media: &telemetry::MediaSessionSnapshot,
) -> IslandLiveDetail {
    let brand = loc::t(loc::Key::WidgetSocialYouTube);
    if !configured {
        let status_key = if snap.error == Some(telemetry::SocialError::ApiKeyRequired) {
            "SocialStatusApiKeyRequired"
        } else {
            "SocialStatusConfigure"
        };
        return status_card(
            LivePlatform::YouTube,
            brand.to_owned(),
            loc::t(status_key).to_owned(),
            None,
        );
    }
    let link = youtube_channel_link(channel_id);
    let Some(stats) = snap.data.as_ref() else {
        let status_key = if snap.loading {
            "AiUsageStatusLoading"
        } else {
            snap.error.map_or(
                "SocialStatusUnavailable",
                telemetry::SocialError::status_key,
            )
        };
        return status_card(
            LivePlatform::YouTube,
            brand.to_owned(),
            loc::t(status_key).to_owned(),
            link,
        );
    };
    let subscribers = if stats.hidden_subscriber_count {
        "–".to_owned()
    } else {
        telemetry::format_social_compact_count(stats.subscriber_count)
    };
    let [subscribers_label, videos_label, nothing_playing] = loc::t([
        loc::Key::SocialSubscribers,
        loc::Key::SocialVideos,
        loc::Key::MediaNothingPlaying,
    ]);
    let base = IslandLiveDetail {
        meta: format!("{subscribers} {subscribers_label}"),
        eyebrow: format!(
            "{} {videos_label}",
            telemetry::format_grouped_count(stats.video_count),
        ),
        ..status_card(
            LivePlatform::YouTube,
            stats.title.clone(),
            nothing_playing.to_owned(),
            link,
        )
    };
    if !media_matches_youtube_channel(media, &stats.title) {
        return base;
    }
    IslandLiveDetail {
        active: true,
        title: media.title.clone(),
        timeline: video_timeline(
            media.effective_position_secs_f64(),
            media.effective_duration_secs_f64(),
        ),
        thumbnail: media.cover_pixels.clone(),
        thumbnail_revision: media.artwork_revision,
        ..base
    }
}

/// Compact pill readout for the live primary channel; `None` while nobody is live.
pub fn live_channel_pill(detail: &IslandLiveDetail) -> Option<LiveChannelPill> {
    if !detail.active {
        return None;
    }
    Some(LiveChannelPill {
        channel: detail.channel.clone(),
        monogram: detail.monogram.clone(),
        viewers: detail.viewers.clone()?,
        ambient: detail
            .thumbnail
            .as_deref()
            .and_then(|(w, h, bgra)| media_ambient::extract_ambient_palette(*w, *h, bgra))
            .unwrap_or_else(|| live_brand_palette(detail.platform)),
    })
}

/// Compact YouTube pill playback readout; `None` without a matched video timeline.
pub fn video_playback_pill(detail: &IslandLiveDetail) -> Option<VideoPlaybackPill> {
    let timeline = detail.timeline.as_ref().filter(|_| detail.active)?;
    Some(VideoPlaybackPill {
        elapsed: timeline.elapsed.clone(),
        ratio_permille: (timeline.ratio.clamp(0.0, 1.0) * 1000.0).round() as u16,
    })
}

impl WidgetRuntime {
    /// Expanded live card for `id`, or `None` for other widgets.
    pub fn island_live_detail(
        &self,
        id: &str,
        settings: &DockSettings,
    ) -> Option<IslandLiveDetail> {
        Some(match LivePlatform::from_widget_id(id)? {
            LivePlatform::Twitch => {
                let cache = self.twitch.lock().map(|g| g.clone()).unwrap_or_default();
                twitch_live_detail(
                    &twitch_channels(settings),
                    &cache,
                    telemetry::unix_now_secs_i64(),
                )
            }
            LivePlatform::Kick => {
                let cache = self.kick.lock().map(|g| g.clone()).unwrap_or_default();
                kick_live_detail(
                    &kick_channels(settings),
                    &cache,
                    telemetry::unix_now_secs_i64(),
                )
            }
            LivePlatform::YouTube => {
                let configured = telemetry::social_is_configured(
                    telemetry::SOCIAL_YOUTUBE_ID,
                    &settings.youtube_channel_id,
                );
                let snap = self
                    .social
                    .lock()
                    .map(|g| g.youtube.clone())
                    .unwrap_or_default();
                youtube_live_detail(
                    configured,
                    &settings.youtube_channel_id,
                    &snap,
                    &self.media_snapshot(),
                )
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opentaskbar_design::tokens::Rgba;

    const NOW: i64 = 1_714_593_250; // 2024-05-01 20:04:10 UTC

    fn twitch(login: &str, live: bool, started: Option<i64>) -> telemetry::TwitchChannelStatus {
        telemetry::TwitchChannelStatus {
            login: login.to_owned(),
            display_name: login.to_uppercase(),
            is_live: live,
            title: if live {
                "Night shift".to_owned()
            } else {
                String::new()
            },
            game_name: if live {
                "VALORANT".to_owned()
            } else {
                String::new()
            },
            viewers: if live { 2_418 } else { 0 },
            viewers_unknown: false,
            followers: Some(48_200),
            started_at_unix: started,
            avatar_url: None,
        }
    }

    fn contrast(a: Rgb, b: Rgb) -> f64 {
        Rgba::from_rgb(a.0, a.1, a.2).contrast_ratio(Rgba::from_rgb(b.0, b.1, b.2))
    }

    #[test]
    fn clocks_format_with_padding_and_hour_rollover() {
        assert_eq!(format_stream_clock(5_050), "01:24:10");
        assert_eq!(format_stream_clock(0), "00:00:00");
        assert_eq!(format_video_clock(258), "04:18");
        assert_eq!(format_video_clock(3_723), "1:02:03");
    }

    #[test]
    fn stream_timeline_measures_against_the_next_whole_hour() {
        let t = stream_timeline(5_050);
        assert_eq!(
            (t.elapsed.as_str(), t.total.as_str()),
            ("01:24:10", "02:00:00")
        );
        assert!((t.ratio - 5_050.0 / 7_200.0).abs() < 1e-6);
        // An exact hour boundary keeps headroom instead of a full bar.
        let boundary = stream_timeline(3_600);
        assert_eq!(boundary.total, "02:00:00");
        assert!((boundary.ratio - 0.5).abs() < 1e-6);
        assert_eq!(stream_timeline(0).total, "01:00:00");
    }

    #[test]
    fn video_timeline_rejects_missing_duration_and_clamps_position() {
        assert_eq!(video_timeline(10.0, 0.0), None);
        assert_eq!(video_timeline(10.0, f64::NAN), None);
        let t = video_timeline(258.4, 768.0).unwrap();
        assert_eq!((t.elapsed.as_str(), t.total.as_str()), ("04:18", "12:48"));
        assert_eq!(video_timeline(900.0, 768.0).unwrap().ratio, 1.0);
        assert_eq!(video_timeline(f64::NAN, 768.0).unwrap().ratio, 0.0);
    }

    #[test]
    fn elapsed_never_goes_negative_on_clock_skew() {
        assert_eq!(elapsed_since(Some(NOW + 30), NOW), Some(0));
        assert_eq!(elapsed_since(Some(NOW - 90), NOW), Some(90));
        assert_eq!(elapsed_since(None, NOW), None);
    }

    #[test]
    fn viewer_counts_and_monograms() {
        assert_eq!(live_viewer_text(384), "384");
        assert_eq!(live_viewer_text(2_418), "2,418");
        assert_eq!(live_viewer_text(125_400), "125.4K");
        assert_eq!(channel_monogram("  denizplays"), "D");
        assert_eq!(channel_monogram("_42x"), "4");
        assert_eq!(channel_monogram("–"), "");
    }

    #[test]
    fn youtube_links_accept_ids_and_handles_only() {
        let id = youtube_channel_link("UCabcdefghijklmnopqrstuv").unwrap();
        assert_eq!(
            id.url,
            "https://youtube.com/channel/UCabcdefghijklmnopqrstuv"
        );
        let handle = youtube_channel_link(" @kentarsivi ").unwrap();
        assert_eq!(handle.label, "youtube.com/@kentarsivi");
        assert_eq!(youtube_channel_link("bad/../path"), None);
        assert_eq!(youtube_channel_link(""), None);
    }

    #[test]
    fn twitch_card_covers_setup_loading_error_offline_and_live() {
        let configured = vec!["denizplays".to_owned()];
        let mut cache = telemetry::TwitchCache::default();

        let setup = twitch_live_detail(&[], &cache, NOW);
        assert!(!setup.active && setup.link.is_none() && setup.timeline.is_none());
        assert_eq!(setup.title, loc::t(loc::Key::TwitchUnconfigured));

        let loading = twitch_live_detail(&configured, &cache, NOW);
        assert_eq!(loading.title, loc::t(loc::Key::AiUsageStatusLoading));
        assert_eq!(
            loading.link.as_ref().map(|l| l.label.as_str()),
            Some("twitch.tv/denizplays")
        );
        cache.error = true;
        assert_eq!(
            twitch_live_detail(&configured, &cache, NOW).title,
            loc::t(loc::Key::SystemDataUnavailable)
        );

        cache.channels = vec![twitch("denizplays", false, None)];
        let offline = twitch_live_detail(&configured, &cache, NOW);
        assert!(!offline.active);
        assert_eq!(offline.meta, loc::t(loc::Key::TwitchOfflineSection));
        assert!(offline.viewers.is_none() && offline.timeline.is_none());

        cache.channels = vec![twitch("denizplays", true, Some(NOW - 5_050))];
        let live = twitch_live_detail(&configured, &cache, NOW);
        assert!(live.active);
        assert_eq!(live.channel, "DENIZPLAYS");
        assert_eq!(live.monogram, "D");
        assert_eq!(live.title, "Night shift");
        assert_eq!(live.eyebrow, "VALORANT");
        assert_eq!(live.viewers.as_deref(), Some("2,418"));
        assert_eq!(
            live.meta,
            format!("{} · 01:24", loc::t(loc::Key::MediaLive))
        );
        assert_eq!(live.timeline.as_ref().unwrap().elapsed, "01:24:10");
        assert_eq!(
            live.link.as_ref().map(|l| l.url.as_str()),
            Some("https://twitch.tv/denizplays")
        );

        // Unknown start time: still live, without a fabricated timeline.
        cache.channels = vec![twitch("denizplays", true, None)];
        let unknown = twitch_live_detail(&configured, &cache, NOW);
        assert_eq!(unknown.meta, loc::t(loc::Key::MediaLive));
        assert!(unknown.timeline.is_none());
        assert_eq!(live_channel_pill(&unknown).unwrap().viewers, "2,418");
    }

    #[test]
    fn kick_card_uses_the_live_first_primary_channel() {
        let mut cache = telemetry::KickCache {
            channels: vec![telemetry::KickChannelStatus {
                slug: "eceatolye".to_owned(),
                display_name: "eceatolye".to_owned(),
                is_live: true,
                title: "Sketchbook".to_owned(),
                category_name: "Art".to_owned(),
                viewers: 384,
                viewers_unknown: false,
                followers: None,
                started_at_unix: Some(NOW - 2_780),
                avatar_url: None,
            }],
            ..Default::default()
        };
        let live = kick_live_detail(&["eceatolye".to_owned()], &cache, NOW);
        assert_eq!(live.platform, LivePlatform::Kick);
        assert_eq!(live.link.as_ref().unwrap().label, "kick.com/eceatolye");
        assert_eq!(live.timeline.as_ref().unwrap().elapsed, "00:46:20");
        let pill = live_channel_pill(&live).unwrap();
        assert_eq!(
            (pill.channel.as_str(), pill.viewers.as_str()),
            ("eceatolye", "384")
        );

        cache.channels[0].is_live = false;
        let offline = kick_live_detail(&["eceatolye".to_owned()], &cache, NOW);
        assert_eq!(live_channel_pill(&offline), None);
        assert_eq!(offline.meta, loc::t(loc::Key::KickOfflineSection));
    }

    #[test]
    fn stream_pills_prefer_artwork_and_fall_back_on_invalid_pixels() {
        let art = media_ambient::sample_preview_artwork();
        let expected = media_ambient::extract_ambient_palette(art.0, art.1, &art.2).unwrap();
        for platform in [LivePlatform::Twitch, LivePlatform::Kick] {
            let mut detail = status_card(platform, "Channel".to_owned(), String::new(), None);
            detail.active = true;
            detail.viewers = Some("0".to_owned());
            detail.thumbnail = Some(Arc::clone(&art));
            assert_eq!(live_channel_pill(&detail).unwrap().ambient, expected);
            detail.thumbnail = Some(Arc::new((16, 16, vec![0; 4])));
            assert_eq!(
                live_channel_pill(&detail).unwrap().ambient,
                live_brand_palette(platform)
            );
            detail.active = false;
            assert!(live_channel_pill(&detail).is_none());
        }
    }

    #[test]
    fn youtube_card_shows_only_matching_channel_playback() {
        let mut snap = telemetry::SocialWidgetSnapshot::<telemetry::YouTubeStats>::default();
        let mut media = telemetry::MediaSessionSnapshot::default();
        media.title = "The ferry's first run".to_owned();
        media.artist = " Kent ARŞIVI ".to_owned();
        media.position_secs_f64 = 258.0;
        media.duration_secs_f64 = 768.0;
        media.artwork_revision = 7;

        let setup = youtube_live_detail(false, "@kentarsivi", &snap, &media);
        assert_eq!(setup.title, loc::t(loc::Key::SocialStatusConfigure));
        assert!(setup.link.is_none());

        snap.loading = true;
        let loading = youtube_live_detail(true, "@kentarsivi", &snap, &media);
        assert_eq!(loading.title, loc::t(loc::Key::AiUsageStatusLoading));
        assert!(loading.link.is_some());

        snap.loading = false;
        snap.data = Some(telemetry::YouTubeStats {
            title: "Kent Arşivi".to_owned(),
            subscriber_count: 12_400,
            view_count: 1,
            video_count: 128,
            hidden_subscriber_count: false,
            avatar_url: None,
        });
        let playing = youtube_live_detail(true, "@kentarsivi", &snap, &media);
        assert!(playing.active);
        assert_eq!(playing.channel, "Kent Arşivi");
        assert_eq!(playing.title, "The ferry's first run");
        assert_eq!(playing.thumbnail_revision, 7);
        let timeline = playing.timeline.as_ref().unwrap();
        assert_eq!(
            (timeline.elapsed.as_str(), timeline.total.as_str()),
            ("04:18", "12:48")
        );
        let pill = video_playback_pill(&playing).unwrap();
        assert_eq!((pill.elapsed.as_str(), pill.ratio_permille), ("04:18", 336));

        media.artist = "Someone else".to_owned();
        let idle = youtube_live_detail(true, "@kentarsivi", &snap, &media);
        assert!(!idle.active && idle.timeline.is_none() && idle.thumbnail.is_none());
        assert_eq!(idle.title, loc::t(loc::Key::MediaNothingPlaying));
        assert_eq!(video_playback_pill(&idle), None);
    }

    #[test]
    fn wash_keeps_wcag_aa_text_contrast_on_every_stop() {
        for platform in [
            LivePlatform::Twitch,
            LivePlatform::Kick,
            LivePlatform::YouTube,
        ] {
            for active in [true, false] {
                for dark in [true, false] {
                    let wash = live_wash(platform, active, dark);
                    for stop in [wash.base, wash.glow_a, wash.glow_b] {
                        for (name, fg) in [
                            ("ink", wash.ink),
                            ("muted", wash.muted),
                            ("accent", wash.accent),
                        ] {
                            let ratio = contrast(fg, stop);
                            assert!(
                                ratio >= 4.5,
                                "{platform:?} active={active} dark={dark}: {name} {fg:?} on \
                                 {stop:?} is {ratio:.2}:1"
                            );
                        }
                    }
                    // The avatar monogram sits on the accent with the base as its ink.
                    assert!(contrast(wash.base, wash.accent) >= 4.5);
                }
            }
        }
    }

    #[test]
    fn live_detail_equality_ignores_pixels_but_tracks_revision() {
        let cache = telemetry::TwitchCache::default();
        let a = twitch_live_detail(&["x".to_owned()], &cache, NOW);
        let mut b = a.clone();
        b.thumbnail = Some(Arc::new((1, 1, vec![0; 4])));
        assert_ne!(a, b);
        let mut c = b.clone();
        c.thumbnail = Some(Arc::new((1, 1, vec![255; 4])));
        assert_eq!(b, c);
        c.thumbnail_revision += 1;
        assert_ne!(b, c);
        assert!(!format!("{b:?}").contains("255"));
    }
}
