#![allow(clippy::cast_lossless)]
use super::*;
use opentaskbar_platform::core_audio::{AppAudioSession as CoreSession, AppAudioSessionState};

// --- Timeline clock parsing / reference parity helpers ---

#[test]
fn cover_art_uses_the_shared_art_folder() {
    assert_eq!(
        art_dir(),
        opentaskbar_core::paths::shared_app_data_dir().join("Art")
    );
    assert_eq!(art_dir().file_name().unwrap(), "Art");
    assert_eq!(
        art_dir().parent(),
        Some(opentaskbar_core::paths::shared_app_data_dir().as_path())
    );
}

#[test]
fn cover_art_lookup_is_shared_within_its_ttl() {
    let cache = Mutex::new(None);
    let now = Instant::now();
    let probes = std::cell::Cell::new(0);
    let probe = || {
        probes.set(probes.get() + 1);
        Some("art/shared.jpg".to_owned())
    };
    assert_eq!(
        cover_art_cached_at(&cache, now, "Title", "Artist", probe),
        Some("art/shared.jpg".to_owned())
    );
    // The media chip, its tooltip and the island details all read the same track.
    assert_eq!(
        cover_art_cached_at(
            &cache,
            now + Duration::from_secs(1),
            "Title",
            "Artist",
            probe
        ),
        Some("art/shared.jpg".to_owned())
    );
    assert_eq!(probes.get(), 1);
}

#[test]
fn cover_art_lookup_misses_when_the_track_identity_changes() {
    let cache = Mutex::new(None);
    let now = Instant::now();
    let probe = |name: &'static str| move || Some(name.to_owned());
    assert_eq!(
        cover_art_cached_at(&cache, now, "Title", "Artist", probe("a.jpg")),
        Some("a.jpg".to_owned())
    );
    // A different title, a different artist, and the original again all miss on the key.
    assert_eq!(
        cover_art_cached_at(&cache, now, "Other", "Artist", probe("b.jpg")),
        Some("b.jpg".to_owned())
    );
    assert_eq!(
        cover_art_cached_at(&cache, now, "Title", "Other", probe("c.jpg")),
        Some("c.jpg".to_owned())
    );
    assert_eq!(
        cover_art_cached_at(&cache, now, "Title", "Artist", probe("d.jpg")),
        Some("d.jpg".to_owned())
    );
}

#[test]
fn cover_art_lookup_expires_after_its_ttl() {
    let cache = Mutex::new(None);
    let now = Instant::now();
    let probes = std::cell::Cell::new(0);
    let probe = || {
        probes.set(probes.get() + 1);
        None
    };
    // A miss is memoized too, but only for the TTL: the art file may appear later.
    assert_eq!(
        cover_art_cached_at(&cache, now, "Title", "Artist", probe),
        None
    );
    assert_eq!(
        cover_art_cached_at(
            &cache,
            now + Duration::from_secs(1),
            "Title",
            "Artist",
            probe
        ),
        None
    );
    assert_eq!(probes.get(), 1);
    assert_eq!(
        cover_art_cached_at(&cache, now + COVER_ART_CACHE_TTL, "Title", "Artist", probe),
        None
    );
    assert_eq!(probes.get(), 2);
}

#[test]
fn media_time_formatting() {
    assert_eq!(format_time(0), "0:00");
    assert_eq!(format_time(65), "1:05");
    assert_eq!(format_time(3661), "1:01:01");
}

#[test]
fn clock_labels_accept_minutes_seconds_and_hours() {
    assert_eq!(parse_clock("0:42"), Some(42.0));
    assert_eq!(parse_clock("1:23"), Some(83.0));
    assert_eq!(parse_clock("1:02:03"), Some(3723.0));
    assert_eq!(parse_clock("95"), Some(95.0));
    assert_eq!(parse_clock("1:99"), None);
    assert_eq!(parse_clock("1:02:99"), None);
    assert_eq!(parse_clock("n/a"), None);
}

#[test]
fn clock_formatting_round_trips() {
    assert_eq!(format_clock(83), "1:23");
    assert_eq!(format_clock(3723), "1:02:03");
    assert_eq!(parse_clock(&format_clock(3723)), Some(3723.0));
}

#[test]
fn seek_ratio_and_position_are_clamped() {
    assert!((progress_ratio(30.0, 120.0) - 0.25).abs() < f32::EPSILON);
    assert_eq!(progress_ratio(10.0, 0.0), 0.0);
    assert_eq!(progress_ratio(200.0, 100.0), 1.0);
    assert_eq!(seek_position(0.5, 200), 100);
    assert_eq!(seek_position(2.0, 100), 100);
    assert_eq!(seek_position(-1.0, 100), 0);
}

#[test]
fn playback_rate_is_clamped_to_a_safe_range() {
    assert_eq!(apply_rate(1.0), 1.0);
    assert_eq!(apply_rate(0.1), 0.25);
    assert_eq!(apply_rate(10.0), 4.0);
    assert_eq!(apply_rate(f64::NAN), 1.0);
}

#[test]
fn stale_samples_expire_after_the_time_to_live() {
    assert!(!is_stale(1000, 1200, 200));
    assert!(is_stale(1000, 1201, 200));
    assert!(!is_stale(2000, 1000, 200));
}

// --- LibreWolf UIA parser ---

#[test]
fn librewolf_timeline_extracts_title_and_progress() {
    let dump = "music.youtube.com|Bohemian Rhapsody|1:23 / 4:56|slider";
    let (title, position, duration) = parse_uia_dump(dump).expect("LibreWolf timeline must parse");
    assert_eq!(title, "Bohemian Rhapsody");
    assert_eq!(position, 83.0);
    assert_eq!(duration, 296.0);
    assert!((progress_ratio(position, duration) - 83.0 / 296.0).abs() < 0.001);
}

