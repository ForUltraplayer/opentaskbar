use super::*;

const OWNER: Instance = Instance {
    pid: 501,
    session: 1,
    created: 20,
};
const SHELL: Instance = Instance {
    pid: 502,
    session: 1,
    created: 10,
};
const PATH: &str = r"C:\Test\Example.exe";

fn event(message: u32) -> ParsedTrayEvent {
    ParsedTrayEvent {
        message,
        hwnd: 123,
        uid: 7,
        guid: None,
        flags: 0,
        callback_message: (message == NIM_ADD).then_some(0x8001),
        version: (message == NIM_SETVERSION).then_some(4),
        implied_version: None,
        icon_handle: None,
        image: None,
        tooltip: None,
        hidden: None,
    }
}

fn apply(cache: &mut Cache, event: &ParsedTrayEvent, accepted: bool) {
    cache.update(event, PATH, Some(OWNER), Some(SHELL), accepted);
}

#[test]
fn restart_preserves_exact_protocol_and_atomic_replacement() {
    let path =
        std::env::temp_dir().join(format!("opentaskbar-tray-test-{}.json", std::process::id()));
    let mut cache = Cache::default();
    apply(&mut cache, &event(NIM_ADD), true);
    assert_eq!(cache.entries[0].version, Some(0));
    apply(&mut cache, &event(NIM_SETVERSION), true);
    save(&path, &cache.entries).unwrap();
    let mut restarted = Cache {
        entries: load(&path).unwrap(),
        ..Cache::default()
    };
    let r = &restarted.entries[0];
    assert!(r.usable() && r.matches(501, PATH, 123, Some(7), None));
    assert_eq!(r.icon().callback_message, 0x8001);
    assert_eq!(r.icon().version, Some(4));
    apply(&mut restarted, &event(NIM_DELETE), true);
    save(&path, &restarted.entries).unwrap();
    assert!(load(&path).unwrap().is_empty());
    fs::write(&path, b"[{").unwrap();
    assert!(load(&path).is_none());
    fs::write(&path, vec![b' '; MAX_BYTES as usize + 1]).unwrap();
    assert!(load(&path).is_none());
    fs::remove_file(path).unwrap();
}

#[test]
fn only_a_protocol_the_app_declared_is_reported_for_an_update() {
    let mut cache = Cache::default();
    let mut update = event(NIM_MODIFY);
    update.callback_message = Some(0x8001);
    apply(&mut cache, &update, true);
    assert_eq!(cache.declared_version(&update, 501, PATH), None);
    apply(&mut cache, &event(NIM_ADD), true);
    assert_eq!(cache.declared_version(&update, 501, PATH), Some(0));
    apply(&mut cache, &event(NIM_SETVERSION), true);
    assert_eq!(cache.declared_version(&update, 501, PATH), Some(4));
    assert_eq!(cache.declared_version(&update, 502, PATH), None);
}

#[test]
fn rejected_registration_needs_both_protocol_and_callback_confirmation() {
    let mut cache = Cache::default();
    apply(&mut cache, &event(NIM_ADD), false);
    assert!(!cache.entries[0].usable());
    apply(&mut cache, &event(NIM_SETVERSION), true);
    assert!(!cache.entries[0].usable());
    let mut change = event(NIM_MODIFY);
    change.callback_message = Some(0x8011);
    apply(&mut cache, &change, true);
    assert!(cache.entries[0].usable());
    apply(&mut cache, &event(NIM_ADD), false);
    assert_eq!(cache.entries[0].callback, 0x8011);
    assert_eq!(cache.entries[0].version, Some(4));
    apply(&mut cache, &event(NIM_ADD), true);
    assert_eq!(cache.entries[0].version, Some(0));
    assert_eq!(cache.entries[0].callback, 0x8001);
}

#[test]
fn multi_icon_owner_requires_exact_identity_and_delete_only_invalidates_one() {
    let mut cache = Cache::default();
    apply(&mut cache, &event(NIM_ADD), true);
    let mut other = event(NIM_ADD);
    other.uid = 8;
    apply(&mut cache, &other, true);
    let first = &cache.entries[0];
    assert!(!first.matches(501, PATH, 123, Some(8), None));
    assert!(!first.matches(501, PATH, 124, Some(7), None));
    assert!(!first.matches(501, PATH, 123, None, None));
    assert!(!first.matches(500, PATH, 123, Some(7), None));
    assert!(!first.matches(501, "other", 123, Some(7), None));
    apply(&mut cache, &event(NIM_DELETE), true);
    assert_eq!(cache.entries.len(), 1);
    assert_eq!(cache.entries[0].uid, 8);
    other.message = NIM_MODIFY;
    other.hidden = Some(true);
    apply(&mut cache, &other, true);
    assert!(cache.lookup(501, PATH, 123, Some(8), None).is_none());
    other.message = NIM_DELETE;
    apply(&mut cache, &other, true);
    assert!(cache.entries.is_empty());
}

