use super::*;

fn page_info() -> Value {
    json!({ "hasNextPage": false, "endCursor": null })
}

#[test]
fn resend_uses_rolling_seven_days_and_delivery_events() {
    let now = parse_utc_timestamp("2026-12-06T15:00:00Z").unwrap();
    let body = json!({ "data": [
        { "id": "a", "created_at": "2026-12-06 10:00:00.100+00", "last_event": "opened" },
        { "id": "b", "created_at": "2026-11-29T15:00:00Z", "last_event": "bounced" },
        { "id": "c", "created_at": "2026-11-29T14:59:59Z", "last_event": "delivered" },
        { "id": "d", "created_at": "2026-12-06T14:30:00Z", "last_event": "scheduled" }
    ], "has_more": true });
    let mut metrics = EmailMetrics::default();
    assert!(metrics.add_page(&parse(&body).unwrap(), now).unwrap());
    assert_eq!((metrics.sent, metrics.delivered), (2, 1));
    assert_eq!(metrics.statuses["bounced"], 1);
    assert!(parse::<EmailPage>(&json!({ "data": null })).is_err());
    let empty: EmailPage = parse(&json!({ "data": [], "has_more": false })).unwrap();
    let mut metrics = EmailMetrics::default();
    assert!(!metrics.add_page(&empty, now).unwrap());
    assert_eq!(metrics.sent, 0);
}

#[test]
fn linear_counts_past_the_first_page_and_limits_detail_rows() {
    let node = json!({"identifier": "OT-1", "title": "Fix task", "priority": 2,
        "state": {"name": "Underway", "type": "started"}});
    let (mut total, mut started, mut high, mut details) = (0, 0, 0, Vec::new());
    let first = json!({"nodes": vec![node; 50], "pageInfo": {
        "hasNextPage": true, "endCursor": "cursor"
    }});
    let second = json!({"nodes": [{"identifier":"OT-2", "title":"Add task", "priority": 0,
        "state":{"name":"Todo", "type":"unstarted"}}], "pageInfo": page_info()});
    assert_eq!(
        add_linear_page(
            parse(&first).unwrap(),
            &mut total,
            &mut started,
            &mut high,
            &mut details
        )
        .unwrap()
        .as_deref(),
        Some("cursor")
    );
    assert_eq!(
        add_linear_page(
            parse(&second).unwrap(),
            &mut total,
            &mut started,
            &mut high,
            &mut details
        ),
        Ok(None)
    );
    assert_eq!(
        (total, started, high, details.len()),
        (51, 50, 50, DETAILS_LIMIT)
    );
    let empty = json!({"nodes": [], "pageInfo": page_info()});
    let (mut total, mut started, mut high, mut details) = (0, 0, 0, Vec::new());
    assert_eq!(
        add_linear_page(
            parse(&empty).unwrap(),
            &mut total,
            &mut started,
            &mut high,
            &mut details
        ),
        Ok(None)
    );
    assert_eq!((total, started, high), (0, 0, 0));
    assert!(parse::<Connection<LinearIssue>>(&json!({"nodes": null})).is_err());
}

#[test]
fn supabase_metrics_sum_buckets_and_respect_analytics_permissions() {
    let bucket = json!({"total_auth_requests": 10, "total_realtime_requests": 1,
        "total_rest_requests": 89, "total_storage_requests": 0});
    let usage = json!({"result": [bucket.clone(), bucket]});
    assert_eq!(optional_analytics(Ok(usage)), Ok(Some(200)));
    assert_eq!(supabase_requests(&json!({"result": []})), Ok(0));
    assert_eq!(
        supabase_requests(&json!({"result": [{}]})),
        Err(Error::InvalidResponse)
    );
    assert_eq!(optional_analytics(Err(Error::Forbidden)), Ok(None));
    assert_eq!(optional_analytics(Err(Error::NotFound)), Ok(None));
    assert_eq!(
        optional_analytics(Err(Error::Unauthorized)),
        Err(Error::Unauthorized)
    );
    assert_eq!(
        optional_analytics(Err(Error::RateLimited(Duration::from_mins(15)))),
        Err(Error::RateLimited(Duration::from_mins(15)))
    );
    let project = json!({"name":"Project", "status":"ACTIVE_HEALTHY"});
    assert!(matches!(
        supabase_project(&project, "abcdefghijklmnopqrst", None),
        Ok(DeveloperData::Supabase { requests: None, .. })
    ));
    assert_eq!(
        supabase_project(&Value::Null, "", None),
        Err(Error::InvalidResponse)
    );
}

