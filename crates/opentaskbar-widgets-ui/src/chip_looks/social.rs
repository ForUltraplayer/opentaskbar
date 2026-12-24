//! Look data of the live stream and follower count widgets, read from the caches of their
//! original chips.

use super::*;
use opentaskbar_ui::chip_look::next_milestone;
use std::time::{Duration, Instant};
use telemetry::{SocialFollowerPlatform, SocialFollowerStats, SocialWidgetSnapshot, YouTubeStats};

/// Age at which a live state is marked as old. It changes faster than a follower count.
const STREAM_STALE_AFTER: Duration = Duration::from_mins(15);
const AUDIENCE_STALE_AFTER: Duration = Duration::from_mins(30);

/// Platform of a stream widget with its localization keys.
struct StreamPlatform {
    icon: IslandDevIcon,
    name: &'static str,
    unconfigured: &'static str,
    offline: &'static str,
    /// Takes the number of live channels.
    live_now: loc::Key,
    format: fn(u64) -> String,
}

const TWITCH: StreamPlatform = StreamPlatform {
    icon: IslandDevIcon::Twitch,
    name: "WidgetTwitch",
    unconfigured: "TwitchUnconfigured",
    offline: "TwitchOfflineSection",
    live_now: loc::Key::TwitchLiveNow,
    format: telemetry::format_twitch_count,
};
const KICK: StreamPlatform = StreamPlatform {
    icon: IslandDevIcon::Kick,
    name: "WidgetKick",
    unconfigured: "KickUnconfigured",
    offline: "KickOfflineSection",
    live_now: loc::Key::KickLiveNow,
    format: telemetry::format_kick_count,
};

/// What a stream look needs to know about one watched channel.
struct Channel<'a> {
    name: &'a str,
    live: bool,
    /// `None` when a live channel did not report its viewers.
    viewers: Option<u64>,
}

/// State of a cache apart from its values.
#[derive(Clone, Copy, Default)]
struct Reading {
    known: bool,
    loading: bool,
    /// Localization key of the last failure.
    error: Option<&'static str>,
    fetched: Option<Instant>,
    /// Exact follower count; `None` when the account hides it.
    followers: Option<u64>,
}

impl Reading {
    fn of<T>(snap: &SocialWidgetSnapshot<T>, followers: impl FnOnce(&T) -> Option<u64>) -> Self {
        Self {
            known: snap.data.is_some(),
            loading: snap.loading,
            error: snap.error.map(telemetry::SocialError::status_key),
            fetched: snap.last_fetch,
            followers: snap.data.as_ref().and_then(followers),
        }
    }

    fn stale(self, limit: Duration, now: Instant) -> bool {
        let aged = |at| now.saturating_duration_since(at) >= limit;
        self.error.is_some() || self.fetched.is_some_and(aged)
    }

    /// Chip without values; `missing` names the setup step that is still open.
    fn waiting(self, icon: IslandDevIcon, missing: Option<&'static str>) -> ChipLookData {
        let loading = missing.is_none() && (self.loading || self.error.is_none());
        let status = missing.or(self.error).unwrap_or("AiUsageStatusLoading");
        ChipLookData::Waiting {
            icon,
            placeholder: developer::placeholder(loading),
            status: loc::t(status).to_owned(),
        }
    }
}

