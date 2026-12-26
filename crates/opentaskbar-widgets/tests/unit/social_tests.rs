use super::*;

#[test]
fn compact_count_formats_units_thousands_millions_billions_and_rollovers() {
    assert_eq!(format_social_compact_count(0), "0");
    assert_eq!(format_social_compact_count(42), "42");
    assert_eq!(format_social_compact_count(999), "999");
    assert_eq!(format_social_compact_count(1_000), "1K");
    assert_eq!(format_social_compact_count(1_250), "1.3K");
    assert_eq!(format_social_compact_count(12_400), "12.4K");
    assert_eq!(format_social_compact_count(21_700), "21.7K");
    assert_eq!(format_social_compact_count(999_949), "999.9K");
    assert_eq!(format_social_compact_count(999_950), "1M");
    assert_eq!(format_social_compact_count(1_000_000), "1M");
    assert_eq!(format_social_compact_count(1_200_000), "1.2M");
    assert_eq!(format_social_compact_count(12_345_678), "12.3M");
    assert_eq!(format_social_compact_count(999_950_000), "1B");
    assert_eq!(format_social_compact_count(1_500_000_000), "1.5B");
}

#[test]
fn grouped_count_inserts_commas_every_three_digits() {
    assert_eq!(format_grouped_count(0), "0");
    assert_eq!(format_grouped_count(999), "999");
    assert_eq!(format_grouped_count(1_000), "1,000");
    assert_eq!(format_grouped_count(12_450), "12,450");
    assert_eq!(format_grouped_count(1_234_567), "1,234,567");
}

#[test]
fn youtube_query_builder_switches_between_for_handle_and_id_without_embedding_key() {
    let by_id = build_youtube_channels_path("UC_x5XG1OV2P6uZZ5FSM9Ttw").expect("channel ID path");
    assert_eq!(
        by_id,
        "/youtube/v3/channels?part=snippet,statistics&id=UC_x5XG1OV2P6uZZ5FSM9Ttw"
    );
    assert!(!by_id.contains("forHandle="));
    assert!(!by_id.contains("key="));

    let by_handle = build_youtube_channels_path("  @GoogleDevelopers  ").expect("handle path");
    assert_eq!(
        by_handle,
        "/youtube/v3/channels?part=snippet,statistics&forHandle=GoogleDevelopers"
    );
    assert!(!by_handle.contains("&id="));
    assert!(!by_handle.contains("key="));

    // Reject blank inputs, bare `@`, and whitespace/control characters.
    assert_eq!(
        build_youtube_channels_path("GoogleDevelopers"),
        Some(by_handle)
    );
    assert!(build_youtube_channels_path("").is_none());
    assert!(build_youtube_channels_path("@").is_none());
    assert!(build_youtube_channels_path("@bad handle").is_none());
    assert!(build_youtube_channels_path("UC123\n456").is_none());

    // Blank or malformed API keys fail with NotConfigured before any network call.
    assert_eq!(
        fetch_youtube_stats("UC123", ""),
        Err(SocialError::NotConfigured)
    );
    assert_eq!(
        fetch_youtube_stats("UC123", "bad key"),
        Err(SocialError::NotConfigured)
    );
}

#[test]
fn youtube_fixture_parser_extracts_channel_title_and_statistics() {
    let fixture = r#"{
        "kind": "youtube#channelListResponse",
        "items": [
            {
                "id": "UC_x5XG1OV2P6uZZ5FSM9Ttw",
                "snippet": {
                    "title": "Google for Developers"
                },
                "statistics": {
                    "viewCount": "248910234",
                    "subscriberCount": "2380000",
                    "hiddenSubscriberCount": false,
                    "videoCount": "6120"
                }
            }
        ]
    }"#;
    let parsed = parse_youtube_channels_response(fixture).expect("valid youtube fixture");
    assert_eq!(parsed.title, "Google for Developers");
    assert_eq!(parsed.subscriber_count, 2_380_000);
    assert_eq!(parsed.view_count, 248_910_234);
    assert_eq!(parsed.video_count, 6_120);
    assert!(!parsed.hidden_subscriber_count);

    // Hidden subscriber count defaults to 0 instead of failing.
    let hidden = r#"{
        "items": [{
            "snippet": { "title": "Private Subs" },
            "statistics": { "hiddenSubscriberCount": true, "viewCount": "500", "videoCount": "3" }
        }]
    }"#;
    let parsed_hidden = parse_youtube_channels_response(hidden).expect("hidden subs fixture");
    assert!(parsed_hidden.hidden_subscriber_count);
    assert_eq!(parsed_hidden.subscriber_count, 0);
    assert_eq!(parsed_hidden.view_count, 500);
    assert_eq!(parsed_hidden.video_count, 3);

    // Empty items array returns NotFound.
    assert_eq!(
        parse_youtube_channels_response(r#"{"items":[]}"#),
        Err(SocialError::NotFound)
    );
    // Malformed JSON returns InvalidResponse.
    assert_eq!(
        parse_youtube_channels_response("not json"),
        Err(SocialError::InvalidResponse)
    );
}

