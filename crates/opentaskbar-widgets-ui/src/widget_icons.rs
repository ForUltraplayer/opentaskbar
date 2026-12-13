//! Widget icon resolution.
//!
//! An icon is data, not code. Resolution order (first hit wins):
//! 1. per-widget override in `settings.json` (`CustomWidgetIcons`),
//! 2. the active theme's `widgets/icons/pack.json`,
//! 3. an `icon.png` bundled in the widget's own data folder,
//! 4. the caller's default glyph.
//!
//! File I/O is cached so the 144 Hz dock render path never touches the disk.

use std::collections::HashMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, LazyLock, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use opentaskbar_core::paths;
use opentaskbar_core::settings::DockSettings;
use serde_json::Value;

use opentaskbar_design::widget_pack::parse_json_lenient;
use opentaskbar_ui::chip_spec::WidgetIcon;

use super::catalog_ops::setting_value;

const MAX_ICON_DIMENSION: u32 = 256;
const MAX_DECODE_CACHE: usize = 64;
const MAX_ICON_CACHE: usize = 64;
const MAX_MANIFEST_BYTES: u64 = 128 * 1024;

struct CachedIcon {
    fingerprint: String,
    icon: WidgetIcon,
}

static ICON_CACHE: LazyLock<RwLock<HashMap<String, CachedIcon>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

struct DecodedIcon {
    modified: SystemTime,
    pixels: Arc<(u32, u32, Vec<u8>)>,
}

static DECODE_CACHE: LazyLock<RwLock<HashMap<PathBuf, DecodedIcon>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

/// Rejects ids that could escape their folder when used as a path component.
pub fn safe_id(id: &str) -> Option<&str> {
    let trimmed = id.trim();
    (!trimmed.is_empty()
        && trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'))
    .then_some(trimmed)
}

/// Resolves a relative path inside `base`, rejecting absolute paths and `..`.
fn inside_dir(base: &Path, relative: &str) -> Option<PathBuf> {
    let normalized = relative.replace('\\', "/");
    let rel = Path::new(&normalized);
    if rel.is_absolute() || rel.components().any(|c| !matches!(c, Component::Normal(_))) {
        return None;
    }
    let canonical_base = base.canonicalize().ok()?;
    let canonical = base.join(rel).canonicalize().ok()?;
    canonical.starts_with(&canonical_base).then_some(canonical)
}

/// An override string is either inline `StreamGeometry` path data or a PNG path.
pub fn icon_from_text(text: &str) -> Option<WidgetIcon> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with('M') || trimmed.starts_with('m') {
        return Some(WidgetIcon::PathData(trimmed.to_owned()));
    }
    let path = PathBuf::from(trimmed);
    let is_file = path.is_file();
    is_file.then_some(WidgetIcon::Asset(path))
}

fn lookup_key<'a>(object: &'a Value, key_widget: &str, id: &str) -> Option<&'a str> {
    object
        .as_object()?
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key_widget) || k.eq_ignore_ascii_case(id))
        .and_then(|(_, v)| v.as_str())
}

/// Reads an icon mapping from a theme's `widgets/icons/pack.json`. `pathData`
/// wins over image files so a monochrome, theme-tinted glyph stays crisp.
fn icon_from_manifest(value: &Value, id: &str, dir: &Path) -> Option<WidgetIcon> {
    let key_widget = format!("widget:{id}");
    if let Some(data) = value
        .get("pathData")
        .and_then(|v| lookup_key(v, &key_widget, id))
    {
        return Some(WidgetIcon::PathData(data.to_owned()));
    }
    if let Some(relative) = value
        .get("icons")
        .and_then(|v| lookup_key(v, &key_widget, id))
    {
        return inside_dir(dir, relative).map(WidgetIcon::Asset);
    }
    None
}

fn user_override(settings: &DockSettings, id: &str) -> Option<String> {
    setting_value(settings, "CustomWidgetIcons")?
        .as_object()?
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(id))
        .and_then(|(_, v)| v.as_str())
        .map(str::to_owned)
}

fn resolve_uncached(id: &str, settings: &DockSettings) -> Option<WidgetIcon> {
    if let Some(text) = user_override(settings, id)
        && let Some(icon) = icon_from_text(&text)
    {
        return Some(icon);
    }

    let safe = safe_id(id)?;
    let theme = settings.theme_pack.trim();
    if !theme.is_empty() {
        let dir = paths::theme_root()
            .join(theme)
            .join("widgets")
            .join("icons");
        if let Ok(meta) = fs::metadata(dir.join("pack.json"))
            && meta.len() <= MAX_MANIFEST_BYTES
            && let Ok(text) = fs::read_to_string(dir.join("pack.json"))
            && let Ok(value) = parse_json_lenient(&text)
            && let Some(icon) = icon_from_manifest(&value, safe, &dir)
        {
            return Some(icon);
        }
        if let Some(path) = inside_dir(&dir, &format!("{safe}.png")) {
            return Some(WidgetIcon::Asset(path));
        }
    }

    let own = paths::shared_app_data_dir()
        .join("Widgets")
        .join(safe)
        .join("icon.png");
    let is_file = own.is_file();
    is_file.then_some(WidgetIcon::Asset(own))
}