#[test]
fn librewolf_parser_rejects_foreign_sites_and_bad_labels() {
    assert!(parse_uia_dump("youtube.com|Song|1:00 / 2:00|slider").is_none());
    assert!(parse_uia_dump("music.youtube.com|Song|bad / 2:00|slider").is_none());
    assert!(parse_uia_dump("music.youtube.com|Song").is_none());
}

#[test]
fn only_exact_youtube_music_origin_uses_named_progress_bar() {
    assert_eq!(
        url_host("https://music.youtube.com/watch"),
        Some("music.youtube.com")
    );
    assert_eq!(
        url_host("https://music.youtube.com.example/watch"),
        Some("music.youtube.com.example")
    );
    assert_eq!(
        matches_document(
            "https://music.youtube.com.example/watch",
            "Artist | Track",
            "Track"
        ),
        Some(false)
    );
    assert!(url_host("https://music.youtube.com:444/watch").is_none());
    assert!(url_host("http://music.youtube.com/watch").is_none());
    assert_eq!(
        matches_document("https://music.youtube.com/watch", "Artist | Track", "Track"),
        Some(true)
    );
    assert_eq!(
        matches_document(
            "https://music.youtube.com/watch",
            "Different track",
            "Expected track"
        ),
        None
    );
    assert_eq!(
        matches_document("https://example.com/watch", "Artist | Track", "Track"),
        Some(false)
    );
}

#[test]
fn browser_range_and_clock_range_validation() {
    assert_eq!(read_range(0.0, 294.0, 281.0), Some((281.0, 294.0)));
    assert_eq!(read_range(0.0, 0.0, 0.0), None);
    assert_eq!(read_range(0.0, f64::INFINITY, 20.0), None);
    assert_eq!(read_range(0.0, 60.0, 70.0), None);
    assert_eq!(
        read_clock_range(0.0, 32.835, 10.62, "0:10 / 0:32"),
        read_range(0.0, 32.835, 10.62)
    );
    assert_eq!(
        read_clock_range(0.0, 64800.0, 12400.0, "0:12 / 1:04"),
        read_range(0.0, 64.8, 12.4)
    );
    assert_eq!(read_clock_range(0.0, 100.0, 38.0, "38%"), None);
    assert_eq!(read_clock_range(0.0, 30.0, 10.0, "0:27 / 0:30"), None);
    assert_eq!(
        librewolf_timeline_from_uia(
            "https://music.youtube.com/watch",
            "Artist | Track",
            "Track",
            "4:41 / 4:56"
        ),
        Some((281.0, 296.0))
    );
    assert_eq!(
        librewolf_timeline_from_uia(
            "https://example.com/watch",
            "Artist | Track",
            "Track",
            "4:41 / 4:56"
        ),
        None
    );
}

// --- MediaTimeline / confirm_seek: port of MediaVolumeChecks.cs:90-123 ---

fn sample(
    identity: &str,
    start: f64,
    end: f64,
    position: f64,
    updated: Option<f64>,
) -> TimelineSample {
    TimelineSample {
        identity: identity.to_owned(),
        start_secs: start,
        end_secs: end,
        position_secs: position,
        updated_at: updated,
    }
}

#[test]
fn timeline_anchors_and_rate_changes_like_reference() {
    let mut timeline = MediaTimeline::default();
    let unstamped = sample("song", 0.0, 60.0, 0.0, None);
    timeline.update(unstamped.clone(), 1.0, 0.0, 0.0);
    assert_eq!(
        timeline.position_at(0.0),
        0.0,
        "an unstamped timeline must not jump to the end"
    );
    timeline.update(unstamped.clone(), 1.0, 8.0, 8.0);
    assert_eq!(
        timeline.position_at(8.0),
        8.0,
        "polling the same timeline must not restart the clock"
    );
    timeline.update(unstamped.clone(), 0.0, 9.0, 9.0);
    assert_eq!(
        timeline.position_at(20.0),
        9.0,
        "pausing must freeze the last estimated position"
    );
    timeline.update(unstamped.clone(), 2.0, 20.0, 20.0);
    assert_eq!(
        timeline.position_at(22.0),
        13.0,
        "resume must exclude paused time and respect rate"
    );
    confirm_seek(&mut timeline, 40.0, 22.0);
    timeline.update(unstamped.clone(), 2.0, 24.0, 24.0);
    assert_eq!(
        timeline.position_at(24.0),
        44.0,
        "a confirmed seek must survive a repeated old sample"
    );
    assert_eq!(
        timeline.position_at(40.0),
        60.0,
        "progress must stop at the end of the item"
    );
}

#[test]
fn timeline_new_item_stale_and_future_timestamps() {
    let mut timeline = MediaTimeline::default();
    timeline.update(sample("first", 0.0, 60.0, 0.0, None), 1.0, 0.0, 0.0);
    let next = sample("second", 5.0, 30.0, 5.0, Some(41.0));
    timeline.update(next.clone(), 1.0, 43.0, 43.0);
    assert_eq!(timeline.duration(), 25.0);
    assert_eq!(
        timeline.position_at(43.0),
        2.0,
        "a new item starts from its own timestamp"
    );
    timeline.update(
        sample("second", 5.0, 30.0, 12.0, Some(-3600.0)),
        1.0,
        44.0,
        44.0,
    );
    assert_eq!(
        timeline.position_at(44.0),
        7.0,
        "a stale provider timestamp must not jump to the end"
    );
    timeline.update(
        sample("second", 5.0, 30.0, 25.0, Some(35.0)),
        1.0,
        45.0,
        45.0,
    );
    assert_eq!(
        timeline.position_at(45.0),
        20.0,
        "a future timestamp must not fake completion"
    );
    timeline.update(sample("second", 5.0, 5.0, 0.0, Some(46.0)), 0.0, 46.0, 46.0);
    assert_eq!(
        timeline.duration(),
        0.0,
        "duration 0 clears the previous item"
    );
    assert_eq!(timeline.position_at(46.0), 0.0);
}

