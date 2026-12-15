use super::*;
use crate::settings::{DockAppGroup, DockSettings};

fn group(id: &str, name: &str, members: &[&str]) -> DockAppGroup {
    DockAppGroup {
        id: id.to_owned(),
        name: name.to_owned(),
        executable_paths: members.iter().map(|m| (*m).to_owned()).collect(),
    }
}

fn draft(group_id: Option<&str>, name: &str, members: &[&str]) -> AppGroupDraft {
    AppGroupDraft {
        group_id: group_id.map(str::to_owned),
        name: name.to_owned(),
        members: members.iter().map(|m| (*m).to_owned()).collect(),
    }
}

#[test]
fn validate_rejects_blank_name() {
    assert_eq!(
        validate_draft(&draft(None, "   ", &["a.exe"])),
        Err(AppGroupDraftError::EmptyName)
    );
}

#[test]
fn validate_rejects_too_long_name_by_character_count() {
    let exactly = "a".repeat(GROUP_NAME_MAX_CHARS);
    assert!(validate_draft(&draft(None, &exactly, &["a.exe"])).is_ok());

    // 65 multi-byte characters must fail even though the byte length is larger.
    let too_long: String = std::iter::repeat_n('é', GROUP_NAME_MAX_CHARS + 1).collect();
    assert_eq!(
        validate_draft(&draft(None, &too_long, &["a.exe"])),
        Err(AppGroupDraftError::NameTooLong)
    );
}

#[test]
fn validate_requires_at_least_one_non_blank_member() {
    assert_eq!(
        validate_draft(&draft(None, "Tools", &[])),
        Err(AppGroupDraftError::NoMembers)
    );
    assert_eq!(
        validate_draft(&draft(None, "Tools", &["  ", ""])),
        Err(AppGroupDraftError::NoMembers)
    );
    assert!(validate_draft(&draft(None, "Tools", &["a.exe"])).is_ok());
}

#[test]
fn upsert_creates_trimmed_slug_group_with_deduped_members() {
    let mut settings = DockSettings::default();
    let created = upsert_group(
        &mut settings,
        &draft(None, "  My Tools  ", &[" C:\\A.exe ", "c:\\a.exe", "B.exe"]),
    )
    .unwrap();

    assert_eq!(created, "my-tools");
    let saved = &settings.app_groups[0];
    assert_eq!(saved.id, "my-tools");
    assert_eq!(saved.name, "My Tools");
    assert_eq!(saved.executable_paths, vec!["C:\\A.exe", "B.exe"]);
    assert!(!settings.validate().contains(&"AppGroupsInvalid"));
}

#[test]
fn upsert_edit_renames_and_moves_members_out_of_other_groups() {
    let mut settings = DockSettings {
        app_groups: vec![
            group("left", "Left", &["a.exe", "keep.exe"]),
            group("right", "Right", &["old.exe"]),
        ],
        ..DockSettings::default()
    };

    let id = upsert_group(
        &mut settings,
        &draft(Some("right"), "Renamed", &["old.exe", "A.EXE", "new.exe"]),
    )
    .unwrap();

    assert_eq!(id, "right");
    let right = settings
        .app_groups
        .iter()
        .find(|g| g.id == "right")
        .unwrap();
    assert_eq!(right.name, "Renamed");
    assert_eq!(right.executable_paths, vec!["old.exe", "A.EXE", "new.exe"]);
    // `a.exe` moved away from `left`, which keeps its other member.
    let left = settings.app_groups.iter().find(|g| g.id == "left").unwrap();
    assert_eq!(left.executable_paths, vec!["keep.exe"]);
    assert!(!settings.validate().contains(&"AppGroupsInvalid"));
}

#[test]
fn upsert_drops_a_group_emptied_by_moving_its_only_member() {
    let mut settings = DockSettings {
        app_groups: vec![
            group("source", "Source", &["solo.exe"]),
            group("target", "Target", &["other.exe"]),
        ],
        ..DockSettings::default()
    };

    upsert_group(
        &mut settings,
        &draft(Some("target"), "Target", &["other.exe", "solo.exe"]),
    )
    .unwrap();

    assert_eq!(settings.app_groups.len(), 1);
    assert_eq!(settings.app_groups[0].id, "target");
    assert!(!settings.validate().contains(&"AppGroupsInvalid"));
}