#[test]
fn github_pr_issues_extracts_open_counts_and_clickable_items() {
    let payload = json!({
        "viewer": { "login": "octocat" },
        "repository": {
            "pullRequests": {
                "totalCount": 3,
                "nodes": [
                    {
                        "number": 365,
                        "title": "Add developer widgets",
                        "url": "https://github.com/org/repo/pull/365",
                        "updatedAt": "2026-12-06T12:00:00Z",
                        "repository": { "nameWithOwner": "org/repo" }
                    },
                    null
                ]
            },
            "issues": {
                "totalCount": 12,
                "nodes": [
                    {
                        "number": 99,
                        "title": "Track star growth",
                        "url": "https://github.com/org/repo/issues/99",
                        "updatedAt": "2026-12-05T18:30:00Z",
                        "repository": { "nameWithOwner": "org/repo" }
                    }
                ]
            }
        }
    });
    let DeveloperData::GitHubNotifications {
        login,
        open_prs,
        open_issues,
        prs,
        issues,
    } = github_pr_issues(&payload).unwrap()
    else {
        panic!("Wrong variant");
    };
    assert_eq!(login, "octocat");
    assert_eq!((open_prs, open_issues), (3, 12));
    assert_eq!(prs.len(), 1);
    assert_eq!(prs[0].number, 365);
    assert_eq!(prs[0].repo, "org/repo");
    assert_eq!(prs[0].url, "https://github.com/org/repo/pull/365");
    assert_eq!(issues.len(), 1);
    assert_eq!(issues[0].number, 99);
    assert_eq!(github_pr_issues(&json!({})), Err(Error::InvalidResponse));
}

fn calendar(days: &Value, total: u64) -> Value {
    json!({"viewer": {"login": "octocat", "contributionsCollection": {"contributionCalendar": {
        "totalContributions": total, "weeks": [{"contributionDays": days}]
    }}}})
}

#[test]
fn github_streak_ends_today_or_yesterday_and_stops_at_a_gap() {
    let today = parse_day("2026-12-06").unwrap();
    for (now, yesterday, expected) in [(1, 2, 3), (0, 2, 2), (0, 0, 0), (3, 0, 1)] {
        let data = calendar(
            &json!([
                {"date":"2026-12-02", "contributionCount":5},
                {"date":"2026-12-04", "contributionCount":1},
                {"date":"2026-12-05", "contributionCount":yesterday},
                {"date":"2026-12-06", "contributionCount":now}
            ]),
            20,
        );
        let DeveloperData::GitHubActivity { streak, .. } = activity(&data, today).unwrap() else {
            panic!()
        };
        assert_eq!(streak, expected);
    }
}

#[test]
fn github_activity_computes_periods_streak_and_heatmap_grids() {
    let today = parse_day("2026-12-06").unwrap();
    let data = calendar(
        &json!([
            {"date":"2026-11-10", "contributionCount":10, "contributionLevel":"FOURTH_QUARTILE"},
            {"date":"2026-11-29", "contributionCount":99, "contributionLevel":"FOURTH_QUARTILE"},
            {"date":"2026-11-30", "contributionCount":5,  "contributionLevel":"SECOND_QUARTILE"},
            {"date":"2026-12-03", "contributionCount":0,  "contributionLevel":"NONE"},
            {"date":"2026-12-04", "contributionCount":3,  "contributionLevel":"FIRST_QUARTILE"},
            {"date":"2026-12-05", "contributionCount":6,  "contributionLevel":"THIRD_QUARTILE"},
            {"date":"2026-12-06", "contributionCount":0,  "contributionLevel":"NONE"},
            {"date":"2026-12-07", "contributionCount":99, "contributionLevel":"FOURTH_QUARTILE"}
        ]),
        345,
    );
    let DeveloperData::GitHubActivity {
        today: count,
        week,
        month,
        year,
        streak,
        dock_cells,
        flyout_cells,
        island_cells,
        island_start_day,
        ..
    } = activity(&data, today).unwrap()
    else {
        panic!("Wrong variant");
    };
    assert_eq!((count, week, month, year, streak), (0, 14, 123, 345, 2));
    assert_eq!(flyout_cells.len(), HEATMAP_FLYOUT_DAYS);
    assert_eq!(dock_cells.len(), HEATMAP_DOCK_DAYS);
    // The island card's longer window ends on the same days, explicit levels included.
    assert_eq!(island_cells.len(), HEATMAP_ISLAND_DAYS);
    assert_eq!(
        island_cells[HEATMAP_ISLAND_DAYS - HEATMAP_FLYOUT_DAYS..],
        flyout_cells[..]
    );
    assert_eq!(island_cells[HEATMAP_ISLAND_DAYS - 3..], [1, 3, 0]);
    assert_eq!(island_start_day, today - (HEATMAP_ISLAND_DAYS as i64 - 1));
    // Last 3 days: Dec 4 (level 1), Dec 5 (level 3), Dec 6 (level 0).
    assert_eq!(dock_cells[27], 1);
    assert_eq!(dock_cells[28], 3);
    assert_eq!(dock_cells[29], 0);
    assert!(matches!(
        activity(&calendar(&json!([]), 0), today),
        Ok(DeveloperData::GitHubActivity {
            today: 0,
            week: 0,
            month: 0,
            year: 0,
            streak: 0,
            ..
        })
    ));
    assert_eq!(
        activity(
            &calendar(&json!([{"date":"2026-02-30", "contributionCount":1}]), 1),
            today
        ),
        Err(Error::InvalidResponse)
    );
}

