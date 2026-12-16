//! Small previews shared by both file shelf presentations.
use opentaskbar_core::local_widget_data::{FileDropEntry, MAX_FILE_DROP_ITEMS};
use std::collections::VecDeque;
use std::path::Path;
use std::sync::{Arc, Mutex};

const SIDE: u32 = 80;
type Pixels = (u32, u32, Vec<u8>);

#[derive(Clone, PartialEq, Eq)]
pub struct Thumbnail(Arc<Pixels>);

impl Thumbnail {
    pub fn pixels(&self) -> &Pixels {
        &self.0
    }
}

// The island includes Debug output in its repaint key. Never format pixel data.
impl std::fmt::Debug for Thumbnail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Thumbnail({:p})", Arc::as_ptr(&self.0))
    }
}

struct Job {
    entry: FileDropEntry,
    repaint: Option<usize>,
}

struct Cache {
    ready: VecDeque<(FileDropEntry, Option<Thumbnail>)>,
    pending: VecDeque<Job>,
}

impl Cache {
    const fn new() -> Self {
        Self {
            ready: VecDeque::new(),
            pending: VecDeque::new(),
        }
    }

    fn insert(&mut self, entry: FileDropEntry, result: Option<Thumbnail>) {
        if self.ready.len() == MAX_FILE_DROP_ITEMS {
            self.ready.pop_front();
        }
        self.ready.push_back((entry, result));
    }

    // A cached decode failure is a hit as well. Avoid scheduling the same
    // unreadable file again every time the shelf repaints.
    fn lookup(&mut self, entry: &FileDropEntry) -> Option<&Option<Thumbnail>> {
        let index = self.ready.iter().position(|(key, _)| key == entry)?;
        let item = self.ready.remove(index)?;
        self.ready.push_back(item);
        self.ready.back().map(|(_, result)| result)
    }
}

static CACHE: Mutex<Cache> = Mutex::new(Cache::new());

fn format(path: &Path) -> Option<image::ImageFormat> {
    use image::ImageFormat::{Bmp, Gif, Jpeg, Png, WebP};
    let format = image::ImageFormat::from_extension(path.extension()?)?;
    matches!(format, Bmp | Gif | Jpeg | Png | WebP).then_some(format)
}

/// The island refreshes on its data tick. The list requests a repaint on completion.
pub fn request(entry: &FileDropEntry, repaint: Option<usize>) -> Option<Thumbnail> {
    format(Path::new(&entry.path))?;
    let mut cache = CACHE.lock().ok()?;
    if let Some(result) = cache.lookup(entry) {
        return result.clone();
    }
    if let Some(job) = cache.pending.iter_mut().find(|job| job.entry == *entry) {
        job.repaint = repaint.or(job.repaint);
        return None;
    }
    if cache.pending.len() >= MAX_FILE_DROP_ITEMS {
        return None;
    }
    cache.pending.push_back(Job {
        entry: entry.clone(),
        repaint,
    });
    // Keep the active job at the front until decoded, so concurrent paints
    // coalesce and only the empty -> nonempty transition launches a worker.
    if cache.pending.len() == 1
        && std::thread::Builder::new()
            .name("file-thumbnails".into())
            .spawn(work)
            .is_err()
    {
        cache.pending.clear();
    }
    None
}

fn work() {
    loop {
        let path = {
            let Ok(cache) = CACHE.lock() else { return };
            let Some(job) = cache.pending.front() else {
                return;
            };
            job.entry.path.clone()
        };
        let result = decode(Path::new(&path));
        let Ok(mut cache) = CACHE.lock() else { return };
        let Some(job) = cache.pending.pop_front() else {
            return;
        };
        cache.insert(job.entry, result);
        let finished = cache.pending.is_empty();
        drop(cache);
        if let Some(hwnd) = job.repaint.filter(|h| *h != 0) {
            // SAFETY: no pointers are passed into the window. A destroyed HWND
            // simply makes this best-effort invalidation fail.
            unsafe {
                windows_sys::Win32::Graphics::Gdi::InvalidateRect(hwnd as _, std::ptr::null(), 0)
            };
        }
        if finished {
            return;
        }
    }
}