impl WidgetRuntime {
    pub(super) fn stream_look_data(
        &self,
        id: &str,
        settings: &DockSettings,
    ) -> Option<ChipLookData> {
        const FAILED: &str = "SystemDataUnavailable";
        let now = Instant::now();
        if canonical_widget_id(id) == "kick" {
            let watched = kick_channels(settings);
            let cache = self.kick.lock().ok()?;
            let channels = cache.channels.iter().map(|channel| {
                let viewers = (!channel.viewers_unknown).then_some(channel.viewers);
                let read = Channel {
                    name: &channel.display_name,
                    live: channel.is_live,
                    viewers,
                };
                (channel.slug.as_str(), read)
            });
            let reading = Reading {
                known: !cache.channels.is_empty(),
                loading: cache.loading,
                error: cache.error.then_some(FAILED),
                fetched: cache.last_fetch,
                followers: None,
            };
            let look = stream_look(&KICK, &watched, channels, reading, now);
            drop(cache);
            return Some(look);
        }
        let watched = twitch_channels(settings);
        let cache = self.twitch.lock().ok()?;
        let channels = cache.channels.iter().map(|channel| {
            let viewers = (!channel.viewers_unknown).then_some(channel.viewers);
            let read = Channel {
                name: &channel.display_name,
                live: channel.is_live,
                viewers,
            };
            (channel.login.as_str(), read)
        });
        let reading = Reading {
            known: !cache.channels.is_empty(),
            loading: cache.loading,
            error: cache.error.then_some(FAILED),
            fetched: cache.last_fetch,
            followers: None,
        };
        let look = stream_look(&TWITCH, &watched, channels, reading, now);
        drop(cache);
        Some(look)
    }

    /// Texts come from the original chip, which read the same snapshot.
    pub(super) fn audience_look_data(&self, base: &WidgetChipSpec) -> Option<ChipLookData> {
        let public = |stats: &YouTubeStats| {
            (!stats.hidden_subscriber_count).then_some(stats.subscriber_count)
        };
        let all = |stats: &SocialFollowerStats| Some(stats.followers);
        let reading = {
            let cache = self.social.lock().ok()?;
            match base {
                WidgetChipSpec::Social { .. } => Reading::of(&cache.youtube, public),
                WidgetChipSpec::SocialFollowers { platform, .. } => match platform {
                    SocialFollowerPlatform::YouTube => Reading::of(&cache.youtube, public),
                    SocialFollowerPlatform::Twitch => Reading::of(&cache.twitch, all),
                    SocialFollowerPlatform::Kick => Reading::of(&cache.kick, all),
                    SocialFollowerPlatform::Instagram => Reading::of(&cache.instagram, all),
                    SocialFollowerPlatform::X => Reading::of(&cache.x, all),
                },
                _ => return None,
            }
        };
        audience_look(base, reading, Instant::now())
    }
}

/// Look of the watched channels. Which channel comes first in the cache depends on who is
/// live, so values are only ever put under a channel's name when no other one could be
/// meant: it is the only one watched or the only one live.
fn stream_look<'a>(
    platform: &StreamPlatform,
    watched: &[String],
    channels: impl Iterator<Item = (&'a str, Channel<'a>)>,
    reading: Reading,
    now: Instant,
) -> ChipLookData {
    if watched.is_empty() {
        return reading.waiting(platform.icon, Some(platform.unconfigured));
    }
    let channels: Vec<_> = channels
        .filter(|(login, _)| watched.iter().any(|name| name == login))
        .map(|(_, channel)| channel)
        .collect();
    if channels.is_empty() {
        return reading.waiting(platform.icon, None);
    }
    let live = || channels.iter().filter(|channel| channel.live);
    let count = live().count();
    let named = match count {
        _ if watched.len() == 1 => channels.first(),
        1 => live().next(),
        _ => None,
    };
    let viewers = if count == 0 {
        None
    } else {
        live().map(|channel| channel.viewers).sum::<Option<u64>>()
    };
    ChipLookData::Stream {
        icon: platform.icon,
        name: named
            .map_or_else(|| loc::t(platform.name), |channel| channel.name)
            .to_owned(),
        status: match count {
            0 => loc::t(platform.offline).to_owned(),
            1 => loc::t(loc::Key::MediaLive).to_owned(),
            count => loc::t(platform.live_now.arg(&count.to_string())),
        },
        live: count > 0,
        count: count.to_string(),
        viewers: viewers.map(platform.format),
        stale: reading.stale(STREAM_STALE_AFTER, now),
    }
}