#[test]
fn github_stars_computes_growth_windows_series_and_top_repos() {
    let now = parse_utc_timestamp("2026-12-06T12:00:00Z").unwrap();
    let first = json!({
        "viewer": { "login": "octocat" },
        "repository": {
            "nameWithOwner": "octocat/rising",
            "url": "https://github.com/octocat/rising",
            "stargazerCount": 25,
            "stargazers": {
                "edges": [
                    { "starredAt": "2026-11-20T12:00:00Z" },
                    { "starredAt": "2026-12-04T12:00:00Z" },
                    { "starredAt": "2026-12-06T08:00:00Z" },
                    { "starredAt": "2026-12-06T11:30:00Z" }
                ]
            }
        }
    });
    let mut acc = StarsAccumulator::default();
    acc.add_repo(&first, now).unwrap();
    let DeveloperData::GitHubOverview {
        login,
        stars,
        day_growth,
        week_growth,
        month_growth,
        year_growth,
        day_series,
        week_series,
        month_series,
        year_series,
        top_repos,
    } = acc.finish(now)
    else {
        panic!("Wrong variant");
    };
    assert_eq!(login, "octocat");
    assert_eq!(stars, 25);
    assert_eq!(
        (day_growth, week_growth, month_growth, year_growth),
        (2, 3, 4, 4)
    );
    assert_eq!(day_series.last().copied(), Some(2));
    assert_eq!(week_series.last().copied(), Some(3));
    assert_eq!(month_series.last().copied(), Some(4));
    assert_eq!(year_series.last().copied(), Some(4));
    assert_eq!(top_repos.len(), 1);
    assert_eq!(top_repos[0].name, "octocat/rising");
    assert_eq!(top_repos[0].recent_growth, 4);
}

#[test]
fn leetcode_extracts_stats_ranking_and_submission_heatmap() {
    let today = parse_day("2026-12-06").unwrap();
    let ts_today = today * SECONDS_PER_DAY;
    let ts_yesterday = (today - 1) * SECONDS_PER_DAY;
    let cal_str = format!("{{\"{ts_yesterday}\": 2, \"{ts_today}\": 8}}");
    let mut data = json!({
        "matchedUser": {
            "username": "coder",
            "profile": { "ranking": 14280 },
            "userCalendar": {
                "streak": 3,
                "totalActiveDays": 84,
                "submissionCalendar": cal_str
            },
            "submitStatsGlobal": {
                "acSubmissionNum": [
                    {"difficulty":"All","count":12},
                    {"difficulty":"Easy","count":4},
                    {"difficulty":"Medium","count":5},
                    {"difficulty":"Hard","count":3}
                ]
            }
        }
    });
    let DeveloperData::LeetCode {
        username,
        solved,
        easy,
        medium,
        hard,
        streak,
        active,
        ranking,
        dock_cells,
        flyout_cells,
    } = leetcode(&data, today).unwrap()
    else {
        panic!("Wrong variant");
    };
    assert_eq!(username, "coder");
    assert_eq!(
        (solved, easy, medium, hard, streak, active),
        (12, 4, 5, 3, 3, 84)
    );
    assert_eq!(ranking, Some(14_280));
    assert_eq!(flyout_cells.len(), HEATMAP_FLYOUT_DAYS);
    assert_eq!(dock_cells[28], 1); // 2 out of max 8 -> level 1
    assert_eq!(dock_cells[29], 4); // 8 out of max 8 -> level 4

    data["matchedUser"]["submitStatsGlobal"]["acSubmissionNum"] = json!([]);
    data["matchedUser"]["profile"] = json!({"ranking": 0});
    data["matchedUser"]["userCalendar"] =
        json!({"streak":0,"totalActiveDays":0,"submissionCalendar":"{}"});
    assert!(matches!(
        leetcode(&data, today),
        Ok(DeveloperData::LeetCode {
            solved: 0,
            streak: 0,
            active: 0,
            ranking: None,
            ..
        })
    ));
    assert_eq!(
        leetcode(&json!({"matchedUser":null}), today),
        Err(Error::NotFound)
    );
    assert_eq!(
        leetcode(&json!({"matchedUser":{}}), today),
        Err(Error::InvalidResponse)
    );
}

