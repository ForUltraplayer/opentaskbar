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

use super::catalog_ops::setting_extra_value;

const MAX_ICON_DIMENSION: u32 = 256;
const MAX_DECODE_CACHE: usize = 64;
/// Byte ceiling for cached premultiplied BGRA widget icons (4 MiB holds 64 typical
/// 128x128 icons or 16 full 256x256 icons, down from an unbounded 16 MiB worst case).
const MAX_DECODE_CACHE_BYTES: usize = 4 * 1024 * 1024;
const MAX_ICON_CACHE: usize = 64;
const MAX_MANIFEST_BYTES: u64 = 128 * 1024;

struct CachedIcon {
    /// Raw `settings.theme_pack` the entry was resolved under.
    theme_pack: String,
    /// User icon override text, if any, at resolution time.
    override_text: Option<String>,
    /// Theme generation at resolution time.
    pack_generation: u64,
    /// Theme icon manifest modification time (ms since epoch) at resolution time.
    pack_modified: Option<u128>,
    icon: WidgetIcon,
}

static ICON_CACHE: LazyLock<RwLock<HashMap<String, CachedIcon>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

struct DecodedIcon {
    pixels: Arc<(u32, u32, Vec<u8>)>,
    bytes: usize,
    last_used: u64,
}

#[derive(Default)]
struct DecodeCache {
    entries: HashMap<PathBuf, DecodedIcon>,
    bytes: usize,
    clock: u64,
}

impl DecodeCache {
    fn get(&mut self, path: &Path) -> Option<Arc<(u32, u32, Vec<u8>)>> {
        self.clock = self.clock.wrapping_add(1);
        let stamp = self.clock;
        let entry = self.entries.get_mut(path)?;
        entry.last_used = stamp;
        Some(Arc::clone(&entry.pixels))
    }

    fn insert(&mut self, path: PathBuf, pixels: Arc<(u32, u32, Vec<u8>)>) {
        let bytes = pixels.2.len();
        if bytes > MAX_DECODE_CACHE_BYTES {
            return;
        }
        if let Some(prev) = self.entries.remove(&path) {
            self.bytes = self.bytes.saturating_sub(prev.bytes);
        }
        while self.entries.len() >= MAX_DECODE_CACHE
            || self.bytes.saturating_add(bytes) > MAX_DECODE_CACHE_BYTES
        {
            let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            if let Some(removed) = self.entries.remove(&oldest) {
                self.bytes = self.bytes.saturating_sub(removed.bytes);
            }
        }
        self.clock = self.clock.wrapping_add(1);
        self.bytes = self.bytes.saturating_add(bytes);
        self.entries.insert(
            path,
            DecodedIcon {
                pixels,
                bytes,
                last_used: self.clock,
            },
        );
    }

    fn clear_and_shrink(&mut self) {
        self.entries.clear();
        self.entries.shrink_to_fit();
        self.bytes = 0;
    }
}

static DECODE_CACHE: LazyLock<RwLock<DecodeCache>> =
    LazyLock::new(|| RwLock::new(DecodeCache::default()));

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

fn user_override<'a>(settings: &'a DockSettings, id: &str) -> Option<&'a str> {
    setting_extra_value(settings, "CustomWidgetIcons")?
        .as_object()?
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(id))
        .and_then(|(_, v)| v.as_str())
}

fn resolve_uncached(id: &str, settings: &DockSettings) -> Option<WidgetIcon> {
    if let Some(text) = user_override(settings, id)
        && let Some(icon) = icon_from_text(text)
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

/// Last manifest modification time: `(theme id, theme generation, mtime millis)`.
///
/// The stat result is cached per theme generation instead of being queried on
/// every chip paint. `invalidate()` drops it together with the icon cache, so
/// the existing Reload/theme-change path still observes edited manifests.
type PackFingerprint = Option<(String, u64, Option<u128>)>;

static PACK_FINGERPRINT: LazyLock<RwLock<PackFingerprint>> = LazyLock::new(|| RwLock::new(None));

/// Modification time of the active theme's icon manifest. Part of the cache
/// validity check so editing `pack.json` (or reloading widgets) cannot keep
/// serving a stale icon.
fn pack_modified(theme_pack: &str, generation: u64) -> Option<u128> {
    let theme = theme_pack.trim();
    if theme.is_empty() {
        return None;
    }
    if let Ok(cache) = PACK_FINGERPRINT.read()
        && let Some((cached_theme, cached_generation, modified)) = cache.as_ref()
        && cached_theme == theme
        && *cached_generation == generation
    {
        return *modified;
    }
    let modified = paths::theme_root()
        .join(theme)
        .join("widgets")
        .join("icons")
        .join("pack.json")
        .metadata()
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|age| age.as_millis());
    if let Ok(mut cache) = PACK_FINGERPRINT.write() {
        *cache = Some((theme.to_owned(), generation, modified));
    }
    modified
}

/// Whether a cached resolution is still valid for the current inputs.
fn cache_entry_matches(
    cached: &CachedIcon,
    theme_pack: &str,
    override_text: Option<&str>,
    generation: u64,
    pack_modified: Option<u128>,
) -> bool {
    cached.theme_pack == theme_pack
        && cached.override_text.as_deref() == override_text
        && cached.pack_generation == generation
        && cached.pack_modified == pack_modified
}

/// Resolves the icon for `id`, falling back to `default`. Cached on the settings
/// fingerprint so repeated `chip_spec()` calls during animation stay allocation-light.
pub fn resolve_widget_icon(id: &str, settings: &DockSettings, default: WidgetIcon) -> WidgetIcon {
    let generation = opentaskbar_design::theme::ThemeManager::generation();
    let override_text = user_override(settings, id);
    let pack_modified = pack_modified(&settings.theme_pack, generation);
    if let Ok(cache) = ICON_CACHE.read()
        && let Some(cached) = cache.get(id)
        && cache_entry_matches(
            cached,
            &settings.theme_pack,
            override_text,
            generation,
            pack_modified,
        )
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
                theme_pack: settings.theme_pack.clone(),
                override_text: override_text.map(str::to_owned),
                pack_generation: generation,
                pack_modified,
                icon: icon.clone(),
            },
        );
    }
    icon
}

/// Drops icon resolutions and decoded PNG buffers after a widget Reload or theme change,
/// reclaiming capacity so stale theme icon assets are not retained across switches.
pub fn invalidate() {
    if let Ok(mut cache) = ICON_CACHE.write() {
        cache.clear();
        cache.shrink_to_fit();
    }
    if let Ok(mut cache) = DECODE_CACHE.write() {
        cache.clear_and_shrink();
    }
    if let Ok(mut fingerprint) = PACK_FINGERPRINT.write() {
        *fingerprint = None;
    }
}

/// Decodes a PNG into premultiplied BGRA32 pixels for Direct2D upload. Results
/// are cached by path under a strict byte and entry budget. A cache hit does no
/// filesystem work: [`invalidate`] (widget Reload / theme change) is the only
/// invalidation point, so a repaint never stats the asset.
pub fn load_bgra(path: &Path) -> Option<Arc<(u32, u32, Vec<u8>)>> {
    if let Ok(mut cache) = DECODE_CACHE.write()
        && let Some(pixels) = cache.get(path)
    {
        return Some(pixels);
    }

    let image = decode_icon_rgba(path)?;
    let decoded = rgba_to_premultiplied_bgra(image);
    if let Ok(mut cache) = DECODE_CACHE.write() {
        cache.insert(path.to_path_buf(), decoded.clone());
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