#[test]
fn timeline_clamps_playback_at_end_instead_of_dropping_to_zero() {
    let mut timeline = MediaTimeline::default();
    // Track anchored at 0.0 with duration 100.0; playback runs past 100.0s and repeats same sample.
    let s = sample("ending", 0.0, 100.0, 0.0, Some(0.0));
    timeline.update(s.clone(), 1.0, 0.0, 0.0);
    timeline.update(s, 1.0, 101.5, 101.5);
    assert_eq!(timeline.position_at(101.5), 100.0);
}

#[test]
fn timeline_from_snapshot_preserves_pre_epoch_updated_at() {
    let now = Instant::now();
    let started_before_epoch = now.checked_sub(Duration::from_secs(30));
    if let Some(before) = started_before_epoch {
        let snap = MediaSessionSnapshot {
            title: "PreLaunch".into(),
            source_app_id: "Spotify.exe".into(),
            session_id: "Spotify.exe".into(),
            playing: true,
            position_secs_f64: 0.0,
            duration_secs_f64: 200.0,
            timeline_status: TimelineStatus::Ready,
            timeline_updated_at: Some(before),
            ..Default::default()
        };
        let s = timeline_from_snapshot(&snap, now);
        assert!(
            s.updated_at.is_some_and(|u| (u + 30.0).abs() < 0.05),
            "expected ~-30.0s offset, got {:?}",
            s.updated_at
        );
    }
}

#[test]
fn confirm_seek_rejects_stale_smtc_echo() {
    let mut timeline = MediaTimeline::default();
    let snapshot = sample("song", 0.0, 100.0, 0.0, Some(0.0));
    timeline.update(snapshot.clone(), 1.0, 0.0, 0.0);
    confirm_seek(&mut timeline, 40.0, 10.0);
    assert_eq!(timeline.position_at(10.0), 40.0);
    // Provider still reports the pre-seek position within the hold window,
    // and keeps echoing it on several consecutive ticks.
    for tick in 0..3 {
        let now = 11.0 + tick as f64 * 0.25;
        timeline.update(snapshot.clone(), 1.0, now, now);
        assert_eq!(
            timeline.position_at(now),
            40.0 + now - 10.0,
            "stale echo must not rewind the seek"
        );
    }
    // Real progress from the same item is accepted immediately afterwards.
    let progressed = sample("song", 0.0, 100.0, 44.0, Some(44.0));
    timeline.update(progressed.clone(), 1.0, 14.0, 14.0);
    assert_eq!(
        timeline.position_at(14.0),
        44.0,
        "real progress after a stale echo must not be treated as 'same'"
    );
    // A genuinely different item is accepted even inside the hold window.
    timeline.update(sample("other", 0.0, 100.0, 0.0, None), 1.0, 15.0, 15.0);
    assert_eq!(timeline.position_at(15.0), 0.0);
}

#[test]
fn pause_and_zero_duration_are_stable() {
    let mut timeline = MediaTimeline::default();
    let item = sample("song", 0.0, 120.0, 60.0, Some(0.0));
    timeline.update(item.clone(), 0.0, 0.0, 0.0);
    timeline.update(item.clone(), 0.0, 10.0, 10.0);
    assert_eq!(
        timeline.position_at(30.0),
        60.0,
        "rate 0 must freeze progress"
    );
    assert_eq!(timeline.rate(), 0.0);
    timeline.update(sample("song", 0.0, 0.0, 0.0, None), 1.0, 31.0, 31.0);
    assert_eq!(timeline.duration(), 0.0);
    assert_eq!(timeline.position_at(31.0), 0.0);
}

#[test]
fn snapshot_to_timeline_is_stable_across_frames() {
    let mut snap = MediaSessionSnapshot {
        title: "Song".into(),
        artist: "Artist".into(),
        playing: true,
        position_secs: 12,
        duration_secs: 100,
        ..Default::default()
    };
    let epoch = Instant::now();
    snap.timeline_updated_at = Some(epoch + std::time::Duration::from_millis(500));
    let first = timeline_from_snapshot(&snap, epoch);
    let second = timeline_from_snapshot(&snap, epoch);
    assert_eq!(
        first, second,
        "the same SMTC fetch must produce the same sample"
    );
    assert_eq!(first.updated_at, Some(0.5));
    assert_eq!(first.identity, snap.session_identity());
}

#[test]
fn repeated_frozen_smtc_poll_does_not_rewind_timeline() {
    let epoch = Instant::now();
    let mut cache = MediaSessionSnapshot::default();
    let make_poll = || MediaSessionSnapshot {
        title: "Track".into(),
        artist: "Artist".into(),
        source_app_id: "Spotify.exe".into(),
        playing: true,
        position_secs: 10,
        duration_secs: 200,
        timeline_updated_100ns: Some(133_000_000_000_000_000),
        timeline_updated_at: Some(epoch + Duration::from_secs(1)),
        ..Default::default()
    };

    cache.publish(make_poll());
    let mut timeline = MediaTimeline::default();
    let first = timeline_from_snapshot(&cache, epoch);
    timeline.update(first, 1.0, 1.0, 1.0);
    assert!((timeline.position_at(6.0) - 15.0).abs() < 0.01);

    // Simulate a later SMTC poll returning the exact same frozen position & LastUpdatedTime.
    let mut second_poll = make_poll();
    second_poll.timeline_updated_at = Some(epoch + Duration::from_secs(6));
    cache.publish(second_poll);
    let second = timeline_from_snapshot(&cache, epoch);
    timeline.update(second, 1.0, 6.0, 6.0);
    assert!(
        (timeline.position_at(9.0) - 18.0).abs() < 0.01,
        "unchanged SMTC timeline must keep advancing instead of rewinding to 10s"
    );
}

