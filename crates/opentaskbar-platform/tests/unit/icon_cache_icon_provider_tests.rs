use super::*;

#[test]
fn snaps_sizes_to_reference_ladder() {
    assert_eq!(snap_icon_size(0), 12);
    assert_eq!(snap_icon_size(13), 12);
    assert_eq!(snap_icon_size(30), 32);
    assert_eq!(snap_icon_size(200), 256);
    assert_eq!(snap_icon_size(9999), 256);
}

#[test]
fn premultiplied_roundtrip() {
    let mut pixels = vec![200u8, 100, 50, 128, 255, 255, 255, 255];
    let original = pixels.clone();
    straight_to_premultiplied(&mut pixels);
    assert_eq!(pixels[3], 128);
    assert!(pixels[0] <= original[0]);
    premultiplied_to_straight(&mut pixels);
    // 8-bit premultiply roundtrip loses at most one level per channel.
    for (got, want) in pixels.iter().zip(original.iter()) {
        assert!(got.abs_diff(*want) <= 1, "{got} vs {want}");
    }
}

#[test]
fn cache_dir_uses_the_shared_rust_cache_folder() {
    assert_eq!(cache_dir(), opentaskbar_core::paths::rust_cache_dir());
    assert!(cache_dir().ends_with(Path::new("rust-cache").join("icon-cache")));
    assert_eq!(cache_path("app.exe").parent(), Some(cache_dir().as_path()));
}

#[test]
fn folder_fingerprint_ignores_children_but_tracks_desktop_ini() {
    let dir = std::env::temp_dir().join(format!(
        "opentaskbar-icon-fp-{}-{:x}",
        std::process::id(),
        hash_key(&format!("{:?}", std::time::SystemTime::now()))
    ));
    fs::create_dir_all(&dir).unwrap();
    let spec = dir.to_string_lossy().into_owned();
    let empty = fingerprint(&spec);
    assert!(empty.is_some());

    fs::write(dir.join("download.bin"), b"payload").unwrap();
    assert_eq!(
        fingerprint(&spec),
        empty,
        "a new child must not bust the folder icon cache"
    );

    fs::write(dir.join("desktop.ini"), b"[.ShellClassInfo]\r\n").unwrap();
    assert_ne!(
        fingerprint(&spec),
        empty,
        "desktop.ini decides the folder icon"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn fingerprint_distinguishes_same_size_updates_within_the_same_second() {
    // An installer updating an exe in place at the same size and within the
    // same second must not collide with the previous fingerprint.
    let before = combine_fingerprint(4096, 1_700_000_000_000_000_000, 0);
    let after = combine_fingerprint(4096, 1_700_000_000_000_000_001, 0);
    assert_ne!(before, after);
}

#[test]
fn package_identity_fingerprint_changes_with_package_version() {
    let identify = |entries: &[(String, PathBuf, u64)]| {
        package_identity_fingerprint(
            entries
                .iter()
                .map(|(name, root, mtime)| (name.as_str(), root.as_path(), *mtime)),
        )
    };
    let installed = [(
        "Microsoft.Widget_1.0.0.0_x64__abcd".to_owned(),
        PathBuf::from(r"C:\Program Files\WindowsApps\Microsoft.Widget_1.0.0.0_x64__abcd"),
        111,
    )];
    let updated = [(
        "Microsoft.Widget_2.0.0.0_x64__abcd".to_owned(),
        PathBuf::from(r"C:\Program Files\WindowsApps\Microsoft.Widget_2.0.0.0_x64__abcd"),
        222,
    )];
    assert_eq!(
        identify(&installed),
        identify(&installed.clone()),
        "the identity must be stable while the package is unchanged"
    );
    assert_ne!(
        identify(&installed),
        identify(&updated),
        "a package update must invalidate the cached shell-namespace icon"
    );
    assert_eq!(
        package_identity_fingerprint(std::iter::empty()),
        0,
        "an unknown identity keeps the permissive fallback"
    );
}

fn cache_entry(name: &str, len: u64, modified_secs: u64) -> DiskCacheEntry {
    DiskCacheEntry {
        path: PathBuf::from(name),
        len,
        modified: UNIX_EPOCH + Duration::from_secs(modified_secs),
    }
}

#[test]
fn prune_selection_drops_expired_entries_first() {
    let now = UNIX_EPOCH + Duration::from_secs(100_000_000);
    let entries = vec![
        cache_entry("fresh.oticon", 10, 99_999_999),
        cache_entry("stale.oticon", 10, 100),
    ];
    let victims = select_prune_victims(&entries, 100, 1 << 20, Duration::from_hours(90 * 24), now);
    assert_eq!(victims, vec![PathBuf::from("stale.oticon")]);
}

#[test]
fn prune_selection_evicts_oldest_until_count_and_bytes_fit() {
    let now = UNIX_EPOCH + Duration::from_secs(1_000_000);
    let entries = vec![
        cache_entry("newest.oticon", 100, 999_999),
        cache_entry("oldest.oticon", 100, 999_997),
        cache_entry("middle.oticon", 100, 999_998),
    ];
    // Byte cap binds first: evict oldest, then middle, keeping only newest.
    let victims = select_prune_victims(&entries, 100, 150, Duration::from_hours(1), now);
    assert_eq!(
        victims,
        vec![
            PathBuf::from("oldest.oticon"),
            PathBuf::from("middle.oticon")
        ]
    );
    // Count cap alone evicts only the single oldest.
    let victims = select_prune_victims(&entries, 2, u64::MAX, Duration::from_hours(1), now);
    assert_eq!(victims, vec![PathBuf::from("oldest.oticon")]);
}

#[test]
fn prune_disk_cache_dir_removes_victims_and_keeps_other_files() {
    let dir = std::env::temp_dir().join(format!(
        "opentaskbar-icon-prune-{}-{:x}",
        std::process::id(),
        hash_key(&format!("{:?}", std::time::SystemTime::now()))
    ));
    fs::create_dir_all(&dir).unwrap();
    for index in 0..5 {
        fs::write(dir.join(format!("{index:016x}.oticon")), b"payload").unwrap();
    }
    fs::write(dir.join("keep.txt"), b"not a cache entry").unwrap();
    let removed = prune_disk_cache_dir(
        &dir,
        2,
        u64::MAX,
        Duration::from_hours(1),
        SystemTime::now(),
    );
    assert_eq!(removed, 3);
    let remaining: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(remaining.len(), 3, "two .oticon entries plus keep.txt");
    assert!(remaining.iter().any(|name| name == "keep.txt"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn hover_variants_have_distinct_keys() {
    assert_ne!(
        hover_variant_key("app.exe", false),
        hover_variant_key("app.exe", true)
    );
}