#[test]
fn http_status_classification_handles_401_403_404_429_and_retry_after_backoff() {
    assert_eq!(
        classify_social_http_response(401, "{}", None, parse_youtube_channels_response),
        Err(SocialError::Unauthorized)
    );
    assert_eq!(
        classify_social_http_response(403, "{}", None, parse_youtube_channels_response),
        Err(SocialError::Unauthorized)
    );
    assert_eq!(
        classify_social_http_response(404, "{}", None, parse_youtube_channels_response),
        Err(SocialError::NotFound)
    );
    assert_eq!(
        classify_social_http_response(429, "{}", Some(180), parse_youtube_channels_response),
        Err(SocialError::RateLimited {
            retry_after_secs: Some(180)
        })
    );
    assert_eq!(
        classify_social_http_response(503, "", None, parse_youtube_channels_response),
        Err(SocialError::Network)
    );

    assert_eq!(
        social_retry_delay(SocialError::RateLimited {
            retry_after_secs: Some(180)
        }),
        Duration::from_mins(3)
    );
    assert_eq!(
        social_retry_delay(SocialError::RateLimited {
            retry_after_secs: Some(5)
        }),
        Duration::from_secs(SOCIAL_RATE_LIMIT_MIN_SECS)
    );
    assert_eq!(
        social_retry_delay(SocialError::RateLimited {
            retry_after_secs: Some(99_999)
        }),
        Duration::from_secs(SOCIAL_RATE_LIMIT_MAX_SECS)
    );
    assert_eq!(
        social_retry_delay(SocialError::RateLimited {
            retry_after_secs: None
        }),
        Duration::from_secs(SOCIAL_RATE_LIMIT_DEFAULT_SECS)
    );
    assert_eq!(
        social_retry_delay(SocialError::Unauthorized),
        Duration::from_secs(SOCIAL_AUTH_ERROR_RETRY_SECS)
    );
    assert_eq!(
        social_retry_delay(SocialError::Network),
        Duration::from_secs(SOCIAL_TRANSIENT_RETRY_SECS)
    );
}

