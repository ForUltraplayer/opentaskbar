use super::*;

fn test_jwt(payload: serde_json::Value) -> String {
    format!(
        "header.{}.signature",
        opentaskbar_platform::cursor_auth::base64url(payload.to_string().as_bytes())
    )
}

#[test]
fn masked_email_keeps_the_domain_and_hides_the_local_part() {
    assert_eq!(mask_email("alice@example.com"), "a***@example.com");
    assert_eq!(mask_email("  A@example.com  "), "A***@example.com");
    assert_eq!(mask_email("not-an-email"), "n***");
    assert_eq!(mask_email(""), "");
}

#[test]
fn codex_identity_reads_email_and_plan_from_a_local_id_token() {
    let id_token = test_jwt(serde_json::json!({
        "email": "alice@example.com",
        "https://api.openai.com/auth": { "chatgpt_plan_type": "plus" }
    }));
    let value = serde_json::json!({
        "tokens": {
            "id_token": id_token,
            "access_token": "secret-access-token",
            "account_id": "account-123"
        }
    });
    let identity = codex_identity_from_value(&value);
    assert_eq!(identity.email.as_deref(), Some("alice@example.com"));
    assert_eq!(identity.plan.as_deref(), Some("Plus"));
    assert_eq!(identity.account, None);
}

#[test]
fn codex_identity_ignores_opaque_tokens_and_empty_files() {
    let value = serde_json::json!({
        "tokens": { "id_token": "opaque-token", "access_token": "secret" }
    });
    assert!(codex_identity_from_value(&value).is_empty());
    assert!(codex_identity_from_value(&serde_json::json!({})).is_empty());
}

#[test]
fn copilot_identity_reads_the_login_but_never_the_oauth_token() {
    let value = serde_json::json!({
        "github.com": {
            "user": "octocat",
            "oauth_token": "ghu_secret"
        }
    });
    let identity = copilot_identity_from_value(&value);
    assert_eq!(identity.account.as_deref(), Some("@octocat"));
    assert_eq!(identity.email, None);
    assert!(copilot_identity_from_value(&serde_json::json!({})).is_empty());
}

#[test]
fn claude_identity_reads_only_the_local_plan_and_optional_email() {
    let home = std::env::temp_dir().join(format!(
        "opentaskbar-ai-identity-test-{}",
        std::process::id()
    ));
    let claude_dir = home.join(".claude");
    std::fs::create_dir_all(&claude_dir).unwrap();
    let credentials = claude_dir.join(".credentials.json");
    std::fs::write(
        &credentials,
        r#"{"claudeAiOauth":{"accessToken":"secret","subscriptionType":"max","email":"alice@example.com"}}"#,
    )
    .unwrap();
    let identity = claude_identity(Some(&home));
    assert_eq!(identity.email.as_deref(), Some("alice@example.com"));
    assert_eq!(identity.plan.as_deref(), Some("Max"));
    assert_eq!(identity.account, None);
    std::fs::remove_file(credentials).unwrap();
    std::fs::remove_dir(claude_dir).unwrap();
    std::fs::remove_dir(home).unwrap();
}

#[test]
fn api_key_providers_have_no_local_identity() {
    assert!(ai_account_identity("aiusage_deepseek").is_empty());
    assert!(ai_account_identity("aiusage_openrouter").is_empty());
    assert!(ai_account_identity("unknown-provider").is_empty());
}

#[test]
fn local_consent_starts_unrecorded_and_is_recorded_per_provider() {
    let mut settings = DockSettings::default();
    for provider in AI_LOCAL_CREDENTIAL_PROVIDERS {
        assert!(ai_requires_local_consent(provider), "{provider}");
        assert!(!ai_local_consent_granted(&settings, provider), "{provider}");
    }
    assert!(record_ai_local_consent(&mut settings, "claude"));
    assert!(ai_local_consent_granted(&settings, "aiusage_claude"));
    assert!(ai_local_consent_granted(&settings, "Claude"));
    assert!(!ai_local_consent_granted(&settings, "aiusage_codex"));

    // API-key-only providers never need local consent.
    for provider in [
        "aiusage_deepseek",
        "aiusage_ollama",
        "aiusage_kimi",
        "aiusage_openrouter",
    ] {
        assert!(!ai_requires_local_consent(provider), "{provider}");
        assert!(ai_local_consent_granted(&settings, provider), "{provider}");
    }
    assert!(!ai_requires_local_consent("unknown-provider"));
    assert!(!ai_local_consent_granted(&settings, "unknown-provider"));
    assert!(!record_ai_local_consent(&mut settings, "unknown-provider"));
}