/// Look of the count on an original YouTube or follower chip.
fn audience_look(base: &WidgetChipSpec, reading: Reading, now: Instant) -> Option<ChipLookData> {
    let (icon, name, count, label, following, configured) = match base {
        WidgetChipSpec::Social {
            label,
            value_text,
            configured,
            ..
        } => (
            IslandDevIcon::YouTube,
            label,
            value_text,
            loc::t(loc::Key::SocialSubscriberShort),
            None,
            *configured,
        ),
        WidgetChipSpec::SocialFollowers {
            platform,
            handle,
            primary_count,
            primary_label,
            secondary_count,
            secondary_label,
            configured,
            ..
        } => (
            match platform {
                SocialFollowerPlatform::YouTube => IslandDevIcon::YouTube,
                SocialFollowerPlatform::Twitch => IslandDevIcon::Twitch,
                SocialFollowerPlatform::Kick => IslandDevIcon::Kick,
                SocialFollowerPlatform::Instagram => IslandDevIcon::Instagram,
                SocialFollowerPlatform::X => IslandDevIcon::X,
            },
            handle,
            primary_count,
            primary_label.as_str(),
            secondary_count.clone().zip(secondary_label.clone()),
            *configured,
        ),
        _ => return None,
    };
    if !configured {
        return Some(reading.waiting(icon, Some("SocialStatusConfigure")));
    }
    if !reading.known {
        return Some(reading.waiting(icon, None));
    }
    // Written like the count itself.
    let compact = |goal| match base {
        WidgetChipSpec::Social { .. } => telemetry::format_social_compact_count(goal),
        _ => telemetry::format_social_compact_count_for_locale(goal, loc::language()),
    };
    Some(ChipLookData::Audience {
        icon,
        name: name.clone(),
        count: count.clone(),
        label: label.to_owned(),
        following,
        goal: reading.followers.map(|followers| {
            let goal = next_milestone(followers);
            let share = permille((followers as f64 / goal as f64) as f32);
            (compact(goal), share)
        }),
        stale: reading.stale(AUDIENCE_STALE_AFTER, now),
    })
}