#[test]
fn refresh_gate_enforces_ten_minute_poll_backoff_and_config_requirement() {
    let mut slot = SocialWidgetSnapshot::<YouTubeStats>::default();
    let t0 = Instant::now();

    // Unconfigured: empty handle -> NotConfigured; handle without secret -> ApiKeyRequired.
    assert!(prepare_refresh(&mut slot, "", true, false, t0).is_none());
    assert_eq!(slot.error, Some(SocialError::NotConfigured));
    assert!(prepare_refresh(&mut slot, "@demo", false, false, t0).is_none());
    assert_eq!(slot.error, Some(SocialError::ApiKeyRequired));
    assert_eq!(
        SocialError::ApiKeyRequired.status_key(),
        "SocialStatusApiKeyRequired"
    );

    // Configured: first refresh runs and marks loading.
    let gen1 = prepare_refresh(&mut slot, "@demo", true, false, t0).expect("first fetch");
    assert!(slot.loading);
    assert!(prepare_refresh(&mut slot, "@demo", true, false, t0).is_none());

    // Apply success; next automatic fetch waits full 10 minutes.
    apply_refresh_result(
        &mut slot,
        gen1,
        Ok(YouTubeStats {
            title: "Demo".to_owned(),
            subscriber_count: 12_400,
            view_count: 500_000,
            video_count: 40,
            hidden_subscriber_count: false,
            avatar_url: None,
        }),
        t0,
    );
    assert!(!slot.loading);
    assert!(
        prepare_refresh(
            &mut slot,
            "@demo",
            true,
            false,
            t0 + Duration::from_secs(599)
        )
        .is_none()
    );
    let gen2 = prepare_refresh(&mut slot, "@demo", true, false, t0 + SOCIAL_POLL_INTERVAL)
        .expect("10-minute poll due");

    // 429 preserves last good data while setting Retry-After backoff.
    apply_refresh_result(
        &mut slot,
        gen2,
        Err(SocialError::RateLimited {
            retry_after_secs: Some(120),
        }),
        t0 + SOCIAL_POLL_INTERVAL,
    );
    assert!(slot.data.is_some());
    assert!(
        prepare_refresh(
            &mut slot,
            "@demo",
            true,
            false,
            t0 + SOCIAL_POLL_INTERVAL + Duration::from_secs(119)
        )
        .is_none()
    );
    // Manual force refresh respects active 429 Retry-After backoff, then succeeds once expired.
    assert!(
        prepare_refresh(
            &mut slot,
            "@demo",
            true,
            true,
            t0 + SOCIAL_POLL_INTERVAL + Duration::from_secs(10),
        )
        .is_none()
    );
    let gen3 = prepare_refresh(
        &mut slot,
        "@demo",
        true,
        true,
        t0 + SOCIAL_POLL_INTERVAL + Duration::from_secs(121),
    )
    .expect("forced refresh after backoff");

    // 401 clears stale data so invalid credentials surface cleanly.
    apply_refresh_result(
        &mut slot,
        gen3,
        Err(SocialError::Unauthorized),
        t0 + SOCIAL_POLL_INTERVAL + Duration::from_secs(125),
    );
    assert!(slot.data.is_none());
    assert_eq!(slot.error, Some(SocialError::Unauthorized));
}

#[test]
fn secret_keys_match_dpapi_contract() {
    assert_eq!(
        social_secret_key("social_youtube"),
        Some("social_youtube_api_key")
    );
    assert_eq!(
        social_secret_key("SocialYouTube"),
        Some("social_youtube_api_key")
    );
    assert_eq!(
        social_secret_key("social_instagram"),
        Some("social_instagram_token")
    );
    assert_eq!(social_secret_key("social_x"), Some("social_x_bearer_token"));
    assert_eq!(social_secret_key("unknown"), None);
}

#[test]
fn social_follower_platforms_handles_and_localized_counts_format_cleanly() {
    assert_eq!(
        SocialFollowerPlatform::from_widget_id("social_twitch"),
        Some(SocialFollowerPlatform::Twitch)
    );
    assert_eq!(
        SocialFollowerPlatform::from_widget_id("social_kick"),
        Some(SocialFollowerPlatform::Kick)
    );
    assert_eq!(
        SocialFollowerPlatform::from_widget_id("social_youtube"),
        Some(SocialFollowerPlatform::YouTube)
    );
    assert_eq!(
        SocialFollowerPlatform::from_widget_id("social_instagram"),
        Some(SocialFollowerPlatform::Instagram)
    );
    assert_eq!(
        SocialFollowerPlatform::from_widget_id("social_x"),
        Some(SocialFollowerPlatform::X)
    );
    assert!(SocialFollowerPlatform::Instagram.has_following());
    assert!(SocialFollowerPlatform::X.has_following());
    assert!(!SocialFollowerPlatform::Twitch.has_following());
    assert!(!SocialFollowerPlatform::Kick.has_following());
    assert!(!SocialFollowerPlatform::YouTube.has_following());

    assert_eq!(format_social_handle("  @denizplays "), "@denizplays");
    assert_eq!(format_social_handle("eceatolye"), "@eceatolye");
    assert_eq!(format_social_handle("   "), "");
    assert_eq!(avatar_initials_from_handle("@arda.dev"), "AD");
    assert_eq!(avatar_initials_from_handle("@kspinf"), "K");

    assert_eq!(format_grouped_count_for_locale(48_240, "tr-TR"), "48.240");
    assert_eq!(format_grouped_count_for_locale(48_240, "en-US"), "48,240");
    assert_eq!(
        format_social_compact_count_for_locale(48_240, "tr-TR"),
        "48,2 B"
    );
    assert_eq!(
        format_social_compact_count_for_locale(48_240, "en-US"),
        "48.2K"
    );
    assert_eq!(
        format_social_compact_count_for_locale(12_680, "tr-TR"),
        "12,7 B"
    );
    assert_eq!(
        format_social_compact_count_for_locale(134_500, "tr-TR"),
        "134,5 B"
    );
    assert_eq!(format_social_compact_count_for_locale(312, "tr-TR"), "312");
    assert_eq!(format_social_delta(124), Some("+124".to_owned()));
    assert_eq!(format_social_delta(0), None);
    // A loss is shown too, not hidden as "unchanged".
    assert_eq!(format_social_delta(-5), Some("-5".to_owned()));
    assert_eq!(format_social_delta(-200), Some("-200".to_owned()));
    assert_eq!(format_social_delta(-1_250), Some("-1,250".to_owned()));
}