#[test]
fn timeline_rejects_stale_zero_but_accepts_a_newer_seek_to_zero() {
    let mut timeline = MediaTimeline::default();
    let initial = TimelineSample {
        identity: "Spotify.exe\u{1f}s1\u{1f}Song\u{1f}Artist".into(),
        start_secs: 0.0,
        end_secs: 200.0,
        position_secs: 40.0,
        updated_at: Some(10.0),
    };
    timeline.update(initial.clone(), 0.0, 10.0, 10.0);

    timeline.update(
        TimelineSample {
            position_secs: 0.0,
            ..initial.clone()
        },
        0.0,
        11.0,
        11.0,
    );
    assert_eq!(timeline.position_at(11.0), 40.0);

    timeline.update(
        TimelineSample {
            position_secs: 0.0,
            updated_at: Some(11.0),
            ..initial
        },
        0.0,
        12.0,
        12.0,
    );
    assert_eq!(timeline.position_at(12.0), 0.0);
}

// --- Existing helpers ---

#[test]
fn seek_ratio_clamps() {
    assert_eq!(seek_ratio(30, 120), 0.25);
    assert_eq!(seek_ratio(10, 0), 0.0);
    assert_eq!(seek_ratio(200, 100), 1.0);
}

#[test]
fn playing_glyph_switches() {
    assert_eq!(playing_glyph(true), "\u{E769}");
    assert_eq!(playing_glyph(false), "\u{E768}");
}

#[test]
fn wheel_remainder_accumulates() {
    let mut rem = 0;
    assert_eq!(volume_from_wheel(50, 5, &mut rem), 50);
    assert_eq!(rem, 5);
    assert_eq!(volume_from_wheel(50, 7, &mut rem), 51);
    assert_eq!(rem, 0);
}

#[test]
fn details_from_snapshot() {
    let snap = MediaSessionSnapshot {
        title: "Song".into(),
        artist: "Artist".into(),
        playing: true,
        position_secs: 10,
        duration_secs: 100,
        ..Default::default()
    };
    let d = get_details(&snap, 42, false);
    assert_eq!(d.title, "Song");
    assert!(d.playing);
    assert_eq!(d.volume, 42);
}

#[test]
fn ws4_session_adapter_maps_real_core_type() {
    let core = CoreSession {
        process_id: 4242,
        name: r"C:\Apps\spotify.exe".to_owned(),
        app_user_model_id: None,
        window_app_user_model_id: None,
        state: AppAudioSessionState::Active,
        volume: 0.73,
        muted: false,
    };
    let mapped = session_from_core(&core);
    assert_eq!(mapped.session_id, "4242:spotify");
    assert_eq!(mapped.volume, 73);
    assert!(!mapped.muted);
}

#[test]
fn waveform_bars_are_zero_when_not_playing_and_bounded_when_playing() {
    assert_eq!(sample_audio_waveform_bars(false), [0, 0, 0, 0]);
    assert_eq!(waveform_bars_from_peak(0.0, 1.5), [0, 0, 0, 0]);
    assert_eq!(waveform_bars_from_peak(f32::NAN, 1.5), [0, 0, 0, 0]);
    let bars = waveform_bars_from_peak(0.65, 2.0);
    assert!(bars.iter().all(|&b| b > 0 && b <= 100));
    let max_bars = waveform_bars_from_peak(1.0, 0.25);
    assert!(max_bars.iter().all(|&b| b <= 100));
}

#[test]
fn utf16_librewolf_matcher_matches_exact_stem_without_allocating() {
    let wide = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
    assert!(utf16_is_librewolf(&wide(
        r"C:\Program Files\LibreWolf\librewolf.exe"
    )));
    assert!(utf16_is_librewolf(&wide(r"C:/Apps/LIBREWOLF.EXE")));
    assert!(utf16_is_librewolf(&wide("librewolf")));
    assert!(!utf16_is_librewolf(&wide(r"C:\Apps\not-librewolf.exe")));
    assert!(!utf16_is_librewolf(&wide(r"C:\Apps\firefox.exe")));
}

#[test]
fn fractional_progress_and_playback_rates_advance_and_clamp_accurately() {
    let epoch = Instant::now();
    for (rate_opt, expected_pos) in [
        (Some(0.5), 10.75),
        (Some(1.0), 11.5),
        (Some(1.5), 12.25),
        (Some(2.0), 13.0),
        (None, 11.5),
    ] {
        let snap = MediaSessionSnapshot {
            title: "Song".into(),
            artist: "Artist".into(),
            source_app_id: "Spotify.exe".into(),
            session_id: "Spotify.exe#1".into(),
            playing: true,
            position_secs_f64: 10.0,
            duration_secs_f64: 20.0,
            playback_rate: rate_opt,
            timeline_status: crate::telemetry::TimelineStatus::Ready,
            timeline_updated_at: Some(epoch + Duration::from_secs(1)),
            ..Default::default()
        };
        let mut tl = MediaTimeline::default();
        tl.update(
            timeline_from_snapshot(&snap, epoch),
            snap.effective_playback_rate(),
            1.0,
            1.0,
        );
        let pos = displayed_position_secs_f64(&tl, &snap, 2.5);
        assert!(
            (pos - expected_pos).abs() < 1e-6,
            "rate={rate_opt:?}: expected {expected_pos}, got {pos}"
        );
        // Never overshoots track duration.
        assert_eq!(displayed_position_secs_f64(&tl, &snap, 999.0), 20.0);
    }
}