/// Fills a stream or follower chip without data with sample values for a settings preview.
pub(super) fn fill_sample(spec: &mut WidgetChipSpec) {
    const SUBSCRIBERS: u64 = 134_500;
    let WidgetChipSpec::Styled {
        base,
        data: data @ ChipLookData::Waiting { .. },
        ..
    } = spec
    else {
        return;
    };
    let now = Instant::now();
    let stream = |platform: &StreamPlatform, name: &str, viewers| {
        let channel = Channel {
            name,
            live: true,
            viewers: Some(viewers),
        };
        let channels = std::iter::once((name, channel));
        stream_look(
            platform,
            &[name.to_owned()],
            channels,
            Reading::default(),
            now,
        )
    };
    let known = |followers| Reading {
        known: true,
        followers: Some(followers),
        ..Reading::default()
    };
    let sample = match &**base {
        WidgetChipSpec::Twitch { .. } => Some(stream(&TWITCH, "denizplays", 2_418)),
        WidgetChipSpec::Kick { .. } => Some(stream(&KICK, "eceatolye", 384)),
        WidgetChipSpec::Social { .. } => {
            let mut base = (**base).clone();
            if let WidgetChipSpec::Social {
                label,
                value_text,
                configured,
                ..
            } = &mut base
            {
                "Kent Arşivi".clone_into(label);
                *value_text = telemetry::format_social_compact_count(SUBSCRIBERS);
                *configured = true;
            }
            audience_look(&base, known(SUBSCRIBERS), now)
        }
        WidgetChipSpec::SocialFollowers { .. } => {
            let mut base = (**base).clone();
            let mut total = 0;
            if let WidgetChipSpec::SocialFollowers {
                platform,
                handle,
                primary_count,
                secondary_count,
                configured,
                ..
            } = &mut base
            {
                let (name, followers, following) = match platform {
                    SocialFollowerPlatform::Twitch => ("@denizplays", 48_240, 0),
                    SocialFollowerPlatform::Kick => ("@eceatolye", 12_680, 0),
                    SocialFollowerPlatform::YouTube => ("@kentarsivi", SUBSCRIBERS, 0),
                    SocialFollowerPlatform::Instagram => ("@arda.dev", 18_940, 312),
                    SocialFollowerPlatform::X => ("@kspinf", 6_890, 248),
                };
                let format = |count| {
                    telemetry::format_social_compact_count_for_locale(count, loc::language())
                };
                if handle.is_empty() {
                    name.clone_into(handle);
                }
                total = followers;
                *primary_count = format(followers);
                if let Some(count) = secondary_count {
                    *count = format(following);
                }
                *configured = true;
            }
            audience_look(&base, known(total), now)
        }
        _ => None,
    };
    if let Some(sample) = sample {
        *data = sample;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use telemetry::{KickChannelStatus, TwitchChannelStatus};

    fn watching(names: &[&str]) -> DockSettings {
        let mut settings = DockSettings::default();
        for key in [TWITCH_CHANNELS_SETTING, KICK_CHANNELS_SETTING] {
            set_setting(&mut settings, key, serde_json::json!(names));
        }
        for id in ["twitch", "kick"] {
            settings.set_chip_look(id, ChipLook::Stacked);
        }
        settings
    }

    fn look(runtime: &WidgetRuntime, id: &str, settings: &DockSettings) -> ChipLookData {
        match runtime.chip_spec(id, settings, true) {
            WidgetChipSpec::Styled { data, .. } => data,
            other => panic!("{id}: {other:?}"),
        }
    }

    #[derive(Clone, Copy)]
    enum Air {
        Off,
        /// On air with this many viewers; `None` when the count is unreported.
        On(Option<u64>),
    }
    use Air::{Off, On};

    /// Puts the same channels in both caches.
    fn air(runtime: &WidgetRuntime, channels: &[(&str, Air)]) {
        let mut twitch = runtime.twitch.lock().expect("twitch");
        let mut kick = runtime.kick.lock().expect("kick");
        twitch.channels.clear();
        kick.channels.clear();
        for &(name, live) in channels {
            let (is_live, viewers, viewers_unknown) = match live {
                Off => (false, 0, false),
                On(viewers) => (true, viewers.unwrap_or(0), viewers.is_none()),
            };
            twitch.channels.push(TwitchChannelStatus {
                login: name.into(),
                display_name: name.to_uppercase(),
                is_live,
                viewers,
                viewers_unknown,
                ..TwitchChannelStatus::default()
            });
            kick.channels.push(KickChannelStatus {
                slug: name.into(),
                display_name: name.to_uppercase(),
                is_live,
                viewers,
                viewers_unknown,
                ..KickChannelStatus::default()
            });
        }
        telemetry::sort_twitch_live_first(&mut twitch.channels);
        drop(twitch);
        telemetry::sort_kick_live_first(&mut kick.channels);
    }

    fn stream(data: ChipLookData) -> (String, String, String, Option<String>) {
        match data {
            ChipLookData::Stream {
                name,
                status,
                live,
                count,
                viewers,
                ..
            } => {
                assert_eq!(live, count != "0");
                (name, status, count, viewers)
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn one_channel_tells_live_offline_and_unreported_viewers_apart() {
        let settings = watching(&["deniz"]);
        let runtime = WidgetRuntime::with_settings(&settings);
        let live = loc::t(loc::Key::MediaLive);
        for (id, offline) in [
            ("twitch", loc::t(loc::Key::TwitchOfflineSection)),
            ("kick", loc::t(loc::Key::KickOfflineSection)),
        ] {
            for (state, status, count, viewers) in [
                (Off, offline, "0", None),
                (On(Some(0)), live, "1", Some("0")),
                (On(Some(384)), live, "1", Some("384")),
                (On(None), live, "1", None),
            ] {
                air(&runtime, &[("deniz", state)]);
                assert_eq!(
                    stream(look(&runtime, id, &settings)),
                    (
                        "DENIZ".to_owned(),
                        status.to_owned(),
                        count.to_owned(),
                        viewers.map(str::to_owned)
                    ),
                    "{id}"
                );
            }
        }
    }

    #[test]
    fn several_live_channels_are_counted_instead_of_naming_the_first() {
        let settings = watching(&["ada", "deniz", "ece"]);
        let runtime = WidgetRuntime::with_settings(&settings);
        for (id, platform, live_now) in [
            ("twitch", loc::Key::WidgetTwitch, loc::Key::TwitchLiveNow),
            ("kick", loc::Key::WidgetKick, loc::Key::KickLiveNow),
        ] {
            let platform = loc::t(platform);
            let read = |channels: &[(&str, Air)]| {
                air(&runtime, channels);
                stream(look(&runtime, id, &settings))
            };
            let none = read(&[("ada", Off), ("deniz", Off), ("ece", Off)]);
            assert_eq!((none.0.as_str(), none.2.as_str()), (platform, "0"));
            let one = read(&[("ada", Off), ("deniz", On(Some(7))), ("ece", Off)]);
            assert_eq!((one.0.as_str(), one.3.as_deref()), ("DENIZ", Some("7")));
            // The order of the cache changes with the viewers, the chip does not.
            for viewers in [(100, 200), (200, 100)] {
                let two = read(&[
                    ("ada", On(Some(viewers.0))),
                    ("deniz", Off),
                    ("ece", On(Some(viewers.1))),
                ]);
                assert_eq!(two.0, platform);
                assert_eq!(two.1, loc::t(live_now.arg("2")));
                assert_eq!((two.2.as_str(), two.3.as_deref()), ("2", Some("300")));
            }
            let partial = read(&[("ada", On(Some(5))), ("ece", On(None))]);
            assert_eq!(partial.3, None, "a partial sum is not a reading");
        }
        assert_eq!(
            settings.chip_looks.keys().collect::<Vec<_>>(),
            ["Kick", "Twitch"],
            "the look belongs to the widget, whoever is live"
        );
    }

    #[test]
    fn missing_loading_and_failed_channels_say_so() {
        let waiting = |runtime: &WidgetRuntime, id: &str, settings: &DockSettings| match look(
            runtime, id, settings,
        ) {
            ChipLookData::Waiting {
                placeholder,
                status,
                ..
            } => (placeholder, status),
            other => panic!("{id}: {other:?}"),
        };
        let expected = |mark: &str, key: loc::Key| (mark.to_owned(), loc::t(key).to_owned());
        for (id, unconfigured) in [
            ("twitch", loc::Key::TwitchUnconfigured),
            ("kick", loc::Key::KickUnconfigured),
        ] {
            let settings = watching(&["deniz"]);
            let runtime = WidgetRuntime::with_settings(&settings);
            assert_eq!(
                waiting(&runtime, id, &watching(&[])),
                expected("—", unconfigured)
            );
            assert_eq!(
                waiting(&runtime, id, &settings),
                expected("…", loc::Key::AiUsageStatusLoading)
            );
            runtime.twitch.lock().expect("twitch").error = true;
            runtime.kick.lock().expect("kick").error = true;
            assert_eq!(
                waiting(&runtime, id, &settings),
                expected("—", loc::Key::SystemDataUnavailable)
            );
            // Channels of an older list are not the watched ones.
            air(&runtime, &[("someone_else", On(Some(9)))]);
            assert_eq!(waiting(&runtime, id, &settings).0, "—", "{id}");
            air(&runtime, &[("deniz", On(Some(9)))]);
            assert!(matches!(
                look(&runtime, id, &settings),
                ChipLookData::Stream { stale: true, .. }
            ));
        }
    }

    fn followers(following: Option<u64>, count: u64) -> SocialWidgetSnapshot<SocialFollowerStats> {
        SocialWidgetSnapshot {
            data: Some(SocialFollowerStats {
                followers: count,
                following,
                ..SocialFollowerStats::default()
            }),
            ..SocialWidgetSnapshot::default()
        }
    }

    #[test]
    fn follower_looks_read_their_own_platform_and_keep_real_zeros() {
        let mut settings = DockSettings {
            social_twitch_handle: "deniz".into(),
            social_kick_handle: "ece".into(),
            ..DockSettings::default()
        };
        for id in ["social_twitch", "social_kick"] {
            settings.set_chip_look(id, ChipLook::Badge);
        }
        let runtime = WidgetRuntime::with_settings(&settings);
        assert!(matches!(
            look(&runtime, "social_twitch", &settings),
            ChipLookData::Waiting { placeholder, .. } if placeholder == "…"
        ));
        {
            let mut cache = runtime.social.lock().expect("social");
            cache.twitch = followers(None, 0);
            cache.kick = followers(None, 950);
            cache.kick.error = Some(telemetry::SocialError::Network);
        }
        let read = |id: &str| match look(&runtime, id, &settings) {
            ChipLookData::Audience {
                name,
                count,
                following: None,
                goal: Some(goal),
                stale,
                ..
            } => (name, count, goal, stale),
            other => panic!("{id}: {other:?}"),
        };
        assert_eq!(
            read("social_twitch"),
            (
                "@deniz".to_owned(),
                "0".to_owned(),
                ("10".to_owned(), 0),
                false
            )
        );
        assert_eq!(
            read("social_kick"),
            (
                "@ece".to_owned(),
                "950".to_owned(),
                (
                    telemetry::format_social_compact_count_for_locale(1_000, loc::language()),
                    950
                ),
                true
            )
        );
        settings.social_kick_handle.clear();
        assert!(matches!(
            look(&runtime, "social_kick", &settings),
            ChipLookData::Waiting { status, .. }
                if status == loc::t(loc::Key::SocialStatusConfigure)
        ));
    }

    #[test]
    fn hidden_subscribers_and_unknown_following_are_a_dash() {
        let settings = DockSettings::default();
        let runtime = WidgetRuntime::with_settings(&settings);
        let now = Instant::now();
        let known = Reading {
            known: true,
            fetched: Some(now),
            ..Reading::default()
        };
        for (hidden, count, expected) in [(true, 134_500, "—"), (false, 0, "0")] {
            runtime.social.lock().expect("social").youtube.data = Some(YouTubeStats {
                title: "Kent".into(),
                subscriber_count: count,
                hidden_subscriber_count: hidden,
                ..YouTubeStats::default()
            });
            // Configured without a stored key, so no real account is involved.
            let base = runtime.youtube_chip(true, "@kent", true);
            assert!(matches!(
                audience_look(&base, known, now),
                Some(ChipLookData::Audience { name, count, following: None, stale: false, .. })
                    if name == "Kent" && count == expected
            ));
            assert!(matches!(
                audience_look(&base, known, now + AUDIENCE_STALE_AFTER),
                Some(ChipLookData::Audience { stale: true, .. })
            ));
        }
        for (following, expected) in [(None, "—"), (Some(0), "0"), (Some(312), "312")] {
            runtime.social.lock().expect("social").instagram = followers(following, 18_940);
            let mut base = runtime.chip_spec("social_instagram", &settings, true);
            if let WidgetChipSpec::SocialFollowers { configured, .. } = &mut base {
                *configured = true;
            }
            match audience_look(&base, known, now) {
                Some(ChipLookData::Audience {
                    following: Some((count, label)),
                    ..
                }) => {
                    assert_eq!(count, expected);
                    assert_eq!(label, loc::t(loc::Key::SocialFollowingShort));
                }
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn samples_fill_only_chips_without_a_reading() {
        let settings = watching(&["deniz"]);
        let runtime = WidgetRuntime::with_settings(&settings);
        let filled = |id: &str| {
            let mut spec = runtime.chip_spec(id, &settings, true);
            fill_look_sample(&mut spec, id, &settings);
            match spec {
                WidgetChipSpec::Styled { data, .. } => stream(data),
                other => panic!("{id}: {other:?}"),
            }
        };
        assert_eq!(filled("twitch").0, "denizplays");
        assert_eq!(filled("kick").3.as_deref(), Some("384"));
        air(&runtime, &[("deniz", Off)]);
        for id in ["twitch", "kick"] {
            let (name, _, count, viewers) = filled(id);
            assert_eq!((name.as_str(), count.as_str()), ("DENIZ", "0"));
            assert_eq!(viewers, None, "{id}");
        }
    }
}
