use super::*;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::UNIX_EPOCH;

#[test]
fn artwork_dimension_guard_rejects_oversize_and_zero() {
    assert!(artwork_dimensions_ok(600, 600));
    assert!(artwork_dimensions_ok(4096, 2048));
    assert!(!artwork_dimensions_ok(0, 10));
    assert!(!artwork_dimensions_ok(4097, 10));
    assert!(!artwork_dimensions_ok(4096, 4096), "pixel budget exceeded");
}

#[test]
fn artwork_target_size_caps_long_edge() {
    assert_eq!(artwork_target_size(1000, 500, 256), (256, 128));
    assert_eq!(artwork_target_size(100, 50, 256), (100, 50));
    assert_eq!(artwork_target_size(4000, 1, 256), (256, 1));
}

#[test]
fn artwork_decode_downsamples_and_rejects_garbage() {
    let img = image::RgbaImage::from_pixel(600, 300, image::Rgba([10, 20, 30, 255]));
    let mut png = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    let out = decode_artwork_bounded(&png).expect("valid png decodes");
    assert_eq!((out.0, out.1), (256, 128));
    assert_eq!(out.2.len(), 256 * 128 * 4);
    assert!(decode_artwork_bounded(b"not an image").is_none());
}

#[test]
fn artwork_decode_rejects_oversized_image_header() {
    let img = image::RgbaImage::new(ARTWORK_MAX_SOURCE_EDGE + 1, 1);
    let mut png = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    assert!(decode_artwork_bounded(&png).is_none());
}

static TEST_UNIQUE: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "otb-icon-{tag}-{}-{}-{nanos}",
            std::process::id(),
            TEST_UNIQUE.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn safe_ids_reject_traversal() {
    assert_eq!(safe_id("usd-try"), Some("usd-try"));
    assert_eq!(safe_id(" Clock "), Some("Clock"));
    assert!(safe_id("../evil").is_none());
    assert!(safe_id("a/b").is_none());
    assert!(safe_id("").is_none());
}

#[test]
fn relative_paths_cannot_escape_the_pack() {
    let temp = TempDir::new("paths");
    let base = temp.path();
    fs::create_dir_all(base.join("icons")).unwrap();
    let file = base.join("icon.png");
    let nested = base.join("icons").join("icon.png");
    fs::write(&file, b"not-a-real-png").unwrap();
    fs::write(&nested, b"not-a-real-png").unwrap();
    assert_eq!(
        inside_dir(base, "icon.png"),
        Some(fs::canonicalize(&file).unwrap())
    );
    assert_eq!(
        inside_dir(base, "icons\\icon.png"),
        Some(fs::canonicalize(&nested).unwrap())
    );
    assert!(inside_dir(base, "../secret.png").is_none());
    assert!(inside_dir(base, "C:\\secret.png").is_none());
}

#[test]
fn path_data_wins_over_file_mapping() {
    let temp = TempDir::new("manifest");
    let dir = temp.path();
    fs::create_dir_all(dir).unwrap();
    let value: Value = serde_json::from_str(
            r#"{"icons":{"widget:clock":"icons/clock.png"},"pathData":{"widget:clock":"M0 0 L10 10 Z"}}"#,
        )
        .unwrap();
    assert_eq!(
        icon_from_manifest(&value, "clock", dir),
        Some(WidgetIcon::PathData("M0 0 L10 10 Z".to_owned()))
    );
}

#[test]
fn inline_override_supports_path_data_and_files() {
    assert!(matches!(
        icon_from_text("M0 0 L24 24 Z"),
        Some(WidgetIcon::PathData(_))
    ));
    assert!(icon_from_text("").is_none());
    assert!(icon_from_text("C:\\missing\\icon.png").is_none());
    // The custom-widget icon hint goes through the same trim/parse path.
    assert!(matches!(
        icon_from_text("  M0 0 L24 24 Z  "),
        Some(WidgetIcon::PathData(_))
    ));
}

#[test]
fn decode_artwork_downscales_oversized_smtc_thumbnails() {
    let img = image::RgbaImage::from_pixel(640, 360, image::Rgba([0x40, 0x80, 0xc0, 0xff]));
    let mut png_bytes = Vec::new();
    image::DynamicImage::ImageRgba8(img)
        .write_to(
            &mut std::io::Cursor::new(&mut png_bytes),
            image::ImageFormat::Png,
        )
        .unwrap();
    let decoded = decode_artwork_bounded(&png_bytes).expect("artwork should decode");
    assert!(decoded.0 <= ARTWORK_MAX_EDGE);
    assert!(decoded.1 <= ARTWORK_MAX_EDGE);
    assert_eq!(decoded.2.len(), (decoded.0 * decoded.1 * 4) as usize);
}