#[test]
fn seek_hold_applies_pause_and_rate_changes_while_rejecting_stale_and_out_of_order_samples() {
    let mut tl = MediaTimeline::default();
    let s1 = TimelineSample {
        identity: "Spotify.exe\u{1f}s1\u{1f}Song\u{1f}Artist".into(),
        start_secs: 0.0,
        end_secs: 200.0,
        position_secs: 20.0,
        updated_at: Some(10.0),
    };
    tl.update(s1.clone(), 1.0, 10.0, 10.0);
    tl.confirm_seek(120.0, 11.0);

    // Stale pre-seek echo arrives during the 1.5s hold with a Pause transition (rate = 0.0):
    // position must stay anchored at 120.5s, AND the pause (rate = 0.0) must be applied.
    let stale_pause = TimelineSample {
        position_secs: 21.0,
        updated_at: Some(11.5),
        ..s1.clone()
    };
    tl.update(stale_pause, 0.0, 11.5, 11.5);
    assert_eq!(tl.rate(), 0.0);
    assert!((tl.position_at(11.5) - 120.5).abs() < 1e-6);
    assert!((tl.position_at(15.0) - 120.5).abs() < 1e-6);

    // A second valid seek backward during/after hold is accepted immediately.
    tl.confirm_seek(40.0, 15.0);
    assert!((tl.position_at(15.0) - 40.0).abs() < 1e-6);

    // Out-of-order sample with older `updated_at` must not rewind the timeline.
    let current = TimelineSample {
        position_secs: 45.0,
        updated_at: Some(20.0),
        ..s1.clone()
    };
    tl.update(current, 1.0, 20.0, 20.0);
    let delayed_older = TimelineSample {
        position_secs: 30.0,
        updated_at: Some(18.0),
        ..s1
    };
    tl.update(delayed_older, 1.0, 21.0, 21.0);
    assert!((tl.position_at(21.0) - 46.0).abs() < 1e-6);
}

#[test]
fn identical_title_in_different_sources_does_not_leak_timeline_or_seek_hold() {
    let epoch = Instant::now();
    let spotify = MediaSessionSnapshot {
        title: "Same Song".into(),
        artist: "Same Artist".into(),
        source_app_id: "Spotify.exe".into(),
        session_id: "Spotify.exe#1".into(),
        playing: true,
        position_secs_f64: 90.0,
        duration_secs_f64: 180.0,
        timeline_status: crate::telemetry::TimelineStatus::Ready,
        ..Default::default()
    };
    let chrome = MediaSessionSnapshot {
        source_app_id: "chrome.exe".into(),
        session_id: "chrome.exe#2".into(),
        position_secs_f64: 5.5,
        ..spotify.clone()
    };
    let mut tl = MediaTimeline::default();
    tl.update(timeline_from_snapshot(&spotify, epoch), 1.0, 1.0, 1.0);
    tl.confirm_seek(150.0, 1.2);
    // Before timeline is re-anchored to Chrome, `displayed_position_secs_f64` must not apply
    // Spotify's 150s anchor to Chrome's snapshot.
    assert!((displayed_position_secs_f64(&tl, &chrome, 1.5) - 5.5).abs() < 1e-6);
    // Updating timeline with Chrome's sample during Spotify's seek hold accepts Chrome immediately.
    tl.update(timeline_from_snapshot(&chrome, epoch), 1.0, 1.5, 1.5);
    assert!((tl.position_at(1.5) - 5.5).abs() < 1e-6);
}

#[test]
fn media_timeline_row_layout_aligns_labels_and_handles_long_durations_across_widths() {
    for (width, height, elapsed_w, dur_w) in [
        (176.0_f32, 42.0_f32, 22.0_f32, 22.0_f32),
        (220.0, 48.0, 46.0, 48.0), // Long `1:23:45` duration
        (140.0, 36.0, 46.0, 46.0), // Narrow chip with long `h:mm:ss`
        (260.0, 56.0, 50.0, 52.0), // Tall dock / scaled font
    ] {
        let layout = crate::media_timeline_row_layout(width, height, elapsed_w, dur_w);
        assert!(layout.elapsed_left >= 0.0);
        assert!(layout.elapsed_right > layout.elapsed_left);
        assert!(layout.duration_right <= width);
        assert!(layout.duration_left < layout.duration_right);
        assert!(layout.bar_left >= layout.elapsed_right);
        assert!(layout.bar_left + layout.bar_width <= layout.duration_left);
        assert!(layout.text_bottom <= height);
        assert!(
            layout.bar_top >= layout.text_top
                && layout.bar_top + layout.bar_height <= layout.text_bottom
        );
    }
}

#[test]
fn media_controls_are_shared_by_painter_and_pointer_geometry() {
    for (width, band, bare) in [
        (200.0_f32, 38.0_f32, true),
        (240.0, 44.0, true),
        (360.0, 44.0, true),
        (244.0, 42.0, false),
        (120.0, 20.0, true),
    ] {
        let controls = crate::media_chip_controls(width, band, bare);
        assert!(controls.art.0 >= 0.0 && controls.art.0 < controls.art.1);
        assert_eq!(controls.art, crate::media_chip_art_span(band, bare));
        let mut previous = controls.art.1;
        for (left, right) in controls.buttons {
            assert!(
                left >= previous,
                "controls must not overlap the art or each other"
            );
            assert!(right > left);
            previous = right;
        }
        // Wide chips keep every control inside the chip; very narrow chips
        // deliberately overflow to the right (clamped by the surface) rather
        // than covering the artwork.
        if width >= 160.0 {
            assert!(previous <= width + 0.5);
        } else {
            assert!(controls.buttons[0].0 > controls.art.1);
        }
    }
}

// --- BUG-04: drag-owned timeline, seek coalescing, consistent thumb geometry ---

/// Stamped SMTC snapshot for one bounded track (`epoch` is the timeline origin).
fn drag_snapshot(
    position: f64,
    duration: f64,
    age_secs: f64,
    epoch: Instant,
) -> MediaSessionSnapshot {
    MediaSessionSnapshot {
        title: "song".into(),
        artist: "artist".into(),
        session_id: "drag-session".into(),
        playing: true,
        can_seek: true,
        timeline_status: TimelineStatus::Ready,
        position_secs: position.floor().max(0.0) as u64,
        position_secs_f64: position,
        duration_secs: duration.round() as u64,
        duration_secs_f64: duration,
        timeline_updated_at: Some(epoch + std::time::Duration::from_secs_f64(age_secs.max(0.0))),
        ..MediaSessionSnapshot::default()
    }
}