#[test]
fn shared_transport_handles_authentication_rate_limits_and_malformed_json() {
    for (status, delay, expected) in [
        (401, None, Error::Unauthorized),
        (403, None, Error::Forbidden),
        (403, Some(900), Error::RateLimited(Duration::from_mins(15))),
        (429, None, Error::RateLimited(Duration::from_mins(5))),
        (429, Some(600), Error::RateLimited(Duration::from_mins(10))),
        // Absurd Retry-After values are clamped to one hour so a faulty
        // proxy cannot park the widget for years.
        (
            429,
            Some(999_999_999),
            Error::RateLimited(Duration::from_hours(1)),
        ),
        (
            403,
            Some(u32::MAX),
            Error::RateLimited(Duration::from_hours(1)),
        ),
        (200, None, Error::InvalidResponse),
    ] {
        assert_eq!(
            checked_reply(Some((status, "<html>".to_owned(), delay))),
            Err(expected)
        );
    }
    assert_eq!(checked_reply(None), Err(Error::Unavailable));
    assert_eq!(
        graphql_data(json!({"data":{}, "errors":[{"extensions":{"code":"RATELIMITED"}}]})),
        Err(Error::RateLimited(Duration::from_mins(5)))
    );
}

#[test]
fn github_credentials_are_shared_and_inputs_cannot_inject_headers_or_paths() {
    for widget in [
        DeveloperWidget::GitHubNotifications,
        DeveloperWidget::GitHubActivity,
        DeveloperWidget::GitHubOverview,
    ] {
        assert_eq!(widget.secret_key(), Some("dev_github_token"));
        assert_eq!(widget.group(), DeveloperWidget::GitHubNotifications);
    }
    assert!(valid_developer_secret("ghp_example"));
    assert!(!valid_developer_secret("a\r\nHeader: b"));
    assert!(DeveloperWidget::Supabase.valid_account("abcdefghijklmnopqrst"));
    assert!(!DeveloperWidget::Supabase.valid_account("../projects"));
    assert!(DeveloperWidget::LeetCode.valid_account("coder_42"));
    assert!(!DeveloperWidget::LeetCode.valid_account(""));
}

#[test]
fn linear_flags_only_urgent_and_high_priority_issues() {
    let issues: Connection<LinearIssue> = parse(&json!({ "nodes": [
        {"identifier":"OT-1","title":"Urgent","priority":1,"state":{"name":"Todo","type":"unstarted"}},
        {"identifier":"OT-2","title":"High","priority":2,"state":{"name":"Todo","type":"unstarted"}},
        {"identifier":"OT-3","title":"Normal","priority":3,"state":{"name":"Todo","type":"unstarted"}},
        {"identifier":"OT-4","title":"None","state":{"name":"Todo","type":"unstarted"}}
    ], "pageInfo": page_info() }))
    .unwrap();
    let (mut total, mut started, mut high, mut details) = (0, 0, 0, Vec::new());
    assert_eq!(
        add_linear_page(issues, &mut total, &mut started, &mut high, &mut details),
        Ok(None)
    );
    assert_eq!((total, started, high), (4, 0, 2));
    assert_eq!(details[3].priority, None);
}

#[test]
fn supabase_project_keeps_the_region_and_resend_domains_stay_optional() {
    let project = json!({
        "name": "Project",
        "status": "ACTIVE_HEALTHY",
        "region": "eu-central-1"
    });
    assert!(matches!(
        supabase_project(&project, "abcdefghijklmnopqrst", None),
        Ok(DeveloperData::Supabase { region: Some(region), .. }) if region == "eu-central-1"
    ));
    let paused = json!({"name": "Project", "status": "INACTIVE", "region": ""});
    assert!(matches!(
        supabase_project(&paused, "abcdefghijklmnopqrst", None),
        Ok(DeveloperData::Supabase { region: None, .. })
    ));
    assert_eq!(
        optional_domains(Ok(json!({"data": [{"name": "a.dev"}, {"name": "b.dev"}]}))),
        Some(2)
    );
    assert_eq!(optional_domains(Ok(json!({"data": []}))), Some(0));
    assert_eq!(optional_domains(Ok(json!({"message": "no"}))), None);
    assert_eq!(optional_domains(Err(Error::Forbidden)), None);
}