#[test]
fn parses_x_and_instagram_follower_responses() {
    let x_json = r#"{
        "data": {
            "username": "kspinf",
            "name": "Kspin",
            "public_metrics": {
                "followers_count": 6890,
                "following_count": 248
            }
        }
    }"#;
    let x_stats = parse_x_user_metrics_response(x_json).expect("valid X payload");
    assert_eq!(x_stats.handle, "@kspinf");
    assert_eq!(x_stats.followers, 6890);
    assert_eq!(x_stats.following, Some(248));

    let ig_json = r#"{
        "username": "arda.dev",
        "name": "Arda",
        "followers_count": 18940,
        "follows_count": 312
    }"#;
    let ig_stats =
        parse_instagram_metrics_response(ig_json, "arda.dev").expect("valid Instagram payload");
    assert_eq!(ig_stats.handle, "@arda.dev");
    assert_eq!(ig_stats.followers, 18940);
    assert_eq!(ig_stats.following, Some(312));
}

#[test]
fn follower_deltas_record_gains_and_losses_only_across_24h_window() {
    let t0 = 1_760_000_000_u64;
    let mut samples = Vec::new();
    // Initial reading and a 10-minute poll never fabricate a 24h delta.
    assert_eq!(record_follower_delta_24h(&mut samples, t0, 1000), None);
    assert_eq!(record_follower_delta_24h(&mut samples, t0 + 600, 800), None);

    // 24 hours later a drop of 200 is recorded as a signed negative delta.
    assert_eq!(
        record_follower_delta_24h(&mut samples, t0 + 24 * 3600, 800),
        Some(-200)
    );
    // 24 hours + 10 min later compares against the t0+600 sample (800 -> 850 = +50).
    assert_eq!(
        record_follower_delta_24h(&mut samples, t0 + 24 * 3600 + 600, 850),
        Some(50)
    );

    // Avatar URL sanitizer accepts only clean https:// URLs.
    assert_eq!(
        sanitize_https_avatar_url(Some("https://cdn.example.org/a.png")).as_deref(),
        Some("https://cdn.example.org/a.png")
    );
    assert_eq!(
        sanitize_https_avatar_url(Some("http://cdn.example.org/a.png")),
        None
    );
    assert_eq!(sanitize_https_avatar_url(Some("javascript:alert(1)")), None);
    assert_eq!(sanitize_https_avatar_url(Some("https://bad\nurl")), None);

    // apply_follower_result does not mislabel a 1-second diff as delta_24h.
    let now = Instant::now();
    let mut slot = SocialWidgetSnapshot::<SocialFollowerStats>::default();
    let stats = |followers: u64| SocialFollowerStats {
        handle: "@chan".to_owned(),
        display_name: "Chan".to_owned(),
        followers,
        following: None,
        delta_24h: None,
        avatar_url: None,
    };
    let generation = slot.generation;
    apply_follower_result(&mut slot, generation, Ok(stats(1000)), now);
    apply_follower_result(
        &mut slot,
        generation,
        Ok(stats(800)),
        now + Duration::from_secs(1),
    );
    assert_eq!(slot.data.as_ref().and_then(|d| d.delta_24h), None);
}