fn apply_snapshot(
    timeline: &mut MediaTimeline,
    snap: &MediaSessionSnapshot,
    epoch: Instant,
    now: f64,
) {
    timeline.update(timeline_from_snapshot(snap, epoch), 1.0, now, now);
}

#[test]
fn provider_sample_during_drag_hold_does_not_move_the_pointer_owned_position() {
    let epoch = Instant::now();
    let snap = drag_snapshot(10.0, 240.0, 0.0, epoch);
    let mut timeline = MediaTimeline::default();
    apply_snapshot(&mut timeline, &snap, epoch, 0.0);
    let drag = MediaDrag::new(0.75, 240.0, &snap.session_identity());
    timeline.begin_drag_hold(drag.position_secs, 0.5);
    assert!(timeline.drag_hold());
    // A 1 Hz provider sample arrives mid-drag and reports the *old* position.
    let mid = drag_snapshot(12.0, 240.0, 1.0, epoch);
    apply_snapshot(&mut timeline, &mid, epoch, 1.0);
    let shown = displayed_position_with_drag(&timeline, &mid, Some(&drag), 1.0);
    assert!(
        (shown - 180.0).abs() < 1e-6,
        "drag owns 0.75 * 240 = 180s, got {shown}"
    );
    // Pausing mid-drag keeps the same dragged position (transport state still applies).
    let paused = MediaSessionSnapshot {
        playing: false,
        ..mid
    };
    apply_snapshot(&mut timeline, &paused, epoch, 1.2);
    let shown = displayed_position_with_drag(&timeline, &paused, Some(&drag), 9.0);
    assert!((shown - 180.0).abs() < 1e-6);
    assert!(timeline.drag_hold());
    // Ending the hold lets the provider own the clock again.
    timeline.end_drag_hold();
    assert!(!timeline.drag_hold());
}

#[test]
fn release_commits_the_dragged_position_and_following_seek_completes() {
    let epoch = Instant::now();
    let snap = drag_snapshot(10.0, 240.0, 0.0, epoch);
    let mut timeline = MediaTimeline::default();
    apply_snapshot(&mut timeline, &snap, epoch, 0.0);
    timeline.begin_drag_hold(timeline.position_at(0.5), 0.5);
    timeline.end_drag_hold();
    timeline.confirm_seek(timeline.position_at(0.6), 0.6);
    let committed = timeline.position_at(0.6);
    // The provider still echoes the pre-drag position: rejected, the released anchor wins.
    let stale = drag_snapshot(10.0, 240.0, 0.7, epoch);
    let sample = timeline_from_snapshot(&stale, epoch);
    timeline.update(sample, 1.0, 1.3, 1.3);
    assert!(
        (timeline.position_at(1.3) - committed).abs() < 0.5,
        "committed {committed}, got {}",
        timeline.position_at(1.3)
    );
    // Once the provider catches up (a newer timestamp) the timeline follows it again.
    let caught_up = drag_snapshot(181.6, 240.0, 1.5, epoch);
    let sample = timeline_from_snapshot(&caught_up, epoch);
    timeline.update(sample, 1.0, 6.0, 6.0);
    assert!((timeline.position_at(6.0) - 186.1).abs() < 1e-6);
}

#[test]
fn seek_coalescer_keeps_one_seek_in_flight_and_flushes_the_latest_target() {
    let start = Instant::now();
    let mut coalescer = crate::telemetry::SeekCoalescer::default();
    // A burst of pointer samples: only the first is dispatched, the rest coalesce.
    assert_eq!(coalescer.request(10.0, start), Some(10.0));
    for (i, target) in [11.0_f64, 12.0, 13.0, 14.0].into_iter().enumerate() {
        let at = start + std::time::Duration::from_millis(5 * (i as u64 + 1));
        assert_eq!(coalescer.request(target, at), None);
    }
    assert!(coalescer.in_flight());
    // The worker finishing releases the newest target (not the intermediate ones).
    let next = coalescer.complete(start + std::time::Duration::from_millis(40));
    assert_eq!(next, Some(14.0));
    // Completing again with nothing pending dispatches nothing.
    assert_eq!(
        coalescer.complete(start + std::time::Duration::from_millis(80)),
        None
    );
    // The final release target is never dropped even while a seek is in flight.
    let mut coalescer = crate::telemetry::SeekCoalescer::default();
    assert_eq!(coalescer.request(30.0, start), Some(30.0));
    assert_eq!(coalescer.request(31.0, start), None);
    assert_eq!(coalescer.complete(start), Some(31.0));
}

#[test]
fn seek_coalescer_deduplicates_and_recovers_a_stalled_worker() {
    let start = Instant::now();
    let mut coalescer = crate::telemetry::SeekCoalescer::default();
    assert_eq!(coalescer.request(5.0, start), Some(5.0));
    assert_eq!(coalescer.complete(start), None);
    // A repeated target right after dispatch is not sent twice.
    assert_eq!(coalescer.request(5.1, start), None);
    // A worker that has not finished within the interval is drained by the caller.
    assert_eq!(coalescer.request(90.0, start), Some(90.0));
    assert!(!coalescer.stalled(start + std::time::Duration::from_millis(10)));
    assert!(
        coalescer
            .stalled(start + crate::telemetry::SEEK_INTERVAL + std::time::Duration::from_millis(1))
    );
    // Invalid targets never start a seek.
    assert_eq!(coalescer.request(f64::NAN, start), None);
    assert_eq!(coalescer.request(-1.0, start), None);
}

