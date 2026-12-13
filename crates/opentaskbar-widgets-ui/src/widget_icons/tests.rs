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
            fingerprint: "stale".to_owned(),
            icon: WidgetIcon::Glyph(1),
        },
    );
    assert!(ICON_CACHE.read().unwrap().contains_key("probe"));
    invalidate();
    assert!(ICON_CACHE.read().unwrap().is_empty());
}