#[test]
fn saved_pat_wins_over_the_github_cli_token() {
    let credential = pick_developer_credential(Some("ghp_saved".to_owned()), || {
        Some("gho_from_cli".to_owned())
    })
    .expect("a saved PAT is always accepted");
    assert_eq!(credential.token(), "ghp_saved");
    assert_eq!(credential.source(), DeveloperAuthSource::SavedSecret);
    assert!(!credential.via_github_cli());
}

#[test]
fn github_cli_token_is_used_when_no_pat_is_saved() {
    let credential = pick_developer_credential(None, || Some("gho_from_cli".to_owned()))
        .expect("the CLI login covers the GitHub widgets");
    assert_eq!(credential.token(), "gho_from_cli");
    assert_eq!(credential.source(), DeveloperAuthSource::GitHubCli);
    assert!(credential.via_github_cli());
    // An invalid saved value never wins over a usable CLI login.
    let credential = pick_developer_credential(Some("bad\r\ntoken".to_owned()), || {
        Some("gho_from_cli".to_owned())
    });
    assert!(credential.is_some_and(|credential| credential.via_github_cli()));
}

#[test]
fn missing_empty_or_malformed_tokens_stay_unconfigured() {
    // `DeveloperCredential` deliberately has no `Debug`, so assert on presence only.
    // No saved PAT and no CLI login: the widget keeps asking for configuration.
    assert!(pick_developer_credential(None, || None).is_none());
    // A blank CLI stdout (signed out) and an invalid value are both rejected.
    assert!(pick_developer_credential(None, || Some(String::new())).is_none());
    assert!(pick_developer_credential(None, || Some("bad token".to_owned())).is_none());
    assert!(pick_developer_credential(Some("bad\ntoken".to_owned()), || None).is_none());
}

#[test]
fn resend_pages_bucket_1d_7d_30d_and_report_truncation() {
    let now = parse_utc_timestamp("2026-12-26T12:00:00Z").expect("now");
    let page = EmailPage {
        data: vec![
            Email {
                id: "1".to_owned(),
                created_at: "2026-12-26T10:00:00Z".to_owned(),
                last_event: "delivered".to_owned(),
            },
            Email {
                id: "2".to_owned(),
                created_at: "2026-12-22T10:00:00Z".to_owned(),
                last_event: "bounced".to_owned(),
            },
            Email {
                id: "3".to_owned(),
                created_at: "2026-12-05T10:00:00Z".to_owned(),
                last_event: "opened".to_owned(),
            },
            Email {
                id: "4".to_owned(),
                created_at: "2026-12-26T09:00:00Z".to_owned(),
                last_event: "failed".to_owned(),
            },
        ],
        has_more: true,
    };
    let w = bucket_resend_pages(&[page], now, true).expect("bucket");
    assert_eq!((w.day_1.sent, w.day_1.delivered), (1, 1));
    assert_eq!((w.day_7.sent, w.day_7.delivered), (2, 1));
    assert_eq!((w.day_30.sent, w.day_30.delivered), (3, 2));
    assert!(w.truncated);
}

#[test]
fn supabase_api_counts_preserve_service_breakdown_and_timestamps() {
    let payload = json!({
        "result": [
            {
                "timestamp": "2026-12-26T10:00:00Z",
                "total_auth_requests": 10,
                "total_realtime_requests": 5,
                "total_rest_requests": 100,
                "total_storage_requests": 3
            },
            {
                "timestamp": "2026-12-26T11:00:00Z",
                "total_auth_requests": 2,
                "total_realtime_requests": 0,
                "total_rest_requests": 20,
                "total_storage_requests": 1
            }
        ]
    });
    let b = parse_supabase_api_breakdown(&payload).expect("breakdown");
    assert_eq!((b.auth, b.realtime, b.rest, b.storage), (12, 5, 120, 4));
    assert_eq!(b.total(), 141);
    assert_eq!(
        b.buckets,
        vec![
            ("2026-12-26T10:00:00Z".to_owned(), 118),
            ("2026-12-26T11:00:00Z".to_owned(), 23),
        ]
    );
}
