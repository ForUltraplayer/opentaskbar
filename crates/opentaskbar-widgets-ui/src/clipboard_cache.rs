use std::collections::{HashMap, HashSet};
use std::io::Cursor;

use base64::Engine as _;
use opentaskbar_ui::flyout::FlyoutIcon;

pub const MAX_CLIPBOARD_B64_BYTES: usize = 11 * 1024 * 1024;
pub const MAX_CLIPBOARD_PNG_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_CLIPBOARD_IMAGE_DIM: u32 = 4096;
pub const MAX_CLIPBOARD_IMAGE_PIXELS: u64 = 16_777_216;
pub const CLIPBOARD_THUMB_MAX_EDGE: u32 = 96;
pub const CLIPBOARD_THUMB_CACHE_MAX_BYTES: usize = 2 * 1024 * 1024;
pub const CLIPBOARD_THUMB_CACHE_MAX_ENTRIES: usize =
    opentaskbar_core::local_widget_data::MAX_CLIPBOARD_HISTORY_ITEMS;

#[derive(Clone, Debug, PartialEq)]
pub struct ClipboardThumbnail {
    pub icon: std::sync::Arc<FlyoutIcon>,
    pub orig_w: u32,
    pub orig_h: u32,
    pub byte_len: usize,
}

struct CachedEntry {
    thumbnail: ClipboardThumbnail,
    last_used: u64,
    byte_len: usize,
}

pub struct ClipboardThumbnailCache {
    max_bytes: usize,
    max_entries: usize,
    total_bytes: usize,
    clock: u64,
    entries: HashMap<u64, CachedEntry>,
}

impl Default for ClipboardThumbnailCache {
    fn default() -> Self {
        Self::new(
            CLIPBOARD_THUMB_CACHE_MAX_BYTES,
            CLIPBOARD_THUMB_CACHE_MAX_ENTRIES,
        )
    }
}

impl ClipboardThumbnailCache {
    pub fn new(max_bytes: usize, max_entries: usize) -> Self {
        Self {
            max_bytes,
            max_entries,
            total_bytes: 0,
            clock: 0,
            entries: HashMap::new(),
        }
    }

    pub fn get_or_decode(&mut self, entry_id: u64, b64: &str) -> Option<ClipboardThumbnail> {
        if let Some(entry) = self.entries.get_mut(&entry_id) {
            self.clock = self.clock.wrapping_add(1);
            entry.last_used = self.clock;
            return Some(entry.thumbnail.clone());
        }
        let thumbnail = decode_clipboard_thumbnail_bounded(b64)?;
        let entry_bytes = thumbnail.byte_len;
        if self.max_entries == 0 || entry_bytes > self.max_bytes {
            return Some(thumbnail);
        }
        self.evict_until_fits(entry_bytes);
        self.clock = self.clock.wrapping_add(1);
        self.total_bytes = self.total_bytes.saturating_add(entry_bytes);
        self.entries.insert(
            entry_id,
            CachedEntry {
                thumbnail: thumbnail.clone(),
                last_used: self.clock,
                byte_len: entry_bytes,
            },
        );
        Some(thumbnail)
    }

    pub fn remove(&mut self, entry_id: u64) -> bool {
        let Some(entry) = self.entries.remove(&entry_id) else {
            return false;
        };
        self.total_bytes = self.total_bytes.saturating_sub(entry.byte_len);
        true
    }

    pub fn retain_ids(&mut self, valid_ids: &HashSet<u64>) {
        let mut removed_bytes = 0usize;
        self.entries.retain(|id, entry| {
            let keep = valid_ids.contains(id);
            if !keep {
                removed_bytes = removed_bytes.saturating_add(entry.byte_len);
            }
            keep
        });
        self.total_bytes = self.total_bytes.saturating_sub(removed_bytes);
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.total_bytes = 0;
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn total_bytes(&self) -> usize {
        self.total_bytes
    }

    fn evict_until_fits(&mut self, entry_bytes: usize) {
        while self.entries.len() >= self.max_entries
            || self.total_bytes.saturating_add(entry_bytes) > self.max_bytes
        {
            let Some(oldest_id) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(id, _)| *id)
            else {
                break;
            };
            let _ = self.remove(oldest_id);
        }
    }
}