fn decode(path: &Path) -> Option<Thumbnail> {
    let mut reader = image::ImageReader::open(path).ok()?;
    reader.set_format(format(path)?);
    scaled_thumbnail(reader)
}

fn scaled_thumbnail(
    mut reader: image::ImageReader<impl std::io::BufRead + std::io::Seek>,
) -> Option<Thumbnail> {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let scaled = reader.decode().ok()?.thumbnail(SIDE, SIDE).into_rgba8();
    let (w, h) = scaled.dimensions();
    let mut pixels = scaled.into_raw();
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
        let alpha = u16::from(pixel[3]);
        for channel in &mut pixel[..3] {
            *channel = ((u16::from(*channel) * alpha + 127) / 255) as u8;
        }
    }
    Some(Thumbnail(Arc::new((w, h, pixels))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_evicts_oldest_and_bounds_pixel_storage() {
        let mut cache = Cache::new();
        let bytes = (SIDE * SIDE * 4) as usize;
        for id in 0..(MAX_FILE_DROP_ITEMS * 2) as u64 {
            cache.insert(
                FileDropEntry {
                    id,
                    path: format!("{id}.png"),
                    added_at_unix_ms: id,
                },
                Some(Thumbnail(Arc::new((SIDE, SIDE, vec![0; bytes])))),
            );
        }
        assert_eq!(cache.ready.len(), MAX_FILE_DROP_ITEMS);
        assert_eq!(
            cache.ready.front().unwrap().0.id,
            MAX_FILE_DROP_ITEMS as u64
        );
        assert!(cache.ready.len() * bytes <= 1024 * 1024);
    }

    #[test]
    fn a_cached_failure_is_reused_and_refreshes_recency() {
        let entry = |id| FileDropEntry {
            id,
            path: format!("{id}.png"),
            added_at_unix_ms: id,
        };
        let mut cache = Cache::new();
        for id in 0..MAX_FILE_DROP_ITEMS as u64 {
            cache.insert(entry(id), None);
        }
        assert_eq!(cache.lookup(&entry(0)), Some(&None));
        cache.insert(entry(MAX_FILE_DROP_ITEMS as u64), None);
        assert_eq!(cache.lookup(&entry(1)), None);
        assert_eq!(cache.lookup(&entry(0)), Some(&None));
    }

    #[test]
    fn decodes_scaled_previews_and_rejects_corrupt_data() {
        use std::io::Cursor;
        let source = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            160,
            80,
            image::Rgb([255, 0, 0]),
        ));
        for ext in ["png", "jpeg", "gif", "webp", "bmp"] {
            let format = image::ImageFormat::from_extension(ext).unwrap();
            let mut data = Cursor::new(Vec::new());
            source.write_to(&mut data, format).unwrap();
            data.set_position(0);
            let thumb = scaled_thumbnail(image::ImageReader::with_format(data, format)).unwrap();
            let (w, h, pixels) = thumb.pixels();
            assert_eq!((*w, *h), (80, 40));
            assert!(pixels[0] < 5 && pixels[2] > 250 && pixels[3] == 255);
            let bad = image::ImageReader::with_format(Cursor::new(b"bad"), format);
            assert!(scaled_thumbnail(bad).is_none());
        }
    }

    #[test]
    fn only_supported_images_are_queued() {
        for ext in ["PNG", "jpg", "jpeg", "gif", "WebP", "bmp"] {
            assert!(format(Path::new(&format!("photo.{ext}"))).is_some());
        }
        assert!(format(Path::new("qwen4.py")).is_none());
        assert!(format(Path::new("icon.ico")).is_none());
    }
}