fn temp_home_with(tag: &str) -> PathBuf {
    let home = std::env::temp_dir().join(format!(
        "opentaskbar-ai-consent-test-{tag}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&home);
    home
}

#[test]
fn codex_file_token_is_read_only_with_consent() {
    let home = temp_home_with("codex");
    let codex_dir = home.join(".codex");
    std::fs::create_dir_all(&codex_dir).unwrap();
    std::fs::write(
        codex_dir.join("auth.json"),
        r#"{"tokens":{"access_token":"file-token","account_id":"acct-1"}}"#,
    )
    .unwrap();

    // Without consent the local file source must not be read at all; only a
    // DPAPI key saved in OpenTaskbar itself could be returned instead.
    let denied = read_provider_token_inner("aiusage_codex", Some(&home), None, false);
    assert_ne!(
        denied.as_ref().map(|(token, _)| token.as_str()),
        Some("file-token")
    );

    let allowed = read_provider_token_inner("aiusage_codex", Some(&home), None, true);
    assert_eq!(
        allowed,
        Some(("file-token".to_owned(), Some("acct-1".to_owned())))
    );
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn claude_file_token_is_read_only_with_consent() {
    let home = temp_home_with("claude");
    let claude_dir = home.join(".claude");
    std::fs::create_dir_all(&claude_dir).unwrap();
    std::fs::write(
        claude_dir.join(".credentials.json"),
        r#"{"claudeAiOauth":{"accessToken":"claude-file-token","subscriptionType":"max"}}"#,
    )
    .unwrap();

    let denied = read_provider_token_inner("aiusage_claude", Some(&home), None, false);
    assert_ne!(
        denied.as_ref().map(|(token, _)| token.as_str()),
        Some("claude-file-token")
    );

    let allowed = read_provider_token_inner("aiusage_claude", Some(&home), None, true);
    assert_eq!(
        allowed.map(|(token, _)| token),
        Some("claude-file-token".to_owned())
    );
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn account_identity_is_hidden_without_consent() {
    let home = temp_home_with("identity");
    let claude_dir = home.join(".claude");
    std::fs::create_dir_all(&claude_dir).unwrap();
    std::fs::write(
        claude_dir.join(".credentials.json"),
        r#"{"claudeAiOauth":{"accessToken":"secret","email":"alice@example.com"}}"#,
    )
    .unwrap();

    assert!(ai_account_identity_inner("aiusage_claude", Some(&home), None, false).is_empty());
    let allowed = ai_account_identity_inner("aiusage_claude", Some(&home), None, true);
    assert_eq!(allowed.email.as_deref(), Some("alice@example.com"));
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn auth_probe_without_consent_never_reports_local_sources() {
    // Deterministic on any machine: without consent the probe must not
    // consult env vars or CLI files, so it can never report them.
    for provider in AI_LOCAL_CREDENTIAL_PROVIDERS {
        let probe = ai_auth_probe_inner(provider, false);
        assert!(!probe.env_override, "{provider}");
        assert_ne!(probe.source, AiAuthSource::CliFile, "{provider}");
        assert_ne!(probe.source, AiAuthSource::Env, "{provider}");
        assert_ne!(probe.source, AiAuthSource::GhKeyring, "{provider}");
        assert_ne!(probe.source, AiAuthSource::CursorPkce, "{provider}");
    }
}

#[test]
fn ollama_usage_preserves_daily_totals_and_balance() {
    let mut detail = AiFullDetail {
        credits: Some(50.0),
        ..Default::default()
    };
    append_ollama_usage(
        &mut detail,
        r#"{"totals":{"request_count":15,"input_tokens":106000,"cached_input_tokens":46000,"output_tokens":13600,"usage_usd":0.01718}}"#,
    );
    let values: Vec<_> = detail
        .balance_rows
        .iter()
        .map(|row| row.1.as_str())
        .collect();
    assert_eq!(values, ["15", "106000", "46000", "13600", "$0.01718"]);
    append_ollama_usage(&mut detail, "invalid");
    assert_eq!(detail.credits, Some(50.0));
}

#[test]
fn balance_requests_share_retry_after_and_allow_authentication_retries() {
    let cooldown = Mutex::new(None);
    assert_eq!(
        balance_request(&cooldown, || Some((401, String::new(), None)))
            .unwrap()
            .0,
        401
    );
    assert_eq!(
        balance_request(&cooldown, || Some((429, String::new(), Some(120))))
            .unwrap()
            .2,
        Some(120)
    );
    let blocked = balance_request(&cooldown, || panic!("request during backoff")).unwrap();
    assert_eq!(blocked.0, 429);
    assert!(blocked.2.unwrap() >= 119);
}

#[test]
fn merge_ai_snapshot_never_carries_readings_across_credentials() {
    let previous = AiUsageSnapshot {
        credential_id: "fnv1a:aaaaaaaaaaaaaaa1".to_owned(),
        has_cred: true,
        data_at: Some(std::time::Instant::now()),
        windows: vec![AiWindowData {
            label: "5h".to_owned(),
            used: 0.4,
            reset_text: String::new(),
            reset_unix_ms: Some(i64::MAX),
        }],
        ..Default::default()
    };
    // Same credential: stale readings survive a failed fetch.
    let same = AiUsageSnapshot {
        credential_id: previous.credential_id.clone(),
        has_cred: true,
        ..Default::default()
    };
    let merged = merge_ai_snapshot(Some(&previous), same, 0);
    assert_eq!(merged.windows.len(), 1);
    // Rotated credential: the previous account's readings must not leak over.
    let rotated = AiUsageSnapshot {
        credential_id: "fnv1a:bbbbbbbbbbbbbbb2".to_owned(),
        has_cred: true,
        ..Default::default()
    };
    let merged = merge_ai_snapshot(Some(&previous), rotated, 0);
    assert!(merged.windows.is_empty());
    assert!(merged.data_at.is_none());
}

#[test]
fn opencode_go_in_the_cli_data_dir_takes_priority_over_legacy_auth() {
    let home = temp_home_with("opencode-go");
    let cli = home.join(".local/share/opencode");
    let legacy = home.join(".opencode");
    let xdg = home.join("xdg");
    std::fs::create_dir_all(&cli).unwrap();
    std::fs::create_dir_all(&legacy).unwrap();
    std::fs::write(legacy.join("auth.json"), r#"{"token":"fixture-legacy"}"#).unwrap();
    std::fs::write(
        cli.join("auth.json"),
        r#"{"opencode-go":{"type":"api","key":"fixture-go"}}"#,
    )
    .unwrap();
    let read = || opencode_token_from_files(Some(&home), None, None);
    assert_eq!(read().as_deref(), Some("fixture-go"));

    std::fs::write(
        legacy.join("auth.json"),
        r#"{"opencode-go":{"type":"api","key":"fixture-older-go"}}"#,
    )
    .unwrap();
    assert_eq!(read().as_deref(), Some("fixture-go"));

    std::fs::create_dir_all(xdg.join("opencode")).unwrap();
    std::fs::write(xdg.join("opencode/auth.json"), r#"{"token":"fixture-xdg"}"#).unwrap();
    assert_eq!(
        opencode_token_from_files(Some(&home), None, Some(&xdg)).as_deref(),
        Some("fixture-xdg")
    );

    std::fs::write(
        cli.join("auth.json"),
        r#"{"opencode-go":{"type":"oauth","access":"fixture-expired","expires":1},"opencode":{"key":"fixture-generic"}}"#,
    )
    .unwrap();
    assert_eq!(read().as_deref(), Some("fixture-older-go"));
    std::fs::remove_file(cli.join("auth.json")).unwrap();
    assert_eq!(read().as_deref(), Some("fixture-older-go"));
    std::fs::remove_dir_all(&home).unwrap();
}

#[test]
fn opencode_go_credentials_prefer_the_provider_entry_and_skip_expired_oauth() {
    let credentials = serde_json::json!({
        "opencode-go": {"type": "api", "key": "fixture-go"},
        "opencode-zen": {"type": "api", "key": "fixture-zen"},
        "token": "fixture-legacy"
    });
    assert_eq!(
        opencode_auth_token(&credentials).as_deref(),
        Some("fixture-go")
    );
    let exported = serde_json::json!([
        {"integrationID": "opencode-go", "value": {"type": "oauth", "access": "fixture-expired", "expires": 1}},
        {"integrationId": "opencode-go", "value": {"type": "api", "key": "fixture-active"}}
    ]);
    assert_eq!(
        opencode_auth_token(&exported).as_deref(),
        Some("fixture-active")
    );
    assert_eq!(
        opencode_auth_token(&serde_json::json!({"unrelated": {"key": "fixture-other"}})),
        None
    );
    assert_eq!(
        opencode_auth_token(&serde_json::json!({"opencode-go": {"type": "api", "key": " "}})),
        None
    );
}

#[test]
fn opencode_go_nested_percent_windows_agree_with_full_detail() {
    let root = serde_json::json!({"usage": {
        "rolling": {"status": "ok", "percent": 1, "resetsAt": "2030-01-01T00:00:00Z"},
        "weekly": {"status": "ok", "percent": 89, "resetsAt": "2030-01-02T00:00:00Z"},
        "monthly": {"status": "ok", "percent": 100, "resetsAt": "2030-01-03T00:00:00Z"}
    }});
    let windows: Vec<_> = opencode_windows(&root).collect();
    assert_eq!(windows.len(), 3);
    for (window, (label, expected)) in
        windows
            .iter()
            .zip([("5h", 0.01), ("7d", 0.89), ("30d", 1.0)])
    {
        assert_eq!(window.label, label);
        assert!((window.used - expected).abs() < 1e-6);
        assert!(window.reset_unix_ms.is_some());
    }
    let detail = parse_full_detail(&root.to_string(), "aiusage_opencode").unwrap();
    assert_eq!(detail.label, "30d");
    assert_eq!(detail.windows.len(), 3);
    assert!(ai_local_credential_source_hint("aiusage_opencode").contains("OPENCODE_AUTH_CONTENT"));
    assert!(ai_local_credential_source_hint("aiusage_opencode").contains("OPENCODE_ZEN_API_KEY"));
    assert!(ai_local_credential_source_hint("aiusage_opencode").contains("XDG_DATA_HOME"));
    assert_eq!(detail.used, windows[2].used);
    assert_eq!(detail.reset_unix_ms, windows[2].reset_unix_ms);
    assert!(
        opencode_windows(&serde_json::json!({"usage": {"rolling": {"status": "error"}}}))
            .next()
            .is_none()
    );
}

#[test]
fn opencode_token_sources_are_labeled_without_leaking_secrets_or_paths() {
    let cases = [
        (OpenCodeTokenSource::Env, "env"),
        (OpenCodeTokenSource::Dpapi, "dpapi"),
        (OpenCodeTokenSource::AuthContentEnv, "auth_content_env"),
        (OpenCodeTokenSource::XdgAuthJson, "xdg_auth_json"),
        (
            OpenCodeTokenSource::LocalShareAuthJson,
            "local_share_auth_json",
        ),
        (
            OpenCodeTokenSource::DotOpencodeAuthJson,
            "dot_opencode_auth_json",
        ),
        (
            OpenCodeTokenSource::LocalAppDataAuthJson,
            "local_appdata_auth_json",
        ),
    ];
    for (source, label) in cases {
        assert_eq!(source.as_str(), label);
    }

    let secret = "fixture-secret-value-never-log";
    let auth_content = serde_json::json!({"opencode-go": {"type": "api", "key": secret}});
    let (token, source) =
        opencode_token_from_auth_content(std::ffi::OsStr::new(&auth_content.to_string())).unwrap();
    assert_eq!(token, secret);
    assert_eq!(source, OpenCodeTokenSource::AuthContentEnv);
    assert!(!source.as_str().contains(secret));

    let root = temp_home_with("opencode-source");
    let home = root.join("home");
    let local = root.join("local");
    let xdg = root.join("xdg");
    let local_share_dir = home.join(".local/share/opencode");
    let dot_dir = home.join(".opencode");
    let local_appdata_dir = local.join("opencode");
    let xdg_dir = xdg.join("opencode");
    for dir in [&local_share_dir, &dot_dir, &local_appdata_dir, &xdg_dir] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let root_text = root.to_string_lossy().into_owned();
    let assert_clean_source = |source: OpenCodeTokenSource, expected: OpenCodeTokenSource| {
        assert_eq!(source, expected);
        let msg = format_opencode_usage_diagnostic(source, "HTTP 401 from the usage endpoint.");
        assert!(msg.contains(expected.as_str()));
        assert!(!msg.contains(secret));
        assert!(!msg.contains(&root_text));
    };

    let json = auth_content.to_string();
    std::fs::write(local_appdata_dir.join("auth.json"), &json).unwrap();
    let (_, source) =
        opencode_token_from_files_with_source(Some(&home), Some(&local), None).unwrap();
    assert_clean_source(source, OpenCodeTokenSource::LocalAppDataAuthJson);

    std::fs::write(dot_dir.join("auth.json"), &json).unwrap();
    let (_, source) =
        opencode_token_from_files_with_source(Some(&home), Some(&local), None).unwrap();
    assert_clean_source(source, OpenCodeTokenSource::DotOpencodeAuthJson);

    std::fs::write(local_share_dir.join("auth.json"), &json).unwrap();
    let (_, source) =
        opencode_token_from_files_with_source(Some(&home), Some(&local), None).unwrap();
    assert_clean_source(source, OpenCodeTokenSource::LocalShareAuthJson);

    // Non-Go fallback in ~/.local/share/opencode/auth.json still reports local_share_auth_json
    // once ~/.opencode/auth.json is absent.
    let generic_json = serde_json::json!({"opencode": {"type": "api", "key": secret}}).to_string();
    std::fs::remove_file(dot_dir.join("auth.json")).unwrap();
    std::fs::write(local_share_dir.join("auth.json"), &generic_json).unwrap();
    let (_, source) =
        opencode_token_from_files_with_source(Some(&home), Some(&local), None).unwrap();
    assert_clean_source(source, OpenCodeTokenSource::LocalShareAuthJson);

    std::fs::write(xdg_dir.join("auth.json"), &json).unwrap();
    let (_, source) =
        opencode_token_from_files_with_source(Some(&home), Some(&local), Some(&xdg)).unwrap();
    assert_clean_source(source, OpenCodeTokenSource::XdgAuthJson);

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn opencode_usage_diagnostic_formats_and_deduplicates_with_source() {
    let mut last = None;
    let first = format_opencode_usage_diagnostic(
        OpenCodeTokenSource::DotOpencodeAuthJson,
        "HTTP 401 from the usage endpoint.",
    );
    assert_eq!(
        first,
        "OpenCode usage (source=dot_opencode_auth_json): HTTP 401 from the usage endpoint."
    );
    assert_eq!(
        record_opencode_usage_diagnostic(&mut last, first.clone()),
        Some(first.clone())
    );
    assert_eq!(
        record_opencode_usage_diagnostic(&mut last, first.clone()),
        None
    );

    let switched_source = format_opencode_usage_diagnostic(
        OpenCodeTokenSource::LocalShareAuthJson,
        "HTTP 401 from the usage endpoint.",
    );
    assert_eq!(
        record_opencode_usage_diagnostic(&mut last, switched_source.clone()),
        Some(switched_source)
    );

    let changed_detail = format_opencode_usage_diagnostic(
        OpenCodeTokenSource::LocalShareAuthJson,
        OPENCODE_DIAG_NO_WINDOWS,
    );
    assert_eq!(
        record_opencode_usage_diagnostic(&mut last, changed_detail.clone()),
        Some(changed_detail)
    );

    last = None;
    assert_eq!(
        record_opencode_usage_diagnostic(&mut last, first.clone()),
        Some(first)
    );
}

#[test]
fn bounded_auth_readers_reject_oversized_files() {
    let home = temp_home_with("oversized-auth");
    let oversized_len = (MAX_AUTH_FILE_BYTES + 1) as usize;
    let pad = " ".repeat(oversized_len);

    let codex_dir = home.join(".codex");
    std::fs::create_dir_all(&codex_dir).unwrap();
    std::fs::write(
        codex_dir.join("auth.json"),
        format!(r#"{{"tokens":{{"access_token":"secret"}}}}{pad}"#),
    )
    .unwrap();
    assert!(!codex_cli_file_has_token(Some(&home)));
    assert_ne!(
        read_provider_token_inner("aiusage_codex", Some(&home), None, true)
            .as_ref()
            .map(|(t, _)| t.as_str()),
        Some("secret")
    );

    let claude_dir = home.join(".claude");
    std::fs::create_dir_all(&claude_dir).unwrap();
    std::fs::write(
        claude_dir.join(".credentials.json"),
        format!(r#"{{"claudeAiOauth":{{"accessToken":"secret"}}}}{pad}"#),
    )
    .unwrap();
    assert!(read_claude_token_in(&claude_dir, 0).is_none());
    assert!(claude_identity(Some(&home)).is_empty());

    let copilot_dir = home.join(".config").join("github-copilot");
    std::fs::create_dir_all(&copilot_dir).unwrap();
    std::fs::write(
        copilot_dir.join("apps.json"),
        format!(r#"{{"github.com":{{"oauth_token":"secret"}}}}{pad}"#),
    )
    .unwrap();
    assert!(copilot_cli_file_token(Some(&home), None).is_none());

    let gh_dir = home.join(".config").join("gh");
    std::fs::create_dir_all(&gh_dir).unwrap();
    std::fs::write(gh_dir.join("hosts.yml"), format!("github.com:\n{pad}")).unwrap();
    assert!(!gh_hosts_has_auth(Some(&home), None));

    let opencode_dir = home.join(".opencode");
    std::fs::create_dir_all(&opencode_dir).unwrap();
    std::fs::write(
        opencode_dir.join("auth.json"),
        format!(r#"{{"opencode":{{"type":"api","key":"secret"}}}}{pad}"#),
    )
    .unwrap();
    assert!(opencode_token_from_files(Some(&home), None, None).is_none());

    let _ = std::fs::remove_dir_all(&home);
}