pub fn decode_clipboard_thumbnail_bounded(b64: &str) -> Option<ClipboardThumbnail> {
    if b64.is_empty() || b64.len() > MAX_CLIPBOARD_B64_BYTES {
        return None;
    }
    let bytes = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
    if bytes.len() > MAX_CLIPBOARD_PNG_BYTES {
        return None;
    }
    let (orig_w, orig_h) =
        image::ImageReader::with_format(Cursor::new(&bytes), image::ImageFormat::Png)
            .into_dimensions()
            .ok()?;
    if orig_w == 0
        || orig_h == 0
        || orig_w > MAX_CLIPBOARD_IMAGE_DIM
        || orig_h > MAX_CLIPBOARD_IMAGE_DIM
        || u64::from(orig_w) * u64::from(orig_h) > MAX_CLIPBOARD_IMAGE_PIXELS
    {
        return None;
    }
    let img = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png).ok()?;
    let scaled = img
        .thumbnail(CLIPBOARD_THUMB_MAX_EDGE, CLIPBOARD_THUMB_MAX_EDGE)
        .to_rgba8();
    let mut bgra = Vec::with_capacity(scaled.as_raw().len());
    for px in scaled.as_raw().as_chunks::<4>().0 {
        bgra.push(px[2]);
        bgra.push(px[1]);
        bgra.push(px[0]);
        bgra.push(px[3]);
    }
    let byte_len = bgra.len();
    Some(ClipboardThumbnail {
        icon: std::sync::Arc::new(FlyoutIcon {
            width: scaled.width(),
            height: scaled.height(),
            bgra: bgra.into(),
        }),
        orig_w,
        orig_h,
        byte_len,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine as _;

    fn encode_png_b64(width: u32, height: u32, px: [u8; 4]) -> String {
        let img = image::RgbaImage::from_pixel(width, height, image::Rgba(px));
        let mut bytes = Cursor::new(Vec::<u8>::new());
        let written =
            image::DynamicImage::ImageRgba8(img).write_to(&mut bytes, image::ImageFormat::Png);
        if written.is_err() {
            return String::new();
        }
        base64::engine::general_purpose::STANDARD.encode(bytes.into_inner())
    }

    fn cached(cache: &mut ClipboardThumbnailCache, entry_id: u64) -> bool {
        cache.get_or_decode(entry_id, "").is_some()
    }

    #[test]
    fn decode_rejects_malformed_and_oversized_input() {
        assert!(decode_clipboard_thumbnail_bounded("").is_none());
        assert!(decode_clipboard_thumbnail_bounded("not base64!!!").is_none());
        let oversized = "A".repeat(MAX_CLIPBOARD_B64_BYTES + 1);
        assert!(decode_clipboard_thumbnail_bounded(&oversized).is_none());
        let non_png = base64::engine::general_purpose::STANDARD.encode(b"hello world");
        assert!(decode_clipboard_thumbnail_bounded(&non_png).is_none());
    }

    #[test]
    fn decode_downscales_and_converts_rgba_to_bgra() {
        let b64 = encode_png_b64(200, 100, [0x11, 0x22, 0x33, 0x44]);
        let thumb = decode_clipboard_thumbnail_bounded(&b64);
        assert!(thumb.is_some());
        if let Some(thumb) = thumb {
            assert_eq!(thumb.orig_w, 200);
            assert_eq!(thumb.orig_h, 100);
            assert!(thumb.icon.width <= CLIPBOARD_THUMB_MAX_EDGE);
            assert!(thumb.icon.height <= CLIPBOARD_THUMB_MAX_EDGE);
            assert_eq!(thumb.icon.width, CLIPBOARD_THUMB_MAX_EDGE);
            assert_eq!(thumb.icon.height, 48);
            assert_eq!(thumb.byte_len, thumb.icon.bgra.len());
            let first = thumb.icon.bgra.as_chunks::<4>().0.first().copied();
            assert_eq!(first, Some([0x33, 0x22, 0x11, 0x44]));
        }
    }

    #[test]
    fn cached_pixels_are_shared_and_released_on_removal() {
        let mut cache = ClipboardThumbnailCache::default();
        let b64 = encode_png_b64(96, 96, [0, 0, 0, 255]);
        let first = cache.get_or_decode(1, &b64);
        let second = cache.get_or_decode(1, &b64);
        assert!(first.is_some() && second.is_some());
        if let (Some(a), Some(b)) = (first, second) {
            assert!(std::sync::Arc::ptr_eq(&a.icon, &b.icon));
            let pixels = std::sync::Arc::downgrade(&a.icon);
            drop((a, b));
            assert!(cache.remove(1));
            assert!(pixels.upgrade().is_none());
        }
    }

    #[test]
    fn cache_evicts_by_entry_count_and_keeps_recently_used() {
        let b64 = encode_png_b64(64, 64, [0x10, 0x20, 0x30, 0xff]);
        let mut cache = ClipboardThumbnailCache::new(usize::MAX, 2);
        assert!(cache.get_or_decode(1, &b64).is_some());
        assert!(cache.get_or_decode(2, &b64).is_some());
        assert_eq!(cache.len(), 2);

        assert!(cache.get_or_decode(3, &b64).is_some());
        assert_eq!(cache.len(), 2);
        assert!(!cached(&mut cache, 1));
        assert!(cached(&mut cache, 2));
        assert!(cached(&mut cache, 3));

        let mut recent = ClipboardThumbnailCache::new(usize::MAX, 2);
        assert!(recent.get_or_decode(1, &b64).is_some());
        assert!(recent.get_or_decode(2, &b64).is_some());
        assert!(cached(&mut recent, 1));
        assert!(recent.get_or_decode(3, &b64).is_some());
        assert_eq!(recent.len(), 2);
        assert!(cached(&mut recent, 1));
        assert!(!cached(&mut recent, 2));
        assert!(cached(&mut recent, 3));
    }

    #[test]
    fn cache_evicts_by_byte_budget() {
        let b64 = encode_png_b64(96, 96, [0x11, 0x22, 0x33, 0x44]);
        let unit_bytes = decode_clipboard_thumbnail_bounded(&b64).map_or(0, |thumb| thumb.byte_len);
        assert!(unit_bytes > 0, "fixture should decode");

        let mut cache = ClipboardThumbnailCache::new(unit_bytes * 2, 10);
        assert!(cache.get_or_decode(1, &b64).is_some());
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.total_bytes(), unit_bytes);
        assert!(cache.get_or_decode(2, &b64).is_some());
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.total_bytes(), unit_bytes * 2);
        assert!(cache.get_or_decode(3, &b64).is_some());
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.total_bytes(), unit_bytes * 2);
        assert!(!cached(&mut cache, 1));
        assert!(cached(&mut cache, 2));
        assert!(cached(&mut cache, 3));
    }

    #[test]
    fn cache_remove_retain_and_clear_release_entries() {
        let b64 = encode_png_b64(32, 32, [0x01, 0x02, 0x03, 0xff]);
        let unit_bytes = decode_clipboard_thumbnail_bounded(&b64).map_or(0, |thumb| thumb.byte_len);
        assert!(unit_bytes > 0, "fixture should decode");

        let mut cache = ClipboardThumbnailCache::new(usize::MAX, 10);
        assert!(cache.get_or_decode(1, &b64).is_some());
        assert!(cache.get_or_decode(2, &b64).is_some());
        assert!(cache.get_or_decode(3, &b64).is_some());
        assert_eq!(cache.len(), 3);
        assert_eq!(cache.total_bytes(), unit_bytes * 3);

        assert!(cache.remove(2));
        assert!(!cache.remove(2));
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.total_bytes(), unit_bytes * 2);

        let mut valid = HashSet::new();
        valid.insert(1u64);
        cache.retain_ids(&valid);
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.total_bytes(), unit_bytes);

        cache.clear();
        assert!(cache.is_empty());
        assert_eq!(cache.len(), 0);
        assert_eq!(cache.total_bytes(), 0);
    }
}