#[test]
fn invalidate_drops_cached_resolutions() {
    ICON_CACHE.write().unwrap().insert(
        "probe".to_owned(),
        CachedIcon {
            theme_pack: "stale".to_owned(),
            override_text: None,
            pack_generation: 0,
            pack_modified: None,
            icon: WidgetIcon::Glyph(1),
        },
    );
    DECODE_CACHE
        .write()
        .unwrap()
        .insert(PathBuf::from("probe.png"), Arc::new((2, 2, vec![0; 16])));
    assert!(ICON_CACHE.read().unwrap().contains_key("probe"));
    assert_eq!(DECODE_CACHE.read().unwrap().entries.len(), 1);
    invalidate();
    assert!(ICON_CACHE.read().unwrap().is_empty());
    assert!(DECODE_CACHE.read().unwrap().entries.is_empty());
    assert_eq!(DECODE_CACHE.read().unwrap().bytes, 0);
}

#[test]
fn cache_entry_matches_every_input_and_rejects_each_change() {
    let entry = CachedIcon {
        theme_pack: "prism".to_owned(),
        override_text: Some("M0 0 L1 1".to_owned()),
        pack_generation: 7,
        pack_modified: Some(1234),
        icon: WidgetIcon::Glyph(1),
    };
    assert!(cache_entry_matches(
        &entry,
        "prism",
        Some("M0 0 L1 1"),
        7,
        Some(1234)
    ));
    assert!(!cache_entry_matches(
        &entry,
        "nord",
        Some("M0 0 L1 1"),
        7,
        Some(1234)
    ));
    assert!(!cache_entry_matches(&entry, "prism", None, 7, Some(1234)));
    assert!(!cache_entry_matches(
        &entry,
        "prism",
        Some("M0 0 L1 1"),
        8,
        Some(1234)
    ));
    assert!(!cache_entry_matches(
        &entry,
        "prism",
        Some("M0 0 L1 1"),
        7,
        Some(4321)
    ));
    assert!(!cache_entry_matches(
        &entry,
        "prism",
        Some("M0 0 L1 1"),
        7,
        None
    ));
}

#[test]
fn decode_cache_enforces_byte_budget_and_lru_eviction() {
    let mut cache = DecodeCache::default();
    let chunk = 1024 * 1024;
    for i in 0..6 {
        cache.insert(
            PathBuf::from(format!("icon_{i}.png")),
            Arc::new((512, 512, vec![0u8; chunk])),
        );
        assert!(cache.bytes <= MAX_DECODE_CACHE_BYTES);
    }
    assert_eq!(cache.entries.len(), MAX_DECODE_CACHE_BYTES / chunk);
    assert!(cache.get(Path::new("icon_0.png")).is_none());
    assert!(cache.get(Path::new("icon_5.png")).is_some());
    // Oversized single entry is not cached.
    cache.insert(
        PathBuf::from("huge.png"),
        Arc::new((1024, 1024, vec![0u8; MAX_DECODE_CACHE_BYTES + 1])),
    );
    assert!(cache.get(Path::new("huge.png")).is_none());
}

#[test]
fn decode_cache_hits_do_not_depend_on_a_fresh_stat() {
    let mut cache = DecodeCache::default();
    let pixels = Arc::new((2, 2, vec![7; 16]));
    cache.insert(PathBuf::from("icon.png"), Arc::clone(&pixels));
    // The paint path must get the same buffer back without touching the disk;
    // only `invalidate()` (Reload / theme change) drops it.
    let hit = cache.get(Path::new("icon.png")).expect("cached hit");
    assert!(Arc::ptr_eq(&hit, &pixels));
    cache.clear_and_shrink();
    assert!(cache.get(Path::new("icon.png")).is_none());
}

#[test]
fn decode_cache_holds_typical_theme_pack_with_zero_evictions() {
    let mut cache = DecodeCache::default();
    // 40 typical 128x128 BGRA icons = 2.5 MiB, well inside the 4 MiB budget.
    let icon_bytes = 128 * 128 * 4;
    for i in 0..40 {
        cache.insert(
            PathBuf::from(format!("theme_icon_{i}.png")),
            Arc::new((128, 128, vec![0u8; icon_bytes])),
        );
    }
    assert_eq!(cache.entries.len(), 40);
    assert_eq!(cache.bytes, 40 * icon_bytes);
    let mut hits = 0usize;
    for i in 0..40 {
        if cache
            .get(Path::new(&format!("theme_icon_{i}.png")))
            .is_some()
        {
            hits += 1;
        }
    }
    assert_eq!(hits, 40);
}
