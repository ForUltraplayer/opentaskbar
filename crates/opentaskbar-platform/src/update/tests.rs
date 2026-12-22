use super::*;

#[test]
fn parses_newer_release_and_selects_arch_asset() {
    let json = r#"{
          "tag_name":"v0.4.1-stable",
          "html_url":"https://github.com/alztrk/opentaskbar/releases/tag/v0.4.1-stable",
          "assets":[
            {"name":"OpenTaskbar-x86.exe","browser_download_url":"https://x/86.exe","size":123,"digest":"sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"},
            {"name":"OpenTaskbar-x64.exe","browser_download_url":"https://x/64.exe","size":456,"digest":"sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"}
          ]
        }"#;
    let release = parse_release(json).unwrap();
    assert_eq!(release.version, "v0.4.1-stable");
    assert_eq!(release.tag, "v0.4.1-stable");
    let expected = if cfg!(target_arch = "x86_64") {
        "https://x/64.exe"
    } else {
        "https://x/86.exe"
    };
    assert_eq!(release.download_url.as_deref(), Some(expected));
}

#[test]
fn selects_both_legacy_versioned_and_fixed_short_asset_names() {
    // Releases published before the fixed short names still use
    // `OpenTaskbar-<tag>-win-<arch>.exe`; updater must keep selecting from those.
    let legacy = r#"{
          "tag_name":"v0.4.2-stable",
          "assets":[
            {"name":"OpenTaskbar-v0.4.2-stable-win-x86.exe","browser_download_url":"https://x/legacy86.exe","size":1,"digest":"sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"},
            {"name":"OpenTaskbar-v0.4.2-stable-win-x64.exe","browser_download_url":"https://x/legacy64.exe","size":1,"digest":"sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"}
          ]
        }"#;
    let fixed = r#"{
          "tag_name":"v0.4.3-stable",
          "assets":[
            {"name":"OpenTaskbar-x86.exe","browser_download_url":"https://x/fixed86.exe","size":1,"digest":"sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"},
            {"name":"OpenTaskbar-x64.exe","browser_download_url":"https://x/fixed64.exe","size":1,"digest":"sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"}
          ]
        }"#;
    for (json, x64_url, x86_url) in [
        (legacy, "https://x/legacy64.exe", "https://x/legacy86.exe"),
        (fixed, "https://x/fixed64.exe", "https://x/fixed86.exe"),
    ] {
        let root: Value = serde_json::from_str(json).unwrap();
        let assets = root["assets"].as_array().unwrap();
        assert_eq!(
            select_asset(assets, "x64", root["tag_name"].as_str().unwrap()).unwrap()["browser_download_url"],
            x64_url
        );
        assert_eq!(
            select_asset(assets, "x86", root["tag_name"].as_str().unwrap()).unwrap()["browser_download_url"],
            x86_url
        );
    }
}

#[test]
fn asset_selection_rejects_unbound_executables_and_unversioned_architecture() {
    let assets: Vec<Value> = serde_json::from_str(
        r#"[{"name":"OpenTaskbar.exe"},{"name":"OpenTaskbar-x86.exe"},{"name":"OpenTaskbar-v9.9.9-win-x64.exe"},{"name":"Other-x64.exe"}]"#,
    )
    .unwrap();
    assert!(select_asset(&assets, "x64", "v1.2.3").is_none());
    assert!(select_asset(&assets, "x86", "v1.2.3").is_some());
    assert_eq!(release_page_for_tag("v1.2.3/../../other"), releases_page());
}

#[test]
fn channel_upgrade_rules_and_legacy_compatibility() {
    let dev = Version::parse("v0.3.5-dev").unwrap();
    let dev2 = Version::parse("v0.3.5-dev.2").unwrap();
    let stable = Version::parse("v0.3.5-stable").unwrap();
    let legacy = Version::parse("v0.3.5").unwrap();
    let legacy_old = Version::parse("v0.3.4").unwrap();
    let next_dev = Version::parse("v0.3.6-dev").unwrap();
    let next_stable = Version::parse("v0.3.6-stable").unwrap();

    assert_eq!(stable, legacy);
    assert!(dev2.is_update_for(dev));
    assert!(stable.is_update_for(dev));
    assert!(stable.is_update_for(dev2));
    assert!(next_dev.is_update_for(dev));
    assert!(!legacy_old.is_update_for(dev));
    assert!(!dev.is_update_for(dev));

    // Stable installs never switch to dev prereleases, even for a higher base version.
    assert!(!dev.is_update_for(stable));
    assert!(!next_dev.is_update_for(stable));
    assert!(!legacy.is_update_for(stable));
    assert!(next_stable.is_update_for(stable));
    assert!(stable.is_update_for(legacy_old));
    assert!(is_newer_for("v0.3.5-stable", dev));
    assert!(!is_newer_for("v0.3.6-dev", stable));
}