#[test]
fn hidden_registration_survives_restart_and_requires_an_accepted_show() {
    for initially_hidden in [false, true] {
        let mut cache = Cache::default();
        let mut add = event(NIM_ADD);
        add.hidden = Some(initially_hidden);
        apply(&mut cache, &add, true);
        let mut version = event(NIM_SETVERSION);
        version.hidden = add.hidden;
        apply(&mut cache, &version, true);
        let mut change = event(NIM_MODIFY);
        if !initially_hidden {
            change.hidden = Some(true);
            apply(&mut cache, &change, true);
        }
        assert!(cache.entries[0].usable());
        let bytes = serde_json::to_vec(&cache.entries).unwrap();
        let mut restarted = Cache {
            entries: serde_json::from_slice(&bytes).unwrap(),
            ..Cache::default()
        };
        change.hidden = Some(false);
        apply(&mut restarted, &change, false);
        apply(&mut restarted, &event(NIM_MODIFY), true);
        apply(&mut restarted, &event(NIM_ADD), false);
        assert!(restarted.entries[0].icon().hidden);
        assert!(restarted.lookup(501, PATH, 123, Some(7), None).is_none());
        apply(&mut restarted, &change, true);
        let restored = restarted.lookup(501, PATH, 123, Some(7), None).unwrap();
        assert_eq!((restored.callback, restored.version), (0x8001, Some(4)));
        apply(&mut restarted, &event(NIM_ADD), true);
        assert_eq!(restarted.entries[0].version, Some(0));
    }
}

#[test]
fn a_visible_add_can_replace_a_hidden_entry_at_capacity() {
    let mut cache = Cache::default();
    let mut add = event(NIM_ADD);
    for uid in 0..MAX_LIVE_TRAY_ICONS as u32 {
        add.uid = uid;
        add.hidden = Some(uid == 0);
        apply(&mut cache, &add, true);
    }
    add.uid += 1;
    apply(&mut cache, &add, true);
    assert_eq!(cache.entries.len(), MAX_LIVE_TRAY_ICONS);
    assert!(cache.entries.iter().all(|r| !r.hidden));
    assert!(cache.lookup(501, PATH, 123, Some(add.uid), None).is_some());
}

#[test]
fn recycled_owner_and_shell_generations_invalidate_saved_callbacks() {
    let mut cache = Cache::default();
    for (owner, shell) in [
        (
            Instance {
                created: 33,
                ..OWNER
            },
            SHELL,
        ),
        (
            Instance {
                session: 2,
                ..OWNER
            },
            SHELL,
        ),
        (
            OWNER,
            Instance {
                created: 34,
                ..SHELL
            },
        ),
    ] {
        apply(&mut cache, &event(NIM_ADD), true);
        cache.update(&event(NIM_SETVERSION), PATH, Some(owner), Some(shell), true);
        assert!(cache.entries.is_empty());
    }
}

#[test]
fn guid_and_message_validation_fail_closed() {
    let mut cache = Cache::default();
    let mut add = event(NIM_ADD);
    let guid = "fbed1924-0f0e-4ae6-87d3-246dcd41eee1";
    add.guid = Some(guid.into());
    apply(&mut cache, &add, true);
    assert!(cache.owns_guid(guid, OWNER, SHELL, PATH, 123));
    assert!(cache.owns_guid(&guid.to_ascii_uppercase(), OWNER, SHELL, PATH, 123));
    assert!(!cache.owns_guid(guid, OWNER, SHELL, PATH, 124));
    assert!(!cache.owns_guid(guid, OWNER, SHELL, r"C:\Test\Other.exe", 123));
    assert!(!cache.owns_guid(
        guid,
        Instance {
            created: 99,
            ..OWNER
        },
        SHELL,
        PATH,
        123
    ));
    assert!(!cache.owns_guid(guid, OWNER, SHELL, PATH, 0));
    let r = &mut cache.entries[0];
    assert!(r.usable() && r.matches(501, PATH, 0, None, Some(guid)));
    assert!(!r.matches(501, PATH, 123, Some(7), None));
    assert!(!r.matches(501, PATH, 0, None, Some("different")));
    r.callback = 0x10;
    assert!(!r.usable());
    r.callback = 0x8001;
    r.version = Some(99);
    assert!(!r.usable());
    r.version = Some(4);
    r.guid = Some("invalid".into());
    assert!(!r.usable());
}

#[test]
fn rejected_guid_candidate_never_proves_ownership() {
    let mut cache = Cache::default();
    let mut add = event(NIM_ADD);
    let guid = "fbed1924-0f0e-4ae6-87d3-246dcd41eee1";
    add.guid = Some(guid.into());
    apply(&mut cache, &add, false);
    assert!(!cache.owns_guid(guid, OWNER, SHELL, PATH, 123));
}
