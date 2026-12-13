use super::*;
use opentaskbar_widgets::telemetry::AI_PROVIDERS;

#[test]
fn parses_reset_countdown_hours_and_minutes() {
    // 2030-01-01T00:00:00Z in Unix seconds; the test clock is one hour before it.
    let target = 1_893_456_000u64;
    assert_eq!(
        parse_reset_countdown("2030-01-01T00:00:00Z", target - 3600),
        Some("1h 0m".to_owned())
    );
    assert_eq!(
        parse_reset_countdown("2030-01-01T00:00:00Z", target),
        Some(loc::t("Expired"))
    );
    assert_eq!(
        parse_reset_countdown("2030-01-01T00:00:00Z", target - 90),
        Some("1m".to_owned())
    );
}

#[test]
fn severity_thresholds_match_reference() {
    assert_eq!(severity_for_usage(0.0, false), AiSeverity::None);
    assert_eq!(severity_for_usage(0.2, false), AiSeverity::Info);
    assert_eq!(severity_for_usage(0.92, false), AiSeverity::Warning);
    assert_eq!(severity_for_usage(1.0, true), AiSeverity::Critical);
}

#[test]
fn retry_after_alone_raises_adapter_severity() {
    let mut full = opentaskbar_widgets::telemetry::AiFullDetail {
        used: 0.2,
        ..Default::default()
    };
    assert_eq!(from_telemetry(&full).severity, AiSeverity::Info);
    full.retry_after_secs = Some(30);
    assert_eq!(from_telemetry(&full).severity, AiSeverity::Critical);
}

#[test]
fn fetched_full_detail_is_mapped_into_flyout_blocks() {
    let full = opentaskbar_widgets::telemetry::AiFullDetail {
        provider_id: "aiusage_claude".to_owned(),
        plan: Some("Max 20x".to_owned()),
        used: 0.81,
        label: "7d".to_owned(),
        reset_text: "11-30 12:00".to_owned(),
        reset_unix_ms: Some(1_893_456_000_000),
        spend: Some(opentaskbar_widgets::telemetry::AiSpend {
            used: 12.34,
            limit: Some(50.0),
            currency: "USD".to_owned(),
            used_01: Some(0.25),
        }),
        breakdown: vec![opentaskbar_widgets::telemetry::AiUsageShare {
            name: "Opus".to_owned(),
            used: 0.31,
        }],
        limit_reached: false,
        retry_after_secs: Some(12),
        credits: None,
        unlimited_credits: false,
        error: None,
        ..Default::default()
    };
    let d = from_telemetry(&full);
    assert_eq!(d.plan.as_deref(), Some("Max 20x"));
    assert_eq!(d.spend.len(), 2);
    assert_eq!(d.breakdown[0].0, "Opus");
    assert_eq!(d.retry_after_secs, Some(12));
    assert_eq!(
        d.severity,
        AiSeverity::Critical,
        "a 429 retry-after must raise severity on the flyout path too"
    );

    let snap = opentaskbar_widgets::telemetry::AiUsageSnapshot::default();
    let s = DockSettings::default();
    let spec = build_ai_flyout("aiusage_claude", &snap, &d, &s, true);
    assert!(spec.blocks.iter().any(|b| matches!(
        b,
        FlyoutBlock::StatRow { label, .. } if label == "Opus"
    )));
}

#[test]
fn provider_catalog_has_registered_providers() {
    assert_eq!(AI_PROVIDERS.len(), 9);
    let ids: Vec<&str> = AI_PROVIDERS.iter().map(|p| p.id).collect();
    assert_eq!(
        ids,
        vec![
            "aiusage_claude",
            "aiusage_codex",
            "aiusage_opencode",
            "aiusage_copilot",
            "aiusage_deepseek",
            "aiusage_ollama",
            "aiusage_kimi",
            "aiusage_openrouter",
            "aiusage_cursor"
        ]
    );
    assert!(AI_PROVIDERS.iter().any(|p| p.id == "aiusage_cursor"));
    assert!(AI_PROVIDERS.iter().any(|p| p.id == "aiusage_claude"));
}

#[test]
fn flyout_respects_ai_usage_ring_selection() {
    use opentaskbar_core::settings::AiUsageRing;
    use opentaskbar_widgets::telemetry::AiWindowData;

    let snap = AiUsageSnapshot {
        windows: vec![
            AiWindowData {
                label: "5h".to_owned(),
                used: 0.25,
                reset_text: "2h 0m".to_owned(),
                reset_unix_ms: None,
            },
            AiWindowData {
                label: "7d".to_owned(),
                used: 0.75,
                reset_text: "3d 0h".to_owned(),
                reset_unix_ms: None,
            },
        ],
        has_cred: true,
        ..Default::default()
    };
    let detail = AiFullDetail::default();
    let mut settings = DockSettings {
        ai_usage_ring: AiUsageRing::Session,
        ..Default::default()
    };
    let session_spec = build_ai_flyout("aiusage_claude", &snap, &detail, &settings, true);
    let session_first = session_spec.blocks.iter().find_map(|b| match b {
        FlyoutBlock::ProgressBar { label, .. } => Some(label.clone()),
        _ => None,
    });
    assert_eq!(session_first.as_deref(), Some("5h ★"));

    settings.ai_usage_ring = AiUsageRing::Weekly;
    let weekly_spec = build_ai_flyout("aiusage_claude", &snap, &detail, &settings, true);
    let weekly_first = weekly_spec.blocks.iter().find_map(|b| match b {
        FlyoutBlock::ProgressBar { label, .. } => Some(label.clone()),
        _ => None,
    });
    assert_eq!(weekly_first.as_deref(), Some("7d ★"));
}

#[test]
fn cursor_unauthenticated_flyout_uses_localized_cursor_sign_in_key() {
    let snap = AiUsageSnapshot::default();
    let detail = AiFullDetail::default();
    let settings = DockSettings::default();
    let spec = build_ai_flyout("aiusage_cursor", &snap, &detail, &settings, true);
    let expected = loc::t("ErrorAiUsageCursorSignIn");
    assert!(
        spec.blocks
            .iter()
            .any(|b| matches!(b, FlyoutBlock::Note(text) if text == &expected)),
        "expected localized Cursor sign-in note `{expected}`, got {:?}",
        spec.blocks
    );
}