/// Modification time of the active theme's icon manifest. Part of the cache fingerprint so
/// editing `pack.json` (or reloading widgets) cannot keep serving a stale icon.
fn pack_fingerprint(settings: &DockSettings) -> String {
    let theme = settings.theme_pack.trim();
    if theme.is_empty() {
        return String::new();
    }
    paths::theme_root()
        .join(theme)
        .join("widgets")
        .join("icons")
        .join("pack.json")
        .metadata()
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or_else(String::new, |age| age.as_millis().to_string())
}

/// Resolves the icon for `id`, falling back to `default`. Cached on the settings
/// fingerprint so repeated `chip_spec()` calls during animation stay allocation-light.
pub fn resolve_widget_icon(id: &str, settings: &DockSettings, default: WidgetIcon) -> WidgetIcon {
    let fingerprint = format!(
        "{}|{}|{}",
        settings.theme_pack,
        user_override(settings, id).unwrap_or_default(),
        pack_fingerprint(settings)
    );
    if let Ok(cache) = ICON_CACHE.read()
        && let Some(cached) = cache.get(id)
        && cached.fingerprint == fingerprint
    {
        return cached.icon.clone();
    }
    let icon = resolve_uncached(id, settings).unwrap_or(default);
    if let Ok(mut cache) = ICON_CACHE.write() {
        if cache.len() >= MAX_ICON_CACHE
            && let Some(oldest) = cache.keys().next().cloned()
        {
            cache.remove(&oldest);
        }
        cache.insert(
            id.to_owned(),
            CachedIcon {
                fingerprint,
                icon: icon.clone(),
            },
        );
    }
    icon
}

/// Drops icon resolutions after a widget Reload / theme change. The decode cache stays:
/// it is keyed by path + modification time and invalidates its own entries lazily.
pub fn invalidate() {
    if let Ok(mut cache) = ICON_CACHE.write() {
        cache.clear();
    }
}

/// Decodes a PNG into premultiplied BGRA32 pixels for Direct2D upload. Results
/// are cached by path + modification time.
pub fn load_bgra(path: &Path) -> Option<Arc<(u32, u32, Vec<u8>)>> {
    let modified = fs::metadata(path).and_then(|m| m.modified()).ok()?;
    if let Ok(cache) = DECODE_CACHE.read()
        && let Some(cached) = cache.get(path)
        && cached.modified == modified
    {
        return Some(cached.pixels.clone());
    }

    let image = decode_icon_rgba(path)?;
    let decoded = rgba_to_premultiplied_bgra(image);
    if let Ok(mut cache) = DECODE_CACHE.write() {
        if cache.len() >= MAX_DECODE_CACHE {
            cache.clear();
        }
        cache.insert(
            path.to_path_buf(),
            DecodedIcon {
                modified,
                pixels: decoded.clone(),
            },
        );
    }
    Some(decoded)
}

/// Hard decoder allocation ceiling for widget icons (covers every format the `image` crate
/// may need for a [`MAX_ICON_DIMENSION`]-square source).
const ICON_MAX_ALLOC: u64 = 8 * 1024 * 1024;

/// Decodes a widget icon with the dimension limits applied *before* pixel data is read.
///
/// `image::open` decoded the whole file first, so an oversized `icon.png` (a stray screenshot,
/// or a hostile theme pack) allocated `w * h * 4` bytes before the [`MAX_ICON_DIMENSION`] check
/// could reject it — enough to abort the dock process on allocation failure.
fn decode_icon_rgba(path: &Path) -> Option<image::RgbaImage> {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_ICON_DIMENSION);
    limits.max_image_height = Some(MAX_ICON_DIMENSION);
    limits.max_alloc = Some(ICON_MAX_ALLOC);
    let mut reader = image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?;
    reader.limits(limits);
    let image = reader.decode().ok()?.to_rgba8();
    let (w, h) = image.dimensions();
    (w != 0 && h != 0 && w <= MAX_ICON_DIMENSION && h <= MAX_ICON_DIMENSION).then_some(image)
}

pub use opentaskbar_widgets::artwork::{
    ARTWORK_MAX_EDGE, ARTWORK_MAX_SOURCE_EDGE, ARTWORK_MAX_SOURCE_PIXELS, artwork_dimensions_ok,
    artwork_target_size, decode_artwork_bounded, rgba_to_premultiplied_bgra,
};

#[cfg(test)]
mod tests;
