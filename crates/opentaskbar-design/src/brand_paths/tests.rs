use super::{
    GIT_BRANCH_PATH, GITHUB_ISSUE_PATH, GITHUB_PR_PATH, GITHUB_STAR_PATH, brand_path_data,
    parse_stream_geometry,
};

#[test]
fn all_reference_brand_logos_parse_cleanly() {
    let ids = [
        "aiusage_claude",
        "aiusage_codex",
        "aiusage_opencode",
        "aiusage_copilot",
        "aiusage_deepseek",
        "aiusage_ollama",
        "aiusage_kimi",
        "aiusage_openrouter",
        "aiusage_cursor",
        "dev_plausible",
        "dev_datafast",
        "dev_dub",
        "social_youtube",
        "dev_resend",
        "dev_linear",
        "dev_supabase",
        "dev_github_notifications",
        "dev_leetcode",
        "gitstatus",
        "githubactivity",
        "kick",
    ];
    for id in ids {
        let raw = brand_path_data(id).expect("missing brand path");
        let (_, ops, consumed) = parse_stream_geometry(raw);
        assert_eq!(
            consumed,
            raw.len(),
            "parser stopped early for {id} at {consumed}/{}",
            raw.len()
        );
        assert!(
            ops.len() >= 5,
            "expected non-trivial path ops for {id}, got {}",
            ops.len()
        );
    }
    for (name, raw) in [
        ("GITHUB_PR_PATH", GITHUB_PR_PATH),
        ("GITHUB_ISSUE_PATH", GITHUB_ISSUE_PATH),
        ("GITHUB_STAR_PATH", GITHUB_STAR_PATH),
        ("GIT_BRANCH_PATH", GIT_BRANCH_PATH),
    ] {
        let (_, ops, consumed) = parse_stream_geometry(raw);
        assert_eq!(
            consumed,
            raw.len(),
            "parser stopped early for {name} at {consumed}/{}",
            raw.len()
        );
        assert!(ops.len() >= 5);
    }
}

#[test]
fn all_eight_finance_brand_logos_parse_cleanly() {
    let ids = [
        "fin_total_revenue",
        "fin_stripe",
        "fin_polar",
        "fin_lemon_squeezy",
        "fin_paddle",
        "fin_gumroad",
        "fin_dodo",
        "fin_shopify",
    ];
    let mut seen = std::collections::HashSet::new();
    for id in ids {
        let raw = brand_path_data(id).expect("missing finance brand path");
        assert!(seen.insert(raw), "duplicate finance brand path for {id}");
        let (_, ops, consumed) = parse_stream_geometry(raw);
        assert_eq!(
            consumed,
            raw.len(),
            "parser stopped early for {id} at {consumed}/{}",
            raw.len()
        );
        assert!(
            ops.len() >= 5,
            "expected non-trivial path ops for {id}, got {}",
            ops.len()
        );
    }
}

#[test]
fn malformed_path_data_is_rejected_instead_of_drawn_partially() {
    // `build_path_geometry` now refuses input the parser could not fully
    // consume. These all stop early with a partially built op list.
    for bad in ["M0 0 X10 10", "M0 0 L10 10 Z Q ? 1"] {
        let (_, _, consumed) = parse_stream_geometry(bad);
        assert!(
            consumed != bad.len(),
            "{bad:?} was fully consumed; expected malformed input"
        );
    }
    // Valid input is still fully consumed.
    let (_, _, consumed) = parse_stream_geometry("M0 0 L10 10 Z");
    assert_eq!(consumed, "M0 0 L10 10 Z".len());
}