#[test]
fn displayed_position_with_drag_is_stable_exact_and_clamped() {
    let epoch = Instant::now();
    let snap = drag_snapshot(5.0, 100.0, 0.0, epoch);
    let mut timeline = MediaTimeline::default();
    apply_snapshot(&mut timeline, &snap, epoch, 0.0);
    timeline.begin_drag_hold(40.0, 0.0);
    let mut drag = MediaDrag::new(0.4, 100.0, &snap.session_identity());
    assert!(
        (displayed_position_with_drag(&timeline, &snap, Some(&drag), 30.0) - 40.0).abs() < 1e-4
    );
    drag.update(2.5);
    assert_eq!(
        displayed_position_with_drag(&timeline, &snap, Some(&drag), 30.0),
        100.0
    );
    drag.update(-3.0);
    assert_eq!(
        displayed_position_with_drag(&timeline, &snap, Some(&drag), 30.0),
        0.0
    );
    // A drag that belongs to another track never overrides this snapshot.
    let other = MediaDrag::new(0.9, 100.0, "other-artist");
    let unrelated = displayed_position_with_drag(&timeline, &snap, Some(&other), 1.0);
    assert!(
        (unrelated - 100.0).abs() > 1.0,
        "unrelated drag must not own the timeline, got {unrelated}"
    );
}

#[test]
fn island_progress_ratio_is_fractional_not_whole_seconds() {
    let ratio = island_progress_ratio(10.5, 40.0).expect("bounded timeline");
    assert!((ratio - 0.2625).abs() < 1e-6, "got {ratio}");
    assert_eq!(island_progress_ratio(1.0, 0.0), None);
    assert_eq!(island_progress_ratio(f64::NAN, 40.0), None);
    assert_eq!(island_progress_ratio(41.0, 40.0), Some(1.0));
    // Hit-testing and painting share the same thumb inset.
    let radius = island_slider_thumb_radius(0.0);
    assert!((island_slider_ratio_at(0.0, 200.0, radius) - 0.0).abs() < 1e-6);
    assert!((island_slider_ratio_at(200.0, 200.0, radius) - 1.0).abs() < 1e-6);
    assert!((island_slider_thumb_radius(1.0) - 6.5).abs() < 1e-6);
    assert!((island_slider_thumb_radius(f32::NAN) - 5.5).abs() < 1e-6);
}

#[test]
fn stale_echo_after_release_cannot_rewind_the_confirmed_drag_position() {
    let epoch = Instant::now();
    let snap = MediaSessionSnapshot {
        title: "song".into(),
        artist: "artist".into(),
        session_id: "drag-session".into(),
        timeline_status: TimelineStatus::Ready,
        duration_secs_f64: 240.0,
        position_secs_f64: 10.0,
        ..MediaSessionSnapshot::default()
    };
    let mut timeline = MediaTimeline::default();
    timeline.update(timeline_from_snapshot(&snap, epoch), 1.0, 0.0, 0.0);
    // The drag commits 180 s at t=0.5 (release at t=0.6 confirms the same anchor).
    timeline.begin_drag_hold(180.0, 0.5);
    timeline.end_drag_hold();
    timeline.confirm_seek(180.0, 0.6);
    let released = timeline.position_at(0.6);
    assert!((released - 180.0).abs() < 1e-6);
    // A pre-drag echo that reports the old position arrives inside the hold window: the
    // committed drag position wins instead of the slider rewinding under the pointer.
    let echoed = timeline_from_snapshot(&snap, epoch);
    timeline.update(echoed.clone(), 1.0, 1.0, 1.0);
    timeline.update(echoed, 1.0, 1.3, 1.3);
    // The slider advanced with the clock; the 10 s stale echo never pulled it back.
    let shown = timeline.position_at(1.3);
    assert!(
        shown >= released - 1e-6 && shown < released + 1.0,
        "stale echo moved the slider to {shown} (committed {released})"
    );
}

#[test]
fn friendly_source_app_name_recognizes_all_supported_players_pwas_and_browsers() {
    let cases = [
        ("Spotify.exe", "Spotify"),
        ("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify", "Spotify"),
        ("ytmdesktop.exe", "YouTube Music"),
        ("com.github.th-ch.youtube-music", "YouTube Music"),
        ("PearDesktop.exe", "YouTube Music"),
        (
            "Chrome._crx_cinhimbnkkaeohfgghhklpknlkffjgod",
            "YouTube Music",
        ),
        (
            "MSEdge._crx_cinhimbnkkaeohfgghhklpknlkffjgod",
            "YouTube Music",
        ),
        ("Deezer.exe", "Deezer"),
        ("Deezer.62021768415AF_q7m17pa7q8xn0!App", "Deezer"),
        ("com.squirrel.TIDAL.TIDAL", "TIDAL"),
        ("AppleInc.AppleMusicWin_nzyj5cx40ttqa!App", "Apple Music"),
        ("Cider.exe", "Cider"),
        ("sh.cider.genten", "Cider"),
        ("SoundCloud.exe", "SoundCloud"),
        ("MusicBee.exe", "MusicBee"),
        ("foobar2000.exe", "foobar2000"),
        ("vlc.exe", "VLC"),
        ("mpv.exe", "mpv"),
        ("mpv.net.exe", "mpv"),
        ("firefox.exe", "Firefox"),
        ("LibreWolf.exe", "LibreWolf"),
        ("floorp.exe", "Floorp"),
        ("zen.exe", "Zen"),
        ("app.zen_browser.zen", "Zen"),
        ("chrome.exe", "Chrome"),
        ("msedge.exe", "Edge"),
        ("brave.exe", "Brave"),
        ("opera.exe", "Opera"),
        ("vivaldi.exe", "Vivaldi"),
        ("Arc.exe", "Arc"),
        ("TheBrowserCompany.Arc_12345!App", "Arc"),
    ];
    for (raw, expected) in cases {
        assert_eq!(
            friendly_source_app_name(raw),
            expected,
            "unexpected friendly name for {raw}"
        );
    }
    // Unrelated words containing short substrings ("arc", "zen", "mpv") must not false-match.
    assert_ne!(friendly_source_app_name("SearchApp.exe"), "Arc");
    assert_ne!(friendly_source_app_name("CitizenPlayer.exe"), "Zen");
}