#[test]
fn dev_release_list_skips_drafts_and_picks_highest_candidate() {
    let current_dev = Version::parse("v0.3.5-dev").unwrap();
    let list = r#"[
          {"tag_name":"v0.3.7-dev","draft":true,"prerelease":true},
          {"tag_name":"v0.3.5-dev","draft":false,"prerelease":true},
          {"tag_name":"v0.3.5-stable","draft":false,"prerelease":false,"html_url":"https://example.com/stable"},
          {"tag_name":"v0.3.6-dev","draft":false,"prerelease":true,"html_url":"https://example.com/dev"}
        ]"#;
    let release = parse_releases_list(list, current_dev).unwrap();
    assert_eq!(release.version, "v0.3.6-dev");

    // Same list when only v0.3.5-stable is newer than v0.3.5-dev.
    let graduate = r#"[
          {"tag_name":"v0.3.5-stable","draft":false,"prerelease":false},
          {"tag_name":"v0.3.5-dev","draft":false,"prerelease":true}
        ]"#;
    let grad_release = parse_releases_list(graduate, current_dev).unwrap();
    assert_eq!(grad_release.version, "v0.3.5-stable");

    // Stable install ignores dev entries even if passed a list.
    let current_stable = Version::parse("v0.3.5-stable").unwrap();
    assert!(parse_releases_list(list, current_stable).is_none());
}

#[test]
fn ignores_older_or_invalid_versions() {
    assert!(parse_release(r#"{"tag_name":"v0.1.0"}"#).is_none());
    assert!(parse_release(r#"{"tag_name":"v0.3.5-"}"#).is_none());
    assert!(parse_release(r#"{"tag_name":"nightly"}"#).is_none());
}

#[test]
fn rejects_invalid_digests_and_batch_values() {
    assert!(!valid_digest(Some("sha256:abc")));
    assert!(!valid_digest(None));
    assert!(valid_digest(Some(
        "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
    )));
    #[cfg(not(feature = "store"))]
    {
        assert_eq!(
            escape_batch("C:\\path\\100%\\app.exe").unwrap(),
            "C:\\path\\100%%\\app.exe"
        );
        assert!(escape_batch("bad\"quote").is_err());
    }
}

#[test]
fn commit_releases_use_publication_order_not_hash_order() {
    let current = Version::parse("v0.3.5-abcdef12").unwrap();
    let newer = Version::parse("v0.3.5-0123abcd").unwrap();
    assert_eq!(newer.to_string(), "0.3.5-0123abcd");
    assert!(!newer.is_update_for(current));
    assert!(!current.is_update_for(newer));
    let releases = r#"[
        {"tag_name":"v0.3.5-ffffffff","prerelease":true,"published_at":"2026-11-28T10:00:00Z"},
        {"tag_name":"v0.3.5-0123abcd","prerelease":true,"published_at":"2026-11-30T10:00:00Z"},
        {"tag_name":"v0.3.5-abcdef12","prerelease":true,"published_at":"2026-11-29T10:00:00Z"},
        {"tag_name":"v0.3.5-11111111","prerelease":true,"published_at":"2026-11-29T12:00:00Z"}
    ]"#;
    assert_eq!(
        parse_releases_list(releases, current).unwrap().tag,
        "v0.3.5-0123abcd"
    );
    assert!(parse_releases_list(releases, newer).is_none());
    let legacy = Version::parse("v0.3.5-dev.2").unwrap();
    assert_eq!(
        parse_releases_list(releases, legacy).unwrap().tag,
        "v0.3.5-0123abcd"
    );
    let stable = Version::parse("v0.3.5-stable").unwrap();
    assert!(parse_releases_list(releases, stable).is_none());
    assert!(stable.is_update_for(current));
    assert!(!legacy.is_update_for(current));
}

#[test]
fn missing_installed_commit_requires_publication_baseline() {
    let current = Version::parse("v0.3.5-abcdef12").unwrap();
    let releases = r#"[{"tag_name":"v0.3.5-0123abcd","prerelease":true,"published_at":"2026-11-30T10:00:00Z"}]"#;
    assert!(parse_releases_list(releases, current).is_none());
    assert_eq!(
        parse_releases_list_with_date(releases, current, Some("2026-11-29T10:00:00Z"))
            .unwrap()
            .tag,
        "v0.3.5-0123abcd"
    );
    assert!(
        parse_releases_list_with_date(releases, current, Some("2026-12-01T10:00:00Z")).is_none()
    );
}