#[test]
fn upsert_unknown_group_is_rejected() {
    let mut settings = DockSettings {
        app_groups: vec![group("known", "Known", &["a.exe"])],
        ..DockSettings::default()
    };
    assert_eq!(
        upsert_group(&mut settings, &draft(Some("missing"), "X", &["a.exe"])),
        Err(AppGroupDraftError::UnknownGroup)
    );
}

#[test]
fn unique_group_id_slugifies_and_avoids_collisions() {
    let settings = DockSettings {
        app_groups: vec![group("tools", "Tools", &["a.exe"])],
        ..DockSettings::default()
    };

    assert_eq!(unique_group_id(&settings, "Tools"), "group-2");
    assert_eq!(unique_group_id(&settings, "New Group"), "new-group");
    // Non-alphanumeric-only slugs fall back to `group-N`.
    assert_eq!(unique_group_id(&settings, "!!!"), "group-2");
    assert_eq!(unique_group_id(&settings, ""), "group-2");
}

#[test]
fn unique_group_id_keeps_going_while_suffixes_collide() {
    let settings = DockSettings {
        app_groups: vec![
            group("tools", "Tools", &["a.exe"]),
            group("group-2", "Group 2", &["b.exe"]),
            group("group-3", "Group 3", &["c.exe"]),
        ],
        ..DockSettings::default()
    };
    assert_eq!(unique_group_id(&settings, "Tools"), "group-4");
}

#[test]
fn ungroup_pins_members_without_pin_order() {
    let mut settings = DockSettings {
        app_groups: vec![group("g", "G", &["a.exe", "b.exe"])],
        user_unpinned_apps: vec!["B.EXE".to_owned()],
        ..DockSettings::default()
    };

    assert!(ungroup(&mut settings, "g"));

    assert_eq!(settings.app_groups.len(), 0);
    assert_eq!(settings.user_pinned_apps, vec!["a.exe", "b.exe"]);
    assert_eq!(settings.user_unpinned_apps.len(), 0);
    assert!(!settings.validate().contains(&"AppGroupsInvalid"));
}

#[test]
fn ungroup_returns_false_for_unknown_group() {
    let mut settings = DockSettings::default();
    assert!(!ungroup(&mut settings, "missing"));
}

#[test]
fn ungroup_inserts_members_at_the_group_token_in_pin_order() {
    let mut settings = DockSettings {
        app_groups: vec![group("mygroup", "My Group", &["c.exe", "d.exe"])],
        pin_order: Some(vec![
            "a.exe".to_owned(),
            "group:mygroup".to_owned(),
            "b.exe".to_owned(),
        ]),
        ..DockSettings::default()
    };

    assert!(ungroup(&mut settings, "mygroup"));

    assert_eq!(
        settings.pin_order,
        Some(vec![
            "a.exe".to_owned(),
            "c.exe".to_owned(),
            "d.exe".to_owned(),
            "b.exe".to_owned(),
        ])
    );
}

#[test]
fn ungroup_appends_members_when_no_token_is_stored() {
    let mut settings = DockSettings {
        app_groups: vec![group("g", "G", &["c.exe", "d.exe"])],
        pin_order: Some(vec!["a.exe".to_owned()]),
        ..DockSettings::default()
    };

    assert!(ungroup(&mut settings, "g"));

    assert_eq!(
        settings.pin_order,
        Some(vec![
            "a.exe".to_owned(),
            "c.exe".to_owned(),
            "d.exe".to_owned(),
        ])
    );
}

#[test]
fn ungroup_does_not_duplicate_an_already_pinned_member() {
    let mut settings = DockSettings {
        app_groups: vec![group("g", "G", &["c.exe", "d.exe"])],
        user_pinned_apps: vec!["c.exe".to_owned()],
        pin_order: Some(vec!["c.exe".to_owned()]),
        ..DockSettings::default()
    };

    assert!(ungroup(&mut settings, "g"));

    assert_eq!(settings.user_pinned_apps, vec!["c.exe", "d.exe"]);
    assert_eq!(
        settings.pin_order,
        Some(vec!["c.exe".to_owned(), "d.exe".to_owned()])
    );
}