#[test]
fn saving_secret_resets_backoff_and_triggers_immediate_fetch() {
    let mut slot = SocialWidgetSnapshot::<SocialFollowerStats>::default();
    let t0 = Instant::now();

    // Handle saved without API token -> ApiKeyRequired, had_secret = false.
    assert!(prepare_refresh(&mut slot, "@kspinf", false, false, t0).is_none());
    assert_eq!(slot.error, Some(SocialError::ApiKeyRequired));
    assert!(!slot.had_secret);
    let gen_before_secret = slot.generation;

    // Even if a stale retry_at/last_fetch was present, transitioning had_secret false -> true
    // bumps generation, clears error/backoff, and schedules an immediate fetch with force=false.
    slot.retry_at = Some(t0 + Duration::from_mins(10));
    slot.last_fetch = Some(t0);
    let gen1 = prepare_refresh(
        &mut slot,
        "@kspinf",
        true,
        false,
        t0 + Duration::from_secs(1),
    )
    .expect("immediate fetch after saving token");
    assert!(gen1 > gen_before_secret);
    assert!(slot.had_secret);
    assert!(slot.loading);
    assert!(slot.error.is_none());
    assert!(slot.retry_at.is_none());
    assert!(slot.last_fetch.is_none());

    // Simulate 401 Unauthorized backoff, then clearing & re-saving token resets backoff immediately.
    apply_refresh_result(
        &mut slot,
        gen1,
        Err(SocialError::Unauthorized),
        t0 + Duration::from_secs(2),
    );
    assert!(slot.retry_at.is_some());
    assert!(
        prepare_refresh(
            &mut slot,
            "@kspinf",
            true,
            false,
            t0 + Duration::from_secs(5)
        )
        .is_none()
    );
    assert!(
        prepare_refresh(
            &mut slot,
            "@kspinf",
            false,
            false,
            t0 + Duration::from_secs(6)
        )
        .is_none()
    );
    assert_eq!(slot.error, Some(SocialError::ApiKeyRequired));
    assert!(!slot.had_secret);
    let gen2 = prepare_refresh(
        &mut slot,
        "@kspinf",
        true,
        false,
        t0 + Duration::from_secs(7),
    )
    .expect("immediate fetch after re-saving token");
    assert!(gen2 > gen1);
    assert!(slot.had_secret);
    assert!(slot.error.is_none());
}

#[test]
fn social_is_configured_distinguishes_keyless_and_token_platforms() {
    // Twitch and Kick work without any API key once a valid handle is entered.
    assert!(social_is_configured(SOCIAL_TWITCH_ID, "denizplays"));
    assert!(social_is_configured(SOCIAL_TWITCH_ID, "@denizplays"));
    assert!(social_is_configured(SOCIAL_KICK_ID, "eceatolye"));
    assert!(!social_is_configured(SOCIAL_TWITCH_ID, ""));
    assert!(!social_is_configured(SOCIAL_TWITCH_ID, "   "));
    assert!(!social_is_configured(SOCIAL_KICK_ID, "@"));
    assert!(!social_is_configured(SOCIAL_KICK_ID, "bad handle"));

    // Blank handles are never configured on any platform.
    assert!(!social_is_configured(SOCIAL_YOUTUBE_ID, ""));
    assert!(!social_is_configured(SOCIAL_INSTAGRAM_ID, "   "));
    assert!(!social_is_configured(SOCIAL_X_ID, "@"));
    assert!(!social_is_configured("unknown_social", "@demo"));
}

#[test]
fn social_errors_keep_access_limits_and_missing_accounts_distinct() {
    let quota = r#"{"error":{"errors":[{"reason":"quotaExceeded"}]}}"#;
    assert_eq!(
        classify_youtube_response(403, quota, Some(120)),
        Err(SocialError::RateLimited {
            retry_after_secs: Some(120)
        })
    );
    let private = r#"{"error":{"errors":[{"reason":"channelForbidden"}]}}"#;
    assert_eq!(
        classify_youtube_response(403, private, None),
        Err(SocialError::Restricted)
    );
    let missing =
        r#"{"errors":[{"type":"https://api.twitter.com/2/problems/resource-not-found"}]}"#;
    assert_eq!(
        parse_x_user_metrics_response(missing),
        Err(SocialError::NotFound)
    );
    let restricted =
        r#"{"errors":[{"type":"https://api.twitter.com/2/problems/not-authorized-for-resource"}]}"#;
    assert_eq!(
        parse_x_user_metrics_response(restricted),
        Err(SocialError::Restricted)
    );
    let profile = r#"{"username":"arda.dev","followers_count":0}"#;
    assert_eq!(
        parse_instagram_metrics_response(profile, "other"),
        Err(SocialError::AccountMismatch)
    );
    assert_eq!(
        parse_instagram_metrics_response(profile, "@Arda.Dev")
            .unwrap()
            .followers,
        0
    );
}