#[test]
fn timeline_clamps_rate_guards_pause_resume_jump_and_resets_seek_hold_on_track_change() {
    // Rate clamping inside MediaTimeline::update.
    let mut tl = MediaTimeline::default();
    tl.update(
        sample("track-a", 0.0, 200.0, 10.0, Some(0.0)),
        12.0,
        0.0,
        0.0,
    );
    assert_eq!(tl.rate(), 4.0);
    tl.update(
        sample("track-a", 0.0, 200.0, 10.0, Some(0.0)),
        0.05,
        1.0,
        1.0,
    );
    assert_eq!(tl.rate(), 0.25);

    // Pause -> Resume with stale pre-pause LastUpdatedTime must NOT jump forward by paused time.
    let mut pause_tl = MediaTimeline::default();
    pause_tl.update(
        sample("track-p", 0.0, 200.0, 30.0, Some(20.0)),
        0.0,
        20.0,
        20.0,
    );
    // Resumed 60 seconds later with slightly updated position but stale pre-pause timestamp (20.0).
    pause_tl.update(
        sample("track-p", 0.0, 200.0, 30.2, Some(20.0)),
        1.0,
        80.0,
        80.0,
    );
    assert!(
        (pause_tl.position_at(80.0) - 30.2).abs() < 1e-6,
        "stale pre-pause timestamp jumped on resume: {}",
        pause_tl.position_at(80.0)
    );
    assert!((pause_tl.position_at(83.0) - 33.2).abs() < 1e-6);

    // Track A seek-hold must be cleared on Track B switch so Track B's subsequent update is NOT
    // rejected as a stale echo from Track A!
    let mut switch_tl = MediaTimeline::default();
    switch_tl.update(
        sample("track-a", 0.0, 200.0, 10.0, Some(0.0)),
        1.0,
        0.0,
        0.0,
    );
    switch_tl.confirm_seek(120.0, 10.0);
    // Track B starts at t=10.2 (inside Track A's 1.5s hold window).
    switch_tl.update(
        sample("track-b", 0.0, 180.0, 0.0, Some(10.2)),
        1.0,
        10.2,
        10.2,
    );
    assert!((switch_tl.position_at(10.2) - 0.0).abs() < 1e-6);
    // Track B seeks to 50s at t=10.5 (still < 11.5s from Track A's seek hold!): must be accepted!
    switch_tl.update(
        sample("track-b", 0.0, 180.0, 50.0, Some(10.5)),
        1.0,
        10.5,
        10.5,
    );
    assert!((switch_tl.position_at(10.5) - 50.0).abs() < 1e-6);

    // Track change mid-drag must re-anchor to Track B's position instead of retaining Track A's drag.
    let mut drag_tl = MediaTimeline::default();
    drag_tl.update(
        sample("track-a", 0.0, 200.0, 10.0, Some(0.0)),
        1.0,
        0.0,
        0.0,
    );
    drag_tl.begin_drag_hold(175.0, 1.0);
    drag_tl.update(sample("track-b", 0.0, 180.0, 3.0, Some(1.5)), 1.0, 1.5, 1.5);
    assert!(!drag_tl.drag_hold());
    assert!((drag_tl.position_at(1.5) - 3.0).abs() < 1e-6);

    // SeekCoalescer::reset drops queued target cleanly on track switch.
    let start = Instant::now();
    let mut coalescer = crate::telemetry::SeekCoalescer::default();
    assert_eq!(coalescer.request(40.0, start), Some(40.0));
    assert_eq!(coalescer.request(85.0, start), None);
    coalescer.reset();
    assert!(!coalescer.in_flight());
    assert_eq!(coalescer.complete(start), None);
}

#[test]
fn slider_paint_and_hit_test_round_trip_over_the_same_range() {
    for (width, radius) in [(200.0, 5.5), (284.0, 5.5), (284.0, 6.5), (24.0, 5.5)] {
        for ratio in [0.0_f32, 0.25, 0.5, 0.75, 1.0] {
            let x = island_slider_thumb_x(ratio, width, radius);
            assert!(x >= radius && x <= width - radius, "thumb leaves the bar");
            let back = island_slider_ratio_at(x, width, radius);
            assert!(
                (back - ratio).abs() < 1e-4,
                "{ratio} -> {x} -> {back} at {width}"
            );
        }
    }
    // Degenerate bars keep the thumb centred instead of producing NaN.
    assert!((island_slider_thumb_x(0.7, 8.0, 5.5) - 4.0).abs() < 1e-6);
    assert!(island_slider_thumb_x(f32::NAN, f32::NAN, 5.5).is_finite());
}

#[test]
fn app_slider_write_keeps_the_cached_row_in_sync_only_on_success() {
    let mut session = AudioAppSession {
        session_id: "42:app".to_owned(),
        app_name: "App".to_owned(),
        exe_path: None,
        volume: 10,
        muted: false,
        icon_glyph: 0,
    };
    let mut written = None;
    assert!(apply_app_volume(&mut session, 0.374, |id, pct| {
        written = Some((id.to_owned(), pct));
        true
    }));
    assert_eq!(written, Some(("42:app".to_owned(), 37)));
    assert_eq!(session.volume, 37);

    // A failed write leaves the row at the last known value.
    assert!(!apply_app_volume(&mut session, 0.9, |_, _| false));
    assert_eq!(session.volume, 37);

    // Out-of-range and non-finite ratios clamp exactly like the slider range.
    let mut seen = Vec::new();
    for ratio in [-0.5, 1.5, f32::NAN] {
        let _ = apply_app_volume(&mut session, ratio, |_, pct| {
            seen.push(pct);
            true
        });
    }
    assert_eq!(seen, vec![0, 100, 0]);
    assert_eq!(session.volume, 0);
}