#[test]
fn remove_member_pins_the_app_and_keeps_the_group() {
    let mut settings = DockSettings {
        app_groups: vec![group("g", "G", &["a.exe", "b.exe"])],
        pin_order: Some(vec!["group:g".to_owned()]),
        ..DockSettings::default()
    };

    assert!(remove_member(&mut settings, "g", "B.EXE"));

    assert_eq!(settings.app_groups[0].executable_paths, vec!["a.exe"]);
    assert_eq!(settings.user_pinned_apps, vec!["b.exe"]);
    // The group still exists, so its ordering token is preserved.
    assert_eq!(
        settings.pin_order,
        Some(vec!["b.exe".to_owned(), "group:g".to_owned()])
    );
}

#[test]
fn remove_member_drops_a_group_left_empty() {
    let mut settings = DockSettings {
        app_groups: vec![group("g", "G", &["only.exe"])],
        ..DockSettings::default()
    };

    assert!(remove_member(&mut settings, "g", "only.exe"));

    assert_eq!(settings.app_groups.len(), 0);
    assert_eq!(settings.user_pinned_apps, vec!["only.exe"]);
}

#[test]
fn remove_member_returns_false_for_unknown_group_or_member() {
    let mut settings = DockSettings {
        app_groups: vec![group("g", "G", &["a.exe"])],
        ..DockSettings::default()
    };
    assert!(!remove_member(&mut settings, "missing", "a.exe"));
    assert!(!remove_member(&mut settings, "g", "missing.exe"));
}

#[test]
fn group_owning_matches_case_insensitively_and_honours_except() {
    let settings = DockSettings {
        app_groups: vec![
            group("first", "First", &["A.EXE"]),
            group("second", "Second", &["b.exe"]),
        ],
        ..DockSettings::default()
    };

    assert_eq!(group_owning(&settings, "a.exe", None), Some(0));
    assert_eq!(group_owning(&settings, "B.exe", None), Some(1));
    assert_eq!(group_owning(&settings, "missing.exe", None), None);
    assert_eq!(group_owning(&settings, "a.exe", Some("FIRST")), None);
    assert_eq!(group_owning(&settings, "a.exe", Some("second")), Some(0));
}

#[test]
fn args_round_trip_through_parse() {
    let args = AppGroupEditorArgs {
        group_id: Some("my-group".to_owned()),
        seed_specs: vec!["a.exe".to_owned(), "b.exe".to_owned()],
        monitor_work_area: Some((-1920, 0, 0, 1040)),
        dock_reserve_px: Some(72),
    };
    let encoded = args.to_args();
    assert!(!encoded.iter().any(|arg| arg == APP_GROUP_EDITOR_ARG));
    assert_eq!(AppGroupEditorArgs::parse(encoded), Some(args));
}

#[test]
fn args_parse_ignores_unknown_switches() {
    let parsed = AppGroupEditorArgs::parse(
        ["--unknown", "value", "--seed", "a.exe", "stray"]
            .into_iter()
            .map(str::to_owned),
    )
    .unwrap();
    assert_eq!(parsed.seed_specs, vec!["a.exe"]);
    assert_eq!(parsed.group_id, None);
    assert_eq!(parsed.monitor_work_area, None);
    assert_eq!(parsed.dock_reserve_px, None);
}

#[test]
fn args_parse_accepts_negative_monitor_coordinates() {
    let parsed = AppGroupEditorArgs::parse(
        ["--monitor-work-area", "-1920,0,0,1040"]
            .into_iter()
            .map(str::to_owned),
    )
    .unwrap();
    assert_eq!(parsed.monitor_work_area, Some((-1920, 0, 0, 1040)));
}

#[test]
fn args_parse_rejects_missing_or_malformed_values() {
    assert_eq!(
        AppGroupEditorArgs::parse(vec!["--group-id".to_owned()]),
        None
    );
    assert_eq!(
        AppGroupEditorArgs::parse(vec!["--monitor-work-area".to_owned(), "1,2,3".to_owned()]),
        None
    );
    assert_eq!(
        AppGroupEditorArgs::parse(vec![
            "--monitor-work-area".to_owned(),
            "1,2,3,4,5".to_owned()
        ]),
        None
    );
    assert_eq!(
        AppGroupEditorArgs::parse(vec!["--dock-reserve".to_owned(), "abc".to_owned()]),
        None
    );
}
