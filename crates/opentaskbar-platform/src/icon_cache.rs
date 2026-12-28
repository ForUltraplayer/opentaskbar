//! Persistent raw-BGRA icon disk cache + short-lived out-of-process icon worker.
//!
//! Multi-tier extraction pipeline:
//! - For `shell:AppsFolder\<AUMID>` (Store/MSIX/inbox apps):
//!   1. Registered package root / `AppxManifest.xml` -> MRT qualified PNG asset selection
//!      (prefers `targetsize-*_altform-unplated` over plated Start-menu tiles).
//!   2. `IShellItemImageFactory::GetImage(SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK)` -> retry without
//!      `SIIGBF_ICONONLY` if blank/failed.
//!   3. AppsFolder PIDL -> `SHGetFileInfoW(SHGFI_PIDL | SHGFI_ICON | SHGFI_LARGEICON)`.
//! - For classic filesystem specs (`.exe`/`.ico`/`.dll`/`.lnk`):
//!   1. `PrivateExtractIconsW`
//!   2. `IShellItemImageFactory`
//!   3. `SHGetFileInfoW(SHGFI_ICON | SHGFI_LARGEICON)`
//! - Every extracted, cached, or decoded buffer passes a strict visibility gate (`max_alpha > 0`)
//!   and aspect-ratio-preserving square normalization before being returned or cached.
#![allow(clippy::ref_as_ptr)]
#![allow(clippy::borrow_as_ptr)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(
    clippy::case_sensitive_file_extension_comparisons,
    clippy::cast_lossless,
    clippy::comparison_chain,
    clippy::map_unwrap_or,
    clippy::redundant_closure_for_method_calls,
    clippy::unnested_or_patterns
)]

use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, OnceLock, RwLock, Weak, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::com::ComApartment;
use super::icon_resample::resize_lanczos3;
use super::pins::{apps_folder_id, package_install_roots, registered_package_entries};
use super::win32_helpers::{CREATE_NO_WINDOW, wide};

use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::{DeleteObject, HBITMAP, HGDIOBJ};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    ILFree, IShellItemImageFactory, SHCreateItemFromParsingName, SHParseDisplayName,
    SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY,
};
use windows::core::HSTRING;
use windows_sys::Win32::Foundation::{FreeLibrary, HMODULE, HRSRC, HWND};
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP as SYS_BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS,
    DeleteDC, DeleteObject as SysDeleteObject, GetDIBits, GetObjectW as SysGetObjectW,
    HBITMAP as SYS_HBITMAP, HDC,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL, GetDriveTypeW,
};
use windows_sys::Win32::System::LibraryLoader::{
    EnumResourceNamesW, FindResourceW, LOAD_LIBRARY_AS_DATAFILE, LOAD_LIBRARY_AS_IMAGE_RESOURCE,
    LoadLibraryExW, LoadResource, LockResource, SizeofResource,
};
use windows_sys::Win32::UI::Shell::{
    SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGFI_PIDL, SHGFI_USEFILEATTRIBUTES, SHGSI_ICON,
    SHGSI_LARGEICON, SHGetFileInfoW, SHGetStockIconInfo, SHSTOCKICONINFO, SIID_RECYCLER,
    SIID_RECYCLERFULL,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, GCLP_HICON, GCLP_HICONSM, GET_CLASS_LONG_INDEX, GetIconInfo, HICON, ICON_BIG,
    ICON_SMALL, ICON_SMALL2, ICONINFO, PrivateExtractIconsW, RT_GROUP_ICON, SMTO_ABORTIFHUNG,
    SendMessageTimeoutW, WM_GETICON,
};

pub const WORKER_ARG: &str = "--extract-icons";

/// Native rasterisation size (physical px) of every app/folder icon this module extracts.
/// The dock's slot-icon transforms scale surfaces by `ICON_PX`, so keep them in sync.
pub const ICON_PX: u32 = 64;
/// The Recycle Bin is extracted sharper than ordinary slot icons; the dock scales its
/// surface by this value instead of [`ICON_PX`].
pub const RECYCLE_BIN_ICON_PX: u32 = 256;

// OTICON11: the header carries a checksum of the pixels. Entries written without
// one cannot be told apart from damaged ones, so they are extracted again.
const CACHE_MAGIC: &[u8; 8] = b"OTICON11";
const CACHE_HEADER_LEN: usize = 32;
const MAX_DIM: u32 = 256;
/// Pre-decode gates for [`decode_image_file`]: legitimately oversized pack
/// icons (above [`MAX_DIM`]) are downscaled, but a decompression bomb must
/// not force a giant allocation in the calling process first.
const MAX_DECODE_DIM: u32 = 4096;
const MAX_DECODE_ALLOC_BYTES: u64 = 64 * 1024 * 1024;
const MAX_DECODE_FILE_BYTES: u64 = 32 * 1024 * 1024;
const MEMORY_CACHE_CAPACITY: usize = 256;
/// Upper bound on BGRA payload bytes held by the memory cache (high-DPI churn guard).
/// 12 MiB still holds 150+ dock icons at 64px (16 KiB each) while halving peak idle RAM.
const MEMORY_CACHE_MAX_BYTES: usize = 12 * 1024 * 1024;
/// Extension-keyed generic icons are [`ICON_PX`]-square (16 KiB each), so 96 entries also stop
/// at 1.5 MiB instead of the previous 4 MiB (256 x 16 KiB) ceiling.
const GENERIC_ICON_CACHE_CAPACITY: usize = 96;
const GENERIC_ICON_CACHE_MAX_BYTES: usize = 1536 * 1024;
/// Flyout row icons are 32x32 (4 KiB each); slots also memoise a failed extraction.
const PROCESS_ICON_CACHE_CAPACITY: usize = 96;
const PROCESS_ICON_CACHE_MAX_BYTES: usize = 384 * 1024;
/// How long a failed row icon is remembered. An executable that is being updated or sits on
/// a drive that is still waking up fails only for a moment and must not stay blank.
const PROCESS_ICON_MISS_TTL: Duration = Duration::from_secs(60);
/// Disk-cache bounds, enforced by [`maybe_prune_disk_cache`]: entries older
/// than the age cap are removed outright, and the oldest entries are evicted
/// until both the file-count and total-bytes caps hold. Without this the
/// `.oticon` files of uninstalled apps accumulated forever.
const DISK_CACHE_MAX_FILES: usize = 2048;
const DISK_CACHE_MAX_BYTES: u64 = 64 * 1024 * 1024;
const DISK_CACHE_MAX_AGE: Duration = Duration::from_hours(90 * 24);
/// How often one process re-checks the disk-cache bounds (each check is a
/// `read_dir` over the cache, so it must not run on every cache write).
const DISK_CACHE_PRUNE_INTERVAL: Duration = Duration::from_hours(1);
const WORKER_REQUEST_DEADLINE: Duration = Duration::from_millis(1500);
/// A fresh worker first loads the program image and COM. On a cold disk at sign-in that alone
/// can outlast [`WORKER_REQUEST_DEADLINE`], so the start is awaited apart from the first icon.
#[cfg(not(test))]
const WORKER_START_DEADLINE: Duration = Duration::from_secs(8);
/// The tests start a script host as a stand-in worker, which can take longer than the real
/// worker on a busy build machine.
#[cfg(test)]
const WORKER_START_DEADLINE: Duration = Duration::from_secs(60);
const HWND_ICON_TIMEOUT_MS: u32 = 150;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawIcon {
    pub width: u32,
    pub height: u32,
    /// Top-down straight BGRA32 pixels. `Arc` lets the disk and memory caches hand off
    /// their buffer without copying the ~16 KiB payload on every cache hit.
    pub pixels: Arc<[u8]>,
}

// ============================================================================================
// Bounded in-memory LRU icon cache & generic extension icon cache
// ============================================================================================

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct MemoryCacheKey {
    spec_lower: String,
    size: u32,
}

struct MemoryCacheEntry {
    icon: RawIcon,
    last_used: AtomicU64,
}

struct MemoryIconCache {
    entries: HashMap<MemoryCacheKey, MemoryCacheEntry>,
    /// Sum of `pixels.len()` over `entries`; kept in step by `insert` / `recompute_bytes`.
    bytes: usize,
}

impl MemoryIconCache {
    fn recompute_bytes(&mut self) {
        self.bytes = self
            .entries
            .values()
            .map(|entry| entry.icon.pixels.len())
            .sum();
    }

    fn evict_oldest(&mut self) -> bool {
        let Some(oldest) = self
            .entries
            .iter()
            .min_by_key(|(_, entry)| entry.last_used.load(Ordering::Relaxed))
            .map(|(key, _)| key.clone())
        else {
            return false;
        };
        if let Some(entry) = self.entries.remove(&oldest) {
            self.bytes = self.bytes.saturating_sub(entry.icon.pixels.len());
        }
        true
    }

    /// Inserts `icon`, evicting least-recently-used entries until both the entry cap and the
    /// byte budget hold. A payload larger than the whole budget is not cached.
    fn insert(
        &mut self,
        key: MemoryCacheKey,
        icon: &RawIcon,
        tick: u64,
        max_entries: usize,
        max_bytes: usize,
    ) {
        let size = icon.pixels.len();
        if size > max_bytes || max_entries == 0 {
            return;
        }
        if let Some(previous) = self.entries.remove(&key) {
            self.bytes = self.bytes.saturating_sub(previous.icon.pixels.len());
        }
        while self.entries.len() >= max_entries || self.bytes.saturating_add(size) > max_bytes {
            if !self.evict_oldest() {
                break;
            }
        }
        self.bytes += size;
        self.entries.insert(
            key,
            MemoryCacheEntry {
                icon: icon.clone(),
                last_used: AtomicU64::new(tick),
            },
        );
    }
}

/// BGRA payload size of one cache entry, so the secondary icon caches can enforce a byte
/// budget instead of only counting entries.
trait IconEntryBytes {
    fn icon_bytes(&self) -> usize;
}

impl IconEntryBytes for RawIcon {
    fn icon_bytes(&self) -> usize {
        self.pixels.len()
    }
}

/// Outcome of one flyout row icon extraction.
enum ProcessIconSlot {
    Found(RawIcon),
    /// Nothing usable came back at this time.
    Missing(Instant),
}

impl ProcessIconSlot {
    fn icon(&self) -> Option<RawIcon> {
        match self {
            Self::Found(icon) => Some(icon.clone()),
            Self::Missing(_) => None,
        }
    }

    /// Whether this is a failure that is old enough to try again.
    fn retry_due(&self, now: Instant) -> bool {
        matches!(self, Self::Missing(at)
            if now.saturating_duration_since(*at) >= PROCESS_ICON_MISS_TTL)
    }
}

impl IconEntryBytes for ProcessIconSlot {
    fn icon_bytes(&self) -> usize {
        match self {
            Self::Found(icon) => icon.pixels.len(),
            Self::Missing(_) => 0,
        }
    }
}

/// Entry- and byte-bounded icon map used by the two secondary caches.
///
/// The previous shape was a bare `HashMap` with an entry cap and no byte budget, so 256 cached
/// 64px extension icons pinned 4 MiB for the whole process lifetime. Eviction stays wholesale
/// (what the old code did when the map filled up) so a pathological icon set can never exceed
/// `max_bytes`, and [`Self::release`] hands the map and its payloads back to the allocator.
struct BoundedIconCache<V: IconEntryBytes> {
    entries: HashMap<String, V>,
    /// Sum of `icon_bytes()` over `entries`.
    bytes: usize,
    max_entries: usize,
    max_bytes: usize,
}

impl<V: IconEntryBytes> BoundedIconCache<V> {
    fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            entries: HashMap::with_capacity(max_entries.min(32)),
            bytes: 0,
            max_entries,
            max_bytes,
        }
    }

    fn get(&self, key: &str) -> Option<&V> {
        self.entries.get(key)
    }

    /// Byte total of the retained payloads (test/diagnostic hook).
    #[cfg(test)]
    fn retained_bytes(&self) -> usize {
        self.bytes
    }

    /// Recomputes `bytes` from retained entries (used when recovering a poisoned lock).
    fn recompute_bytes(&mut self) {
        self.bytes = self.entries.values().map(IconEntryBytes::icon_bytes).sum();
    }

    /// Inserts `value`, dropping every retained entry when either cap would break. A payload
    /// larger than the whole budget is not cached at all.
    fn insert(&mut self, key: String, value: V) {
        let size = value.icon_bytes();
        if size > self.max_bytes || self.max_entries == 0 {
            return;
        }
        if let Some(previous) = self.entries.remove(&key) {
            self.bytes = self.bytes.saturating_sub(previous.icon_bytes());
        }
        if self.entries.len() >= self.max_entries
            || self.bytes.saturating_add(size) > self.max_bytes
        {
            self.entries.clear();
            self.bytes = 0;
        }
        self.bytes = self.bytes.saturating_add(size);
        self.entries.insert(key, value);
    }

    /// Drops every entry and returns the map plus its BGRA buffers to the allocator.
    fn release(&mut self) {
        self.entries = HashMap::new();
        self.bytes = 0;
    }
}

static MEMORY_CACHE: OnceLock<RwLock<MemoryIconCache>> = OnceLock::new();
static MEMORY_CACHE_TICK: AtomicU64 = AtomicU64::new(1);
static GENERIC_ICON_CACHE: OnceLock<RwLock<BoundedIconCache<RawIcon>>> = OnceLock::new();
static PROCESS_ICON_CACHE: LazyLock<Mutex<BoundedIconCache<ProcessIconSlot>>> =
    LazyLock::new(|| {
        Mutex::new(BoundedIconCache::new(
            PROCESS_ICON_CACHE_CAPACITY,
            PROCESS_ICON_CACHE_MAX_BYTES,
        ))
    });

fn memory_cache() -> &'static RwLock<MemoryIconCache> {
    MEMORY_CACHE.get_or_init(|| {
        RwLock::new(MemoryIconCache {
            entries: HashMap::with_capacity(64),
            bytes: 0,
        })
    })
}

fn generic_icon_cache() -> &'static RwLock<BoundedIconCache<RawIcon>> {
    GENERIC_ICON_CACHE.get_or_init(|| {
        RwLock::new(BoundedIconCache::new(
            GENERIC_ICON_CACHE_CAPACITY,
            GENERIC_ICON_CACHE_MAX_BYTES,
        ))
    })
}

fn lock_bounded_cache_write<V: IconEntryBytes>(
    lock: &RwLock<BoundedIconCache<V>>,
) -> std::sync::RwLockWriteGuard<'_, BoundedIconCache<V>> {
    lock.write().unwrap_or_else(|poisoned| {
        // A panic mid-update may have left `bytes` out of step with `entries`.
        let mut guard = poisoned.into_inner();
        guard.recompute_bytes();
        lock.clear_poison();
        guard
    })
}

fn memory_cache_key(spec: &str, size: u32) -> MemoryCacheKey {
    MemoryCacheKey {
        spec_lower: spec.trim().to_ascii_lowercase(),
        size,
    }
}

fn lookup_memory_cached_raw(spec: &str, size: u32) -> Option<RawIcon> {
    if spec.trim().is_empty() || size == 0 || size > MAX_DIM {
        return None;
    }
    let key = memory_cache_key(spec, size);
    let guard = memory_cache()
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let entry = guard.entries.get(&key)?;
    entry.last_used.store(
        MEMORY_CACHE_TICK.fetch_add(1, Ordering::Relaxed),
        Ordering::Relaxed,
    );
    let icon = entry.icon.clone();
    drop(guard);
    Some(icon)
}

fn insert_memory_cache(spec: &str, size: u32, icon: &RawIcon) {
    if spec.trim().is_empty()
        || size == 0
        || size > MAX_DIM
        || !has_visible_pixels(&icon.pixels, icon.width, icon.height)
    {
        return;
    }
    let key = memory_cache_key(spec, size);
    let tick = MEMORY_CACHE_TICK.fetch_add(1, Ordering::Relaxed);
    let mut guard = memory_cache().write().unwrap_or_else(|poisoned| {
        // A panic mid-update may have left `bytes` out of step with `entries`.
        let mut guard = poisoned.into_inner();
        guard.recompute_bytes();
        memory_cache().clear_poison();
        guard
    });
    guard.insert(
        key,
        icon,
        tick,
        MEMORY_CACHE_CAPACITY,
        MEMORY_CACHE_MAX_BYTES,
    );
}
/// Pure in-memory LRU lookup (zero disk I/O, zero IPC).
pub fn lookup_memory_cached(spec: &str, size: u32) -> Option<(u32, u32, Vec<u8>)> {
    lookup_memory_cached_raw(spec, size).map(raw_to_tuple)
}

/// Extracts and caches an executable icon at the requested pixel size (e.g. 128 or 256)
/// using the bounded in-memory LRU cache so high-DPI switchers never upscale 32/64 px icons.
pub fn lookup_or_extract_sized(exe_path: &str, size: u32) -> Option<RawIcon> {
    let trimmed = exe_path.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(cached) = lookup_memory_cached_raw(trimmed, size) {
        return Some(cached);
    }
    let icon = extract_best_sized(trimmed, size)?;
    insert_memory_cache(trimmed, size, &icon);
    Some(icon)
}

/// Pure in-memory LRU lookup returning the shared [`RawIcon`] without copying pixels.
pub(crate) fn lookup_memory_cached_raw_sized(spec: &str, size: u32) -> Option<RawIcon> {
    lookup_memory_cached_raw(spec, size)
}

/// Non-blocking memory-cache lookup for a dock icon at [`ICON_PX`]: returns
/// nothing instead of waiting while a writer holds the cache lock.
pub(crate) fn try_dock_icon(spec: &str) -> Option<RawIcon> {
    if spec.trim().is_empty() {
        return None;
    }
    let key = memory_cache_key(spec, ICON_PX);
    let guard = memory_cache().try_read().ok()?;
    let entry = guard.entries.get(&key)?;
    entry.last_used.store(
        MEMORY_CACHE_TICK.fetch_add(1, Ordering::Relaxed),
        Ordering::Relaxed,
    );
    let icon = entry.icon.clone();
    drop(guard);
    Some(icon)
}

/// Pre-extracts the executable's icon into the memory cache so a Screen Time
/// preview row can paint it without a synchronous shell extraction.
pub fn warm_preview_executable(path: &str) {
    if let Some(icon) = extract_best_sized(path, ICON_PX) {
        insert_memory_cache(path, ICON_PX, &icon);
    }
}

/// Inserts a validated icon into the bounded in-memory LRU cache at `size`.
pub fn insert_memory_cache_sized(spec: &str, size: u32, icon: &RawIcon) {
    insert_memory_cache(spec, size, icon);
}

fn raw_to_tuple(icon: RawIcon) -> (u32, u32, Vec<u8>) {
    (icon.width, icon.height, icon.pixels.to_vec())
}

// ============================================================================================
// Validation & square normalization
// ============================================================================================

/// Rejects empty, wrong-length, out-of-bounds, or all-transparent (`max_alpha == 0`) buffers.
fn has_visible_pixels(pixels: &[u8], width: u32, height: u32) -> bool {
    if width == 0 || height == 0 || width > MAX_DIM || height > MAX_DIM {
        return false;
    }
    let Some(expected) = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
    else {
        return false;
    };
    if pixels.len() != expected {
        return false;
    }
    pixels.as_chunks::<4>().0.iter().any(|p| p[3] != 0)
}

/// Tonal kind of a transparency-backed, single-colour glyph icon.
///
/// Only icons whose visible pixels are overwhelmingly one extreme-luminance
/// colour (a white or black logo) qualify. Multi-colour pictorial artwork
/// (folders, the Recycle Bin, document/image glyphs) is always [`Self::None`]:
/// its mean luminance can sit near either extreme while no single colour
/// dominates, and reframing it behind a disc reads as a dirty square.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GlyphTone {
    /// Opaque art, mid-tone art, or multi-colour pictorial icon; draw bare.
    #[default]
    None,
    /// Predominantly white glyph on transparency. Needs a dark halo only
    /// on a light pill; on a dark pill it already reads.
    Light,
    /// Predominantly black glyph on transparency. Needs a light halo only
    /// on a dark pill; on a light pill it already reads.
    Dark,
}

/// Maximum visible-pixel coverage for a glyph: at or above this the icon is
/// opaque-style art carrying its own background and is never reframed.
const GLYPH_MAX_COVERAGE: f64 = 0.85;
/// Minimum alpha-weighted share of the dominant extreme-luminance cluster.
/// Measured false positives sit well below this: folders average luminance
/// 0.66-0.75 spread across yellow/blue/white, the Recycle Bin 0.59-0.69
/// across blue/grey, and page/image icons near 0.68 dominated by a white
/// sheet plus coloured marks, none puts >=80% of its visible weight in a
/// single extreme cluster. Genuine white/black logos (e.g. mean luminance
/// 1.00 at 0.47 coverage) put essentially all of theirs there; the 20%
/// slack absorbs anti-aliased edges and resampling noise.
const GLYPH_MIN_DOMINANT_SHARE: f64 = 0.80;
/// A small amount of opposite-tone noise is acceptable, but intentional
/// light-on-dark or dark-on-light artwork already has its own contrast.
const GLYPH_MAX_OPPOSITE_SHARE: f64 = 0.02;
/// Relative-luminance floor for the white cluster.
const GLYPH_WHITE_LUMINANCE: f64 = 0.85;
/// Relative-luminance ceiling for the black cluster.
const GLYPH_BLACK_LUMINANCE: f64 = 0.12;

fn srgb_channel_luminance(channel: u8) -> f64 {
    let s = f64::from(channel) / 255.0;
    if s <= 0.04045 {
        s / 12.92
    } else {
        ((s + 0.055) / 1.055).powf(2.4)
    }
}

/// Classifies a straight-BGRA icon from its pixels alone, once at load time.
/// The answer describes the glyph, not a baked disc, so the dock can pick a
/// silhouette halo per current pill tone without rescanning pixels per frame.
#[must_use]
pub fn icon_glyph_tone(pixels: &[u8], width: u32, height: u32) -> GlyphTone {
    let Some(expected) = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
    else {
        return GlyphTone::None;
    };
    if expected == 0 || pixels.len() != expected {
        return GlyphTone::None;
    }
    let total = (width as usize) * (height as usize);
    let mut visible = 0usize;
    let mut alpha_sum = 0.0f64;
    let mut white_sum = 0.0f64;
    let mut black_sum = 0.0f64;
    for pixel in pixels.as_chunks::<4>().0 {
        let alpha = pixel[3];
        if alpha == 0 {
            continue;
        }
        visible += 1;
        let weight = f64::from(alpha) / 255.0;
        alpha_sum += weight;
        // Straight BGRA: B, G, R, A. Anti-aliased edge pixels keep the
        // glyph's straight-RGB colour, so they stay in the extreme cluster.
        let luminance = 0.2126 * srgb_channel_luminance(pixel[2])
            + 0.7152 * srgb_channel_luminance(pixel[1])
            + 0.0722 * srgb_channel_luminance(pixel[0]);
        if luminance > GLYPH_WHITE_LUMINANCE {
            white_sum += weight;
        } else if luminance < GLYPH_BLACK_LUMINANCE {
            black_sum += weight;
        }
    }
    if visible == 0 || alpha_sum == 0.0 {
        return GlyphTone::None;
    }
    // Opaque (or near-opaque) art carries its own background; never reframe it.
    if visible as f64 / total as f64 >= GLYPH_MAX_COVERAGE {
        return GlyphTone::None;
    }
    let white_share = white_sum / alpha_sum;
    let black_share = black_sum / alpha_sum;
    if white_share >= GLYPH_MIN_DOMINANT_SHARE && black_share <= GLYPH_MAX_OPPOSITE_SHARE {
        GlyphTone::Light
    } else if black_share >= GLYPH_MIN_DOMINANT_SHARE && white_share <= GLYPH_MAX_OPPOSITE_SHARE {
        GlyphTone::Dark
    } else {
        GlyphTone::None
    }
}

impl RawIcon {
    /// [`icon_glyph_tone`] for this icon's pixels.
    #[must_use]
    pub fn glyph_tone(&self) -> GlyphTone {
        icon_glyph_tone(&self.pixels, self.width, self.height)
    }
}

/// Alpha silhouette of a straight-BGRA icon dilated by `radius` px on every
/// side (separable max filter, so cost is linear in the radius). Returns one
/// alpha byte per pixel, or an empty vec for a malformed buffer. Callers
/// render this shape behind the glyph itself, so a contrast halo hugs the
/// artwork instead of filling the whole surface.
#[must_use]
pub fn dilated_alpha_silhouette(pixels: &[u8], width: u32, height: u32, radius: u32) -> Vec<u8> {
    let (w, h) = (width as usize, height as usize);
    let Some(expected) = w.checked_mul(h).and_then(|n| n.checked_mul(4)) else {
        return Vec::new();
    };
    if expected == 0 || pixels.len() != expected {
        return Vec::new();
    }
    let r = radius.min(width.max(height));
    let alpha_at = |x: usize, y: usize| pixels[(y * w + x) * 4 + 3];
    // Horizontal max pass.
    let mut pass = vec![0u8; w * h];
    for y in 0..h {
        for x in 0..w {
            let lo = x.saturating_sub(r as usize);
            let hi = (x + r as usize).min(w - 1);
            pass[y * w + x] = (lo..=hi).map(|nx| alpha_at(nx, y)).max().unwrap_or(0);
        }
    }
    // Vertical max pass over the horizontal result.
    let mut out = vec![0u8; w * h];
    for y in 0..h {
        let lo = y.saturating_sub(r as usize);
        let hi = (y + r as usize).min(h - 1);
        for x in 0..w {
            out[y * w + x] = (lo..=hi).map(|ny| pass[ny * w + x]).max().unwrap_or(0);
        }
    }
    out
}

/// Cropped-bounding-box coverage at or above which an icon counts as
/// near-opaque square art (sharp tile 1.00, rounded tile ~0.96) and gets
/// optically padded during normalization. Transparent glyphs measure well
/// below this (inscribed circle 0.79, folders ~0.73, Recycle Bin ~0.87).
const OPAQUE_SQUARE_MIN_COVERAGE: f64 = 0.92;
/// Rendered size, as a percentage of the canvas, for opaque square art.
const OPAQUE_SQUARE_SCALE_PERCENT: u32 = 86;

/// Pure optical-size policy for [`normalize_to_square_with_upscale`].
fn opaque_square_scale_percent(coverage: f64) -> u32 {
    if coverage >= OPAQUE_SQUARE_MIN_COVERAGE {
        OPAQUE_SQUARE_SCALE_PERCENT
    } else {
        100
    }
}

/// Normalizes a validated straight-BGRA icon onto a `target_size x target_size` square canvas,
/// cropping transparent outer padding, preserving aspect ratio and rejecting blank outputs.
fn normalize_to_square(icon: RawIcon, target_size: u32) -> Option<RawIcon> {
    normalize_to_square_with_upscale(icon, target_size, true)
}

/// Same as [`normalize_to_square`], except when `allow_upscale` is `false` the output square
/// is capped at the cropped source's native max edge so small source bitmaps are never
/// inflated into larger blurry textures.
fn normalize_to_square_with_upscale(
    icon: RawIcon,
    target_size: u32,
    allow_upscale: bool,
) -> Option<RawIcon> {
    normalize_to_square_scaled(icon, target_size, allow_upscale, true)
}

/// Like [`normalize_to_square_with_upscale`]; with `opaque_shrink` false the
/// 86% optical shrink for near-opaque squares is skipped. A plated tile
/// whose glyph is already inset in its plate must not be shrunk a second
/// time (the WinAuth pin rendered as a small glyph in a square).
fn normalize_to_square_scaled(
    icon: RawIcon,
    target_size: u32,
    allow_upscale: bool,
    opaque_shrink: bool,
) -> Option<RawIcon> {
    if target_size == 0
        || target_size > MAX_DIM
        || !has_visible_pixels(&icon.pixels, icon.width, icon.height)
    {
        return None;
    }
    // Scan the alpha channel even for already-square icons. Transparent padding
    // is not part of the glyph's visual size.
    let mut left = icon.width;
    let mut top = icon.height;
    let mut right = 0;
    let mut bottom = 0;
    let mut visible = 0u64;
    for (index, pixel) in icon.pixels.as_chunks::<4>().0.iter().enumerate() {
        if pixel[3] != 0 {
            visible += 1;
            let x = index as u32 % icon.width;
            let y = index as u32 / icon.width;
            left = left.min(x);
            top = top.min(y);
            right = right.max(x + 1);
            bottom = bottom.max(y + 1);
        }
    }
    let width = right - left;
    let height = bottom - top;
    // Optical-size normalization (general, source-agnostic): near-opaque
    // square art (plated/MSIX tiles from any extraction tier, full-bleed
    // app icons) renders at a much larger visual weight than the
    // transparent glyphs around it, whose cropped bounding boxes are
    // mostly empty corners (circle ~0.79 coverage, pictorial icons less).
    // Shrink only near-full squares (rounded tiles measure ~0.96) into the
    // canvas with transparent padding so every dock icon lands at a
    // comparable optical size. The Recycle Bin (cropped coverage ~0.87)
    // and folder art (~0.73) stay below the threshold and are untouched.
    let coverage = visible as f64 / f64::from(width.max(1) * height.max(1));
    let square_scale = if opaque_shrink {
        opaque_square_scale_percent(coverage)
    } else {
        100
    };
    let out_size = if allow_upscale {
        target_size
    } else {
        target_size.min(width.max(height)).max(1)
    };
    if square_scale == 100
        && width == out_size
        && height == out_size
        && icon.width == width
        && icon.height == height
    {
        return Some(icon);
    }

    let (scaled_w, scaled_h) = if width >= height {
        let h = ((f64::from(height) * f64::from(out_size) / f64::from(width)).round() as u32)
            .clamp(1, out_size);
        (out_size, h)
    } else {
        let w = ((f64::from(width) * f64::from(out_size) / f64::from(height)).round() as u32)
            .clamp(1, out_size);
        (w, out_size)
    };
    let (scaled_w, scaled_h) = (
        (u64::from(scaled_w) * u64::from(square_scale) / 100).max(1) as u32,
        (u64::from(scaled_h) * u64::from(square_scale) / 100).max(1) as u32,
    );

    // Convert straight BGRA to premultiplied RGBA so resampling does not create dark edge halos.
    let mut premul_rgba = Vec::with_capacity(icon.pixels.len());
    for p in icon.pixels.as_chunks::<4>().0 {
        let a = u16::from(p[3]);
        if a == 0 {
            premul_rgba.extend_from_slice(&[0, 0, 0, 0]);
        } else if a == 255 {
            premul_rgba.extend_from_slice(&[p[2], p[1], p[0], 255]);
        } else {
            let r = ((u16::from(p[2]) * a + 127) / 255) as u8;
            let g = ((u16::from(p[1]) * a + 127) / 255) as u8;
            let b = ((u16::from(p[0]) * a + 127) / 255) as u8;
            premul_rgba.extend_from_slice(&[r, g, b, p[3]]);
        }
    }

    let stride = icon.width as usize;
    let resized_raw = resize_lanczos3(
        premul_rgba.get((top as usize * stride + left as usize) * 4..)?,
        stride,
        (width, height),
        (scaled_w, scaled_h),
    )?;

    let target = out_size as usize;
    let mut canvas = vec![0u8; target * target * 4];
    let offset_x = ((out_size - scaled_w) / 2) as usize;
    let offset_y = ((out_size - scaled_h) / 2) as usize;
    let sw = scaled_w as usize;

    for y in 0..scaled_h as usize {
        for x in 0..sw {
            let s_idx = (y * sw + x) * 4;
            let d_idx = ((offset_y + y) * target + (offset_x + x)) * 4;
            let a = u16::from(resized_raw[s_idx + 3]);
            if a == 0 {
                continue;
            }
            if a == 255 {
                canvas[d_idx] = resized_raw[s_idx + 2];
                canvas[d_idx + 1] = resized_raw[s_idx + 1];
                canvas[d_idx + 2] = resized_raw[s_idx];
                canvas[d_idx + 3] = 255;
            } else {
                let r = u16::from(resized_raw[s_idx]).min(a);
                let g = u16::from(resized_raw[s_idx + 1]).min(a);
                let b = u16::from(resized_raw[s_idx + 2]).min(a);
                canvas[d_idx] = ((b * 255 + a / 2) / a).min(255) as u8;
                canvas[d_idx + 1] = ((g * 255 + a / 2) / a).min(255) as u8;
                canvas[d_idx + 2] = ((r * 255 + a / 2) / a).min(255) as u8;
                canvas[d_idx + 3] = a as u8;
            }
        }
    }

    has_visible_pixels(&canvas, out_size, out_size).then(|| RawIcon {
        width: out_size,
        height: out_size,
        pixels: Arc::from(canvas),
    })
}

// ============================================================================================
// Disk cache (`OTICON11`)
// ============================================================================================

fn cache_dir() -> PathBuf {
    opentaskbar_core::paths::rust_cache_dir()
}

fn hash_key(path: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in path.as_bytes() {
        h ^= u64::from(b.to_ascii_lowercase());
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

fn split_icon_location(spec: &str) -> (&str, i32) {
    if let Some((path, idx_str)) = spec.rsplit_once(',')
        && let Ok(idx) = idx_str.trim().parse::<i32>()
    {
        return (path.trim(), idx);
    }
    (spec.trim(), 0)
}

fn modified_nanos(meta: &fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos() as u64)
}

/// Combines source length, nanosecond mtime and icon index into the cache
/// fingerprint. Second-resolution mtime let an in-place update landing in
/// the same second at the same size (installers that preserve mtimes do
/// exactly this) reuse the stale cached icon; nanosecond resolution makes
/// that collision practically impossible.
fn combine_fingerprint(len: u64, modified_nanos: u64, idx: i32) -> u64 {
    len.rotate_left(17) ^ modified_nanos ^ (idx as u64).rotate_left(7)
}

fn is_shell_spec(spec: &str) -> bool {
    let trimmed = spec.trim();
    trimmed
        .get(..6)
        .is_some_and(|p| p.eq_ignore_ascii_case("shell:"))
        || trimmed.starts_with("::{")
}

fn fingerprint(spec: &str) -> Option<u64> {
    if is_shell_spec(spec) {
        return Some(shell_spec_fingerprint(spec));
    }
    let (path, idx) = split_icon_location(spec);
    let meta = fs::metadata(path).ok()?;
    let (len, modified) = if meta.is_dir() {
        // A folder's own mtime changes whenever a child is added or removed (e.g. a
        // download landing in `Downloads`), but its icon only depends on `desktop.ini`.
        // Fingerprint that file instead (0 when absent) so the disk cache survives.
        fs::metadata(Path::new(path).join("desktop.ini"))
            .ok()
            .filter(fs::Metadata::is_file)
            .map_or((0, 0), |ini| (ini.len(), modified_nanos(&ini)))
    } else {
        (meta.len(), modified_nanos(&meta))
    };
    Some(combine_fingerprint(len, modified, idx))
}

fn hash_bytes(mut hash: u64, bytes: &[u8]) -> u64 {
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

/// Identity fingerprint for specs with no file to stat. A packaged AUMID
/// resolves to its registered package entries, whose versioned full name and
/// install root change on every install/update; the manifest mtime also covers
/// in-place updates. Specs with no resolvable package identity keep `0`, the
/// pre-existing last resort of accepting any cached entry.
fn shell_spec_fingerprint(spec: &str) -> u64 {
    let Some(family) = apps_folder_id(spec)
        .and_then(|aumid| aumid.split_once('!'))
        .map(|(family, _)| family)
    else {
        return 0;
    };
    let entries: Vec<(String, PathBuf, u64)> = registered_package_entries(family)
        .into_iter()
        .map(|(full_name, root)| {
            let manifest_mtime = fs::metadata(root.join("AppxManifest.xml"))
                .ok()
                .map_or(0, |meta| modified_nanos(&meta));
            (full_name, root, manifest_mtime)
        })
        .collect();
    package_identity_fingerprint(entries.iter().map(|(full_name, root, manifest_mtime)| {
        (full_name.as_str(), root.as_path(), *manifest_mtime)
    }))
}

/// Folds versioned package identities into one fingerprint; an empty identity
/// set keeps the permissive `0`.
fn package_identity_fingerprint<'a>(
    entries: impl Iterator<Item = (&'a str, &'a Path, u64)>,
) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325;
    let mut any = false;
    for (full_name, root, manifest_mtime) in entries {
        any = true;
        hash = hash_bytes(hash, full_name.as_bytes());
        hash = hash_bytes(hash, root.as_os_str().to_string_lossy().as_bytes());
        hash ^= combine_fingerprint(0, manifest_mtime, 0);
    }
    if any { hash } else { 0 }
}

#[cfg(test)]
fn cache_path(spec: &str) -> PathBuf {
    cache_path_for_size(spec, ICON_PX)
}

fn cache_path_for_size(spec: &str, size: u32) -> PathBuf {
    if size == ICON_PX {
        cache_dir().join(format!("{:016x}.oticon", hash_key(spec)))
    } else {
        cache_dir().join(format!("{:016x}_{size}.oticon", hash_key(spec)))
    }
}

pub fn read_cached_raw(spec: &str) -> Option<RawIcon> {
    read_cached_raw_sized(spec, ICON_PX)
}

/// Reads an icon from the in-memory or persistent disk cache at the requested
/// physical pixel size (`1..=256`).
pub fn read_cached_raw_sized(spec: &str, size: u32) -> Option<RawIcon> {
    if size == 0 || size > MAX_DIM {
        return None;
    }
    if let Some(hit) = lookup_memory_cached_raw(spec, size) {
        return Some(hit);
    }
    let icon = read_cached_sized(spec, size)?;
    insert_memory_cache(spec, size, &icon);
    Some(icon)
}

/// [`read_cached_raw_sized`] for the dock thread. Checking a cached entry stats its source,
/// which can block for seconds on a disconnected share, so those are left to a worker thread.
pub fn read_cached_raw_local(spec: &str, size: u32) -> Option<RawIcon> {
    if is_remote_spec(spec) {
        lookup_memory_cached_raw(spec, size)
    } else {
        read_cached_raw_sized(spec, size)
    }
}

/// True unless the source is on a drive of this computer (or names no drive at all).
pub fn is_remote_spec(spec: &str) -> bool {
    const LOCAL_DRIVES: std::ops::RangeInclusive<u32> = 2..=3; // DRIVE_REMOVABLE, DRIVE_FIXED
    const LOCAL_DISCS: std::ops::RangeInclusive<u32> = 5..=6; // DRIVE_CDROM, DRIVE_RAMDISK
    if is_shell_spec(spec) {
        return false;
    }
    let (path, _) = split_icon_location(spec);
    let path = path.strip_prefix(r"\\?\").unwrap_or(path);
    if path.starts_with(r"\\")
        || path
            .get(..4)
            .is_some_and(|p| p.eq_ignore_ascii_case(r"UNC\"))
    {
        return true;
    }
    let [letter, b':', ..] = path.as_bytes() else {
        return false;
    };
    let root = wide(&format!(r"{}:\", char::from(*letter)));
    // SAFETY: `root` is a NUL-terminated drive root; the call only reads the drive table.
    let kind = unsafe { GetDriveTypeW(root.as_ptr()) };
    !LOCAL_DRIVES.contains(&kind) && !LOCAL_DISCS.contains(&kind)
}

/// Icon of `spec` in memory at any size, best fit for `size` first: something correct to
/// show while the exact size is extracted. Never touches the disk.
pub fn cached_at_any_size(spec: &str, size: u32) -> Option<RawIcon> {
    let wanted = spec.trim().to_ascii_lowercase();
    let guard = memory_cache()
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard
        .entries
        .iter()
        .filter(|(key, _)| key.spec_lower == wanted)
        .min_by_key(|(key, _)| (key.size < size, key.size.abs_diff(size)))
        .map(|(_, entry)| entry.icon.clone())
}

/// Checksum of a cached payload. A power loss can keep the length of a freshly written file
/// but lose part of its content; every step is reversible, so no single changed pixel cancels
/// out.
fn pixel_checksum(pixels: &[u8]) -> u64 {
    pixels
        .as_chunks::<4>()
        .0
        .iter()
        .fold(0xcbf2_9ce4_8422_2325, |hash: u64, pixel| {
            (hash ^ u64::from(u32::from_le_bytes(*pixel))).wrapping_mul(0x0100_0000_01b3)
        })
}

fn decode_cache_bytes(
    bytes: Vec<u8>,
    expected_fp: u64,
    expected_size: Option<u32>,
) -> Option<RawIcon> {
    if bytes.len() < CACHE_HEADER_LEN || &bytes[..8] != CACHE_MAGIC {
        return None;
    }
    let width = u32::from_le_bytes(bytes[8..12].try_into().ok()?);
    let height = u32::from_le_bytes(bytes[12..16].try_into().ok()?);
    let fp = u64::from_le_bytes(bytes[16..24].try_into().ok()?);
    let checksum = u64::from_le_bytes(bytes[24..32].try_into().ok()?);
    if fp != expected_fp || width == 0 || height == 0 || width > MAX_DIM || height > MAX_DIM {
        return None;
    }
    if let Some(size) = expected_size
        && (width != size || height != size)
    {
        return None;
    }
    let pixels = bytes[CACHE_HEADER_LEN..].to_vec();
    if !has_visible_pixels(&pixels, width, height) || pixel_checksum(&pixels) != checksum {
        return None;
    }
    Some(RawIcon {
        width,
        height,
        pixels: Arc::from(pixels),
    })
}

fn encode_cache_bytes(icon: &RawIcon, fp: u64) -> Option<Vec<u8>> {
    if !has_visible_pixels(&icon.pixels, icon.width, icon.height) {
        return None;
    }
    let mut out = Vec::with_capacity(CACHE_HEADER_LEN + icon.pixels.len());
    out.extend_from_slice(CACHE_MAGIC);
    out.extend_from_slice(&icon.width.to_le_bytes());
    out.extend_from_slice(&icon.height.to_le_bytes());
    out.extend_from_slice(&fp.to_le_bytes());
    out.extend_from_slice(&pixel_checksum(&icon.pixels).to_le_bytes());
    out.extend_from_slice(&icon.pixels);
    Some(out)
}

fn read_cached_sized(spec: &str, size: u32) -> Option<RawIcon> {
    if size == 0 || size > MAX_DIM {
        return None;
    }
    // Open the cache file first: on a miss this avoids stat-ing the source executable
    // (the UI thread and the worker both probe the same cache during startup).
    let file = fs::File::open(cache_path_for_size(spec, size)).ok()?;
    let expected_bytes = CACHE_HEADER_LEN as u64 + u64::from(size) * u64::from(size) * 4;
    let mut bytes = Vec::new();
    // Read at most one byte past the exact size so corrupt or growing files are
    // rejected without allocating more than the requested icon payload.
    use std::io::Read as _;
    file.take(expected_bytes + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 != expected_bytes {
        return None;
    }
    let expected_fp = fingerprint(spec)?;
    decode_cache_bytes(bytes, expected_fp, Some(size))
}

/// Per-destination write locks for [`write_cached_sized`].
///
/// Concurrent resolvers (UI thread and background batches) can write the same
/// entry: they share one `<hash>.tmp` path, and an interleaved
/// truncate/write/rename would leave a torn or mixed OTICON07 payload in the
/// persistent cache. Locks are keyed by destination path, so writers of
/// different icons run in parallel while writers of one icon stay serialized
/// and ordered. Weak values let the registry shrink back to empty once the
/// last writer of a key finishes.
static WRITE_LOCKS: OnceLock<Mutex<HashMap<PathBuf, Weak<Mutex<()>>>>> = OnceLock::new();

fn write_lock_for(dst: &Path) -> Arc<Mutex<()>> {
    let locks = WRITE_LOCKS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut locks = locks
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(lock) = locks.get(dst).and_then(Weak::upgrade) {
        return lock;
    }
    // Reclaim slots whose writers are gone before adding a new key, keeping the
    // registry bounded by the writers actually in flight.
    locks.retain(|_, lock| lock.strong_count() > 0);
    let lock = Arc::new(Mutex::new(()));
    locks.insert(dst.to_path_buf(), Arc::downgrade(&lock));
    lock
}

/// Stores `icon` for the source state `fp`, which must have been read before the extraction:
/// an app updated meanwhile then misses the entry instead of keeping its old icon for good.
fn write_cached_sized(spec: &str, size: u32, fp: u64, icon: &RawIcon) {
    let Some(out) = encode_cache_bytes(icon, fp) else {
        return;
    };
    let dir = cache_dir();
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    let dst = cache_path_for_size(spec, size);
    let tmp = dst.with_extension("tmp");
    let write_lock = write_lock_for(&dst);
    let _guard = write_lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if fs::write(&tmp, &out).is_ok() {
        let _ = fs::rename(&tmp, &dst);
    }
    drop(_guard);
    maybe_prune_disk_cache();
}

/// One `.oticon` entry as seen by the pruner: path, byte size, mtime.
struct DiskCacheEntry {
    path: PathBuf,
    len: u64,
    modified: SystemTime,
}

/// Selects which cache entries to delete: everything older than `max_age`,
/// then the oldest remaining entries until both the file-count and the
/// total-bytes caps hold. Pure (no I/O) so the bounds are unit-testable
/// without fabricating file mtimes.
fn select_prune_victims(
    entries: &[DiskCacheEntry],
    max_files: usize,
    max_bytes: u64,
    max_age: Duration,
    now: SystemTime,
) -> Vec<PathBuf> {
    let cutoff = now.checked_sub(max_age);
    let mut victims: Vec<&DiskCacheEntry> = entries
        .iter()
        .filter(|entry| cutoff.is_some_and(|cutoff| entry.modified < cutoff))
        .collect();
    let mut remaining: Vec<&DiskCacheEntry> = entries
        .iter()
        .filter(|entry| cutoff.is_none_or(|cutoff| entry.modified >= cutoff))
        .collect();
    // Oldest first (path tie-break keeps the choice deterministic).
    remaining.sort_by(|a, b| {
        a.modified
            .cmp(&b.modified)
            .then_with(|| a.path.cmp(&b.path))
    });
    let mut total_bytes: u64 = remaining.iter().map(|entry| entry.len).sum();
    let mut evict = 0usize;
    while evict < remaining.len()
        && (remaining.len() - evict > max_files || total_bytes > max_bytes)
    {
        total_bytes = total_bytes.saturating_sub(remaining[evict].len);
        evict += 1;
    }
    victims.extend(remaining.into_iter().take(evict));
    victims
        .into_iter()
        .map(|entry| entry.path.clone())
        .collect()
}

/// Deletes the `.oticon` entries [`select_prune_victims`] picks in `dir`.
/// Best-effort: an unreadable directory or a vanished entry skips silently.
/// Returns how many entries were removed.
fn prune_disk_cache_dir(
    dir: &Path,
    max_files: usize,
    max_bytes: u64,
    max_age: Duration,
    now: SystemTime,
) -> usize {
    let Ok(read_dir) = fs::read_dir(dir) else {
        return 0;
    };
    let mut entries = Vec::new();
    for entry in read_dir.flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|ext| ext != "oticon") {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        entries.push(DiskCacheEntry {
            path,
            len: meta.len(),
            modified: meta.modified().unwrap_or(UNIX_EPOCH),
        });
    }
    let victims = select_prune_victims(&entries, max_files, max_bytes, max_age, now);
    let mut removed = 0;
    for victim in victims {
        if fs::remove_file(&victim).is_ok() {
            removed += 1;
        }
    }
    removed
}

static LAST_DISK_PRUNE: OnceLock<Mutex<Option<std::time::Instant>>> = OnceLock::new();
/// At most one background prune runs at a time; the interval stamp alone would
/// allow overlapping scans if a prune outlives it.
static PRUNE_RUNNING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Runs the disk-cache prune at most once per [`DISK_CACHE_PRUNE_INTERVAL`]
/// per process, from the cache-write path (after the write lock is released,
/// so a concurrent writer's temp file is never a victim).
///
/// The scan is best-effort maintenance, so it runs on its own small-stack
/// thread: the first icon write of a process otherwise scanned the whole cache
/// directory on the UI thread.
fn maybe_prune_disk_cache() {
    let last = LAST_DISK_PRUNE.get_or_init(|| Mutex::new(None));
    {
        let Ok(mut guard) = last.lock() else {
            return;
        };
        if let Some(previous) = *guard
            && previous.elapsed() < DISK_CACHE_PRUNE_INTERVAL
        {
            return;
        }
        *guard = Some(std::time::Instant::now());
    }
    if PRUNE_RUNNING.swap(true, std::sync::atomic::Ordering::AcqRel) {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("otb-icon-prune".to_owned())
        .stack_size(256 * 1024)
        .spawn(|| {
            /// Clears the running flag even if the scan panics, so a failed
            /// prune never disables pruning for the rest of the process.
            struct PruneGuard;
            impl Drop for PruneGuard {
                fn drop(&mut self) {
                    PRUNE_RUNNING.store(false, std::sync::atomic::Ordering::Release);
                }
            }
            let _running = PruneGuard;
            let _ = prune_disk_cache_dir(
                &cache_dir(),
                DISK_CACHE_MAX_FILES,
                DISK_CACHE_MAX_BYTES,
                DISK_CACHE_MAX_AGE,
                SystemTime::now(),
            );
        });
    if spawned.is_err() {
        // Best-effort: a process that cannot spawn threads retries at the
        // next interval instead of blocking the caller.
        PRUNE_RUNNING.store(false, std::sync::atomic::Ordering::Release);
    }
}

// ============================================================================================
// GDI HBITMAP / DIBSECTION / HICON extraction
// ============================================================================================

struct OwnedDc(HDC);

impl Drop for OwnedDc {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: owns the DC created by `CreateCompatibleDC`.
            unsafe {
                DeleteDC(self.0);
            }
        }
    }
}

struct OwnedIconBitmaps {
    color: SYS_HBITMAP,
    mask: SYS_HBITMAP,
}

impl Drop for OwnedIconBitmaps {
    fn drop(&mut self) {
        // SAFETY: both bitmaps were allocated by `GetIconInfo` for the caller.
        unsafe {
            if !self.color.is_null() {
                SysDeleteObject(self.color);
            }
            if !self.mask.is_null() {
                SysDeleteObject(self.mask);
            }
        }
    }
}

/// Converts a GDI `HBITMAP` (DIBSECTION or DDB, 32bpp or lower bit depth, top-down or bottom-up)
/// into top-down straight BGRA32. Does not delete `bitmap`.
///
/// Always uses `GetDIBits` with a negative `biHeight` rather than reading `DIBSECTION::dsBm.bmBits`
/// directly, because Windows `GetObjectW(hbm, sizeof(DIBSECTION), &dib)` normalizes
/// `dsBmih.biHeight` to a positive value even for top-down DIB sections (which would otherwise
/// invert top-down Shell/UWP icons).
fn hbitmap_to_bgra(bitmap: SYS_HBITMAP, premultiplied: bool) -> Option<RawIcon> {
    if bitmap.is_null() {
        return None;
    }
    // SAFETY: reads GDI bitmap metadata/pixels without mutating or deleting `bitmap`.
    unsafe {
        let mut bmp: SYS_BITMAP = std::mem::zeroed();
        if SysGetObjectW(
            bitmap,
            size_of::<SYS_BITMAP>() as i32,
            (&mut bmp as *mut SYS_BITMAP).cast(),
        ) == 0
        {
            return None;
        }
        let width = bmp.bmWidth.max(0) as u32;
        let height = bmp.bmHeight.unsigned_abs();
        if width == 0 || height == 0 || width > MAX_DIM || height > MAX_DIM {
            return None;
        }
        let total_bytes = (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(4)?;
        let mut pixels = vec![0u8; total_bytes];
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..std::mem::zeroed()
            },
            bmiColors: [std::mem::zeroed()],
        };
        let dc = OwnedDc(CreateCompatibleDC(std::ptr::null_mut()));
        if dc.0.is_null() {
            return None;
        }
        let rows = GetDIBits(
            dc.0,
            bitmap,
            0,
            height,
            pixels.as_mut_ptr().cast(),
            &mut info,
            DIB_RGB_COLORS,
        );
        if rows != height as i32 {
            return None;
        }
        let source_has_alpha = bmp.bmBitsPixel >= 32;

        if !source_has_alpha {
            for p in pixels.as_chunks_mut::<4>().0 {
                p[3] = 255;
            }
        } else if premultiplied {
            premultiplied_to_straight(&mut pixels);
        } else {
            for p in pixels.as_chunks_mut::<4>().0 {
                if p[3] == 0 {
                    p[0] = 0;
                    p[1] = 0;
                    p[2] = 0;
                }
            }
        }

        has_visible_pixels(&pixels, width, height).then(|| RawIcon {
            width,
            height,
            pixels: Arc::from(pixels),
        })
    }
}

/// Extracts an `HICON` to top-down straight BGRA32, supporting 32bpp alpha icons,
/// legacy color+AND-mask icons, and monochrome mask-only icons (`hbmColor == null`).
pub(crate) fn hicon_to_bgra(hicon: HICON) -> Option<RawIcon> {
    decode_hicon(hicon, false)
}

/// A notification icon may intentionally submit a fully transparent frame.
pub fn tray_hicon_to_bgra(hicon: HICON) -> Option<RawIcon> {
    decode_hicon(hicon, true)
}

fn decode_hicon(hicon: HICON, allow_transparent: bool) -> Option<RawIcon> {
    if hicon.is_null() {
        return None;
    }
    // SAFETY: reads icon color/mask bitmaps via `GetIconInfo` and frees both on scope exit.
    unsafe {
        let mut ii: ICONINFO = std::mem::zeroed();
        if GetIconInfo(hicon, &mut ii) == 0 {
            return None;
        }
        let bitmaps = OwnedIconBitmaps {
            color: ii.hbmColor,
            mask: ii.hbmMask,
        };
        let dc = OwnedDc(CreateCompatibleDC(std::ptr::null_mut()));
        if dc.0.is_null() {
            return None;
        }

        if !bitmaps.color.is_null() {
            let mut bmp: SYS_BITMAP = std::mem::zeroed();
            if SysGetObjectW(
                bitmaps.color,
                size_of::<SYS_BITMAP>() as i32,
                (&mut bmp as *mut SYS_BITMAP).cast(),
            ) == 0
            {
                return None;
            }
            let width = bmp.bmWidth.max(0) as u32;
            let height = bmp.bmHeight.unsigned_abs();
            if width == 0 || height == 0 || width > MAX_DIM || height > MAX_DIM {
                return None;
            }
            let total_bytes = (width as usize)
                .checked_mul(height as usize)?
                .checked_mul(4)?;
            let mut pixels = vec![0u8; total_bytes];
            let mut info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width as i32,
                    biHeight: -(height as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..std::mem::zeroed()
                },
                bmiColors: [std::mem::zeroed()],
            };
            let rows = GetDIBits(
                dc.0,
                bitmaps.color,
                0,
                height,
                pixels.as_mut_ptr().cast(),
                &mut info,
                DIB_RGB_COLORS,
            );
            if rows != height as i32 {
                return None;
            }

            let has_alpha = pixels.as_chunks::<4>().0.iter().any(|p| p[3] != 0);
            if !has_alpha {
                if !bitmaps.mask.is_null() {
                    let mut mask = vec![0u8; total_bytes];
                    let mut mask_info = BITMAPINFO {
                        bmiHeader: BITMAPINFOHEADER {
                            biSize: size_of::<BITMAPINFOHEADER>() as u32,
                            biWidth: width as i32,
                            biHeight: -(height as i32),
                            biPlanes: 1,
                            biBitCount: 32,
                            biCompression: BI_RGB,
                            ..std::mem::zeroed()
                        },
                        bmiColors: [std::mem::zeroed()],
                    };
                    let mrows = GetDIBits(
                        dc.0,
                        bitmaps.mask,
                        0,
                        height,
                        mask.as_mut_ptr().cast(),
                        &mut mask_info,
                        DIB_RGB_COLORS,
                    );
                    if mrows != height as i32 {
                        return None;
                    }
                    for (p, m) in pixels
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .zip(mask.as_chunks::<4>().0)
                    {
                        // Mask white (non-zero) = transparent, black (0) = opaque.
                        if m[0] != 0 || m[1] != 0 || m[2] != 0 {
                            p[0] = 0;
                            p[1] = 0;
                            p[2] = 0;
                            p[3] = 0;
                        } else {
                            p[3] = 255;
                        }
                    }
                } else if bmp.bmBitsPixel < 32 {
                    for p in pixels.as_chunks_mut::<4>().0 {
                        p[3] = 255;
                    }
                }
            } else {
                // Zero RGB on fully transparent pixels to prevent dark filter halos.
                for p in pixels.as_chunks_mut::<4>().0 {
                    if p[3] == 0 {
                        p[0] = 0;
                        p[1] = 0;
                        p[2] = 0;
                    }
                }
            }

            return (allow_transparent || has_visible_pixels(&pixels, width, height)).then(|| {
                RawIcon {
                    width,
                    height,
                    pixels: Arc::from(pixels),
                }
            });
        }

        // Monochrome mask-only icon: `hbmMask` is double-height (upper = AND mask, lower = XOR mask).
        if bitmaps.mask.is_null() {
            return None;
        }
        let mut bmp: SYS_BITMAP = std::mem::zeroed();
        if SysGetObjectW(
            bitmaps.mask,
            size_of::<SYS_BITMAP>() as i32,
            (&mut bmp as *mut SYS_BITMAP).cast(),
        ) == 0
        {
            return None;
        }
        let width = bmp.bmWidth.max(0) as u32;
        let total_height = bmp.bmHeight.unsigned_abs();
        if width == 0
            || total_height < 2
            || !total_height.is_multiple_of(2)
            || width > MAX_DIM
            || total_height / 2 > MAX_DIM
        {
            return None;
        }
        let height = total_height / 2;
        let total_bytes = (width as usize)
            .checked_mul(total_height as usize)?
            .checked_mul(4)?;
        let half_bytes = total_bytes / 2;
        let mut mask_buf = vec![0u8; total_bytes];
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(total_height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..std::mem::zeroed()
            },
            bmiColors: [std::mem::zeroed()],
        };
        let rows = GetDIBits(
            dc.0,
            bitmaps.mask,
            0,
            total_height,
            mask_buf.as_mut_ptr().cast(),
            &mut info,
            DIB_RGB_COLORS,
        );
        if rows != total_height as i32 {
            return None;
        }

        let (and_half, xor_half) = mask_buf.split_at(half_bytes);
        let mut pixels = vec![0u8; half_bytes];
        for ((dst, and_px), xor_px) in pixels
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(and_half.as_chunks::<4>().0)
            .zip(xor_half.as_chunks::<4>().0)
        {
            let and_one = and_px[0] != 0;
            let xor_one = xor_px[0] != 0;
            match (and_one, xor_one) {
                (true, false) => *dst = [0, 0, 0, 0],
                (false, false) => *dst = [0, 0, 0, 255],
                (false, true) | (true, true) => *dst = [255, 255, 255, 255],
            }
        }

        (allow_transparent || has_visible_pixels(&pixels, width, height)).then(|| RawIcon {
            width,
            height,
            pixels: Arc::from(pixels),
        })
    }
}

fn from_shell_hbitmap(bitmap: HBITMAP, size: u32) -> Option<RawIcon> {
    let raw = hbitmap_to_bgra(bitmap.0, true);
    // SAFETY: `bitmap` is owned by the caller from `IShellItemImageFactory::GetImage`.
    unsafe {
        let _ = DeleteObject(HGDIOBJ(bitmap.0));
    }
    raw.and_then(|icon| normalize_to_square(icon, size))
}

// ============================================================================================
// Built-in icon helpers & multi-tier extraction pipeline
// ============================================================================================

fn system_dll_spec(dll: &str, res_id: i32) -> String {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_owned());
    format!(r"{root}\System32\{dll},{res_id}")
}

fn imageres_spec(res_id: i32) -> String {
    system_dll_spec("imageres.dll", res_id)
}

fn extract_stock_icon(siid: i32, target_size: u32, allow_upscale: bool) -> Option<RawIcon> {
    // SAFETY: `SHSTOCKICONINFO` is zero-initialized with `cbSize` set to its exact size,
    // and the returned `hIcon` (when non-null) is owned by us and freed via `DestroyIcon`.
    let hicon = unsafe {
        let mut info: SHSTOCKICONINFO = std::mem::zeroed();
        info.cbSize = size_of::<SHSTOCKICONINFO>() as u32;
        if SHGetStockIconInfo(siid, SHGSI_ICON | SHGSI_LARGEICON, &mut info) != 0
            || info.hIcon.is_null()
        {
            return None;
        }
        info.hIcon
    };
    let raw = hicon_to_bgra(hicon);
    // SAFETY: `hicon` was returned by `SHGetStockIconInfo` with `SHGSI_ICON`.
    unsafe {
        let _ = DestroyIcon(hicon);
    }
    raw.and_then(|icon| normalize_to_square_with_upscale(icon, target_size, allow_upscale))
}

/// Resamples an icon down to `target_size` using premultiplied Lanczos3
/// without ever upscaling smaller bitmaps. Keeps DirectComposition's
/// mipmap-free linear transform within its alias-free 0.5x..1.0x range.
pub fn downscale_icon_for_surface(icon: RawIcon, target_size: u32) -> RawIcon {
    let target = target_size.clamp(1, MAX_DIM);
    if icon.width <= target && icon.height <= target {
        return icon;
    }
    normalize_to_square_with_upscale(icon.clone(), target, false).unwrap_or(icon)
}

/// Extracts the native Windows Shell Recycle Bin icon (Empty or Full) at its native
/// resolution up to [`RECYCLE_BIN_ICON_PX`] without upscaling smaller bitmaps,
/// reusing the bounded in-memory icon cache across theme rebuilds.
///
/// Extraction order:
/// 1. `imageres.dll,-55` (Empty) / `-54` (Full)
/// 2. `shell32.dll,-32` (Empty) / `-33` (Full)
/// 3. `SHGetStockIconInfo` (`SIID_RECYCLER` / `SIID_RECYCLERFULL`)
pub fn extract_recycle_bin_icon(full: bool) -> Option<RawIcon> {
    let imageres_id = if full { -54 } else { -55 };
    let spec = imageres_spec(imageres_id);
    let key = MemoryCacheKey {
        spec_lower: spec.to_ascii_lowercase(),
        size: RECYCLE_BIN_ICON_PX,
    };
    if let Ok(cache) = memory_cache().read()
        && let Some(entry) = cache.entries.get(&key)
    {
        entry.last_used.store(
            MEMORY_CACHE_TICK.fetch_add(1, Ordering::Relaxed),
            Ordering::Relaxed,
        );
        return Some(entry.icon.clone());
    }
    let shell32_spec = system_dll_spec("shell32.dll", if full { -33 } else { -32 });
    let stock_id = if full {
        SIID_RECYCLERFULL
    } else {
        SIID_RECYCLER
    };
    let extracted = extract_private_icon_with_upscale(&spec, RECYCLE_BIN_ICON_PX, false)
        .or_else(|| extract_private_icon_with_upscale(&shell32_spec, RECYCLE_BIN_ICON_PX, false))
        .or_else(|| extract_stock_icon(stock_id, RECYCLE_BIN_ICON_PX, false))?;
    if let Ok(mut cache) = memory_cache().write() {
        let tick = MEMORY_CACHE_TICK.fetch_add(1, Ordering::Relaxed);
        cache.insert(
            key,
            &extracted,
            tick,
            MEMORY_CACHE_CAPACITY,
            MEMORY_CACHE_MAX_BYTES,
        );
    }
    Some(extracted)
}

/// Extracts the native Windows folder icon (`imageres.dll,-3`) as an [`ICON_PX`]-square
/// BGRA32 image. Synchronous and cheap (no Shell/COM), so folder stacks can show it on
/// the first frame while their real, possibly customised, icon resolves in the worker.
pub fn extract_default_folder_icon() -> Option<RawIcon> {
    let spec = imageres_spec(-3);
    let key = MemoryCacheKey {
        spec_lower: spec.to_ascii_lowercase(),
        size: ICON_PX,
    };
    if let Ok(cache) = memory_cache().read()
        && let Some(entry) = cache.entries.get(&key)
    {
        entry.last_used.store(
            MEMORY_CACHE_TICK.fetch_add(1, Ordering::Relaxed),
            Ordering::Relaxed,
        );
        return Some(entry.icon.clone());
    }
    #[cfg(test)]
    FOLDER_ICON_EXTRACTIONS.fetch_add(1, Ordering::Relaxed);
    let extracted = extract_private_icon(&spec, ICON_PX)
        .filter(|raw| raw.width == ICON_PX && raw.height == ICON_PX)?;
    if let Ok(mut cache) = memory_cache().write() {
        let tick = MEMORY_CACHE_TICK.fetch_add(1, Ordering::Relaxed);
        cache.insert(
            key,
            &extracted,
            tick,
            MEMORY_CACHE_CAPACITY,
            MEMORY_CACHE_MAX_BYTES,
        );
    }
    Some(extracted)
}

/// Counts real folder-icon extractions in tests (cache hits do not count).
#[cfg(test)]
pub(crate) static FOLDER_ICON_EXTRACTIONS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

/// Nonblocking lookup for the mixer paint path. Only workers should extract artwork.
#[must_use]
pub fn cached_process_icon(exe_path: &str) -> Option<RawIcon> {
    let cache = PROCESS_ICON_CACHE.try_lock().ok()?;
    cache.get(&exe_path.trim().to_ascii_lowercase())?.icon()
}

/// Extracts and caches a 32x32 straight-BGRA executable icon for flyout rows
/// (System Stats top processes and Audio per-app mixer). Bounded to 96 entries / 384 KiB.
pub fn extract_process_icon_cached(exe_path: &str) -> Option<RawIcon> {
    let trimmed = exe_path.trim();
    if trimmed.is_empty() {
        return None;
    }
    let key = trimmed.to_ascii_lowercase();
    if let Ok(cache) = PROCESS_ICON_CACHE.lock()
        && let Some(slot) = cache.get(&key)
        && !slot.retry_due(Instant::now())
    {
        return slot.icon();
    }
    let icon = extract_private_icon(trimmed, 32).or_else(|| extract_shell_icon_path(trimmed, 32));
    let slot = icon.clone().map_or_else(
        || ProcessIconSlot::Missing(Instant::now()),
        ProcessIconSlot::Found,
    );
    if let Ok(mut cache) = PROCESS_ICON_CACHE.lock() {
        cache.insert(key, slot);
    }
    icon
}

/// Drops the flyout row icon cache and its BGRA payloads.
///
/// Called when no widget that renders per-process rows (System Stats top processes, Audio
/// per-app mixer) is enabled, so the rows' artwork is not pinned while nobody can see it.
pub fn release_process_icon_cache() {
    if let Ok(mut cache) = PROCESS_ICON_CACHE.lock() {
        cache.release();
    }
}

fn is_private_extract_extension(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".exe")
        || lower.ends_with(".ico")
        || lower.ends_with(".dll")
        || lower.ends_with(".icl")
        || lower.ends_with(".cpl")
        || lower.ends_with(".ocx")
        || lower.ends_with(".scr")
        || lower.ends_with(".mun")
}

fn is_image_icon_extension(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".png")
        || lower.ends_with(".bmp")
        || lower.ends_with(".jpg")
        || lower.ends_with(".jpeg")
}

/// Extracts directly from `.exe` / `.ico` / `.dll` (and other Win32 icon resource containers)
/// via `PrivateExtractIconsW` (mirrors `GetExecutableIcon`).
fn extract_private_icon(spec: &str, size: u32) -> Option<RawIcon> {
    extract_private_icon_with_upscale(spec, size, true)
}

fn extract_private_icon_with_upscale(
    spec: &str,
    size: u32,
    allow_upscale: bool,
) -> Option<RawIcon> {
    let (path, index) = split_icon_location(spec);
    extract_private_icon_by_path_index(path, index, size, allow_upscale)
}

/// Parses frame edge lengths from an `.ico` header (`ICONDIR` + `ICONDIRENTRY` table).
/// Width/height byte `0` encodes 256 px per the ICO specification.
fn parse_ico_frame_edges(bytes: &[u8]) -> Vec<u32> {
    parse_icon_dir_edges(bytes, 16)
}

/// Parses frame edge lengths from a PE `RT_GROUP_ICON` resource (`GRPICONDIR` + `GRPICONDIRENTRY`).
fn parse_group_icon_frame_edges(bytes: &[u8]) -> Vec<u32> {
    parse_icon_dir_edges(bytes, 14)
}

fn parse_icon_dir_edges(bytes: &[u8], entry_stride: usize) -> Vec<u32> {
    if bytes.len() < 6 {
        return Vec::new();
    }
    let reserved = u16::from_le_bytes([bytes[0], bytes[1]]);
    let kind = u16::from_le_bytes([bytes[2], bytes[3]]);
    let count = usize::from(u16::from_le_bytes([bytes[4], bytes[5]]));
    if reserved != 0 || kind != 1 || count == 0 {
        return Vec::new();
    }
    let max_entries = ((bytes.len() - 6) / entry_stride).min(count).min(64);
    let mut edges = Vec::with_capacity(max_entries);
    for idx in 0..max_entries {
        let base = 6 + idx * entry_stride;
        let w = if bytes[base] == 0 {
            256
        } else {
            u32::from(bytes[base])
        };
        let h = if bytes[base + 1] == 0 {
            256
        } else {
            u32::from(bytes[base + 1])
        };
        let edge = w.max(h);
        if edge > 0 && edge <= MAX_DIM {
            edges.push(edge);
        }
    }
    edges
}

/// Picks which native frame edge to request from `PrivateExtractIconsW` so we
/// avoid GDI StretchBlt upscaling or low-quality GDI downscaling.
///
/// - For small icons (`<= 32 px`), preserves hand-hinted small frames by
///   choosing the smallest frame `>= target_size` (or largest available).
/// - For dock/large icons (`> 32 px`), prefers the largest native frame up to
///   [`MAX_DIM`] so [`normalize_to_square_with_upscale`] performs a single
///   high-quality premultiplied Lanczos3 downscale.
fn select_best_icon_frame_edge(frames: &[u32], target_size: u32) -> Option<u32> {
    let mut valid = frames
        .iter()
        .copied()
        .filter(|&edge| edge > 0 && edge <= MAX_DIM);
    let first = valid.next()?;
    if target_size <= 32 {
        let mut best_ge: Option<u32> = None;
        let mut largest = first;
        for edge in std::iter::once(first).chain(valid) {
            if edge >= target_size {
                best_ge = Some(best_ge.map_or(edge, |cur| cur.min(edge)));
            }
            largest = largest.max(edge);
        }
        Some(best_ge.unwrap_or(largest))
    } else {
        Some(valid.fold(first, u32::max))
    }
}

/// Reads the `RT_GROUP_ICON` directory of an `.exe`/`.dll` or `.ico` header
/// and returns every native frame edge it declares.
fn native_frame_edges(path: &str, index: i32) -> Vec<u32> {
    if path.to_ascii_lowercase().ends_with(".ico") {
        let Ok(mut file) = fs::File::open(path) else {
            return Vec::new();
        };
        let mut header = [0u8; 6 + 64 * 16];
        let mut filled = 0usize;
        while filled < header.len() {
            match file.read(&mut header[filled..]) {
                Ok(0) => break,
                Ok(n) => filled += n,
                Err(_) => break,
            }
        }
        return parse_ico_frame_edges(&header[..filled]);
    }

    let wide_path = wide(path);
    // SAFETY: loading read-only as an image/data resource executes no code in the target binary.
    unsafe {
        let module = LoadLibraryExW(
            wide_path.as_ptr(),
            std::ptr::null_mut(),
            LOAD_LIBRARY_AS_DATAFILE | LOAD_LIBRARY_AS_IMAGE_RESOURCE,
        );
        if module.is_null() {
            return Vec::new();
        }
        let hrsrc = if index < 0 {
            index.checked_neg().map_or(std::ptr::null_mut(), |res_id| {
                FindResourceW(module, res_id as usize as *const u16, RT_GROUP_ICON)
            })
        } else {
            struct EnumCtx {
                target_index: i32,
                seen: i32,
                found: HRSRC,
            }
            unsafe extern "system" fn on_name(
                module: HMODULE,
                res_type: *const u16,
                res_name: *const u16,
                lparam: isize,
            ) -> i32 {
                // SAFETY: `lparam` points to `EnumCtx` for the duration of `EnumResourceNamesW`.
                let ctx = unsafe { &mut *(lparam as *mut EnumCtx) };
                if ctx.seen == ctx.target_index {
                    // SAFETY: `res_name` and `res_type` are valid for the callback duration.
                    ctx.found = unsafe { FindResourceW(module, res_name, res_type) };
                    return 0;
                }
                ctx.seen += 1;
                1
            }
            let mut ctx = EnumCtx {
                target_index: index,
                seen: 0,
                found: std::ptr::null_mut(),
            };
            let _ = EnumResourceNamesW(
                module,
                RT_GROUP_ICON,
                Some(on_name),
                (&raw mut ctx) as isize,
            );
            ctx.found
        };

        let result = if hrsrc.is_null() {
            Vec::new()
        } else {
            let size_bytes = SizeofResource(module, hrsrc) as usize;
            let loaded = LoadResource(module, hrsrc);
            let ptr = if loaded.is_null() {
                std::ptr::null()
            } else {
                LockResource(loaded).cast::<u8>()
            };
            if ptr.is_null() || size_bytes < 6 {
                Vec::new()
            } else {
                let slice = std::slice::from_raw_parts(ptr, size_bytes);
                parse_group_icon_frame_edges(slice)
            }
        };
        FreeLibrary(module);
        result
    }
}

/// Extracts an icon from an explicit `(path, index)` pair without comma-splitting `path`,
/// supporting both 0-based positive indices and negative Win32 resource IDs.
fn extract_private_icon_by_path_index(
    path: &str,
    index: i32,
    size: u32,
    allow_upscale: bool,
) -> Option<RawIcon> {
    let path = path.trim();
    if path.is_empty() || !is_private_extract_extension(path) {
        return None;
    }
    let edges = native_frame_edges(path, index);
    let preferred_px = select_best_icon_frame_edge(&edges, size).unwrap_or(size);
    let raw = private_icon_frame(path, index, preferred_px).or_else(|| {
        (preferred_px != size)
            .then(|| private_icon_frame(path, index, size))
            .flatten()
    })?;
    if !is_plated_square_tile(&raw) {
        return normalize_to_square_with_upscale(raw, size, allow_upscale);
    }
    // The largest frame is plated tile art (glyph inset in a solid square)
    // while smaller frames often carry the plain glyph the window shows
    // (WinAuth). Prefer the largest non-plated native frame that is still
    // >= 16px so tiny frames are never accepted as non-plated and upscaled
    // blurry; only when every eligible frame is plated keep the plate,
    // without the extra 86% shrink.
    let mut smaller: Vec<u32> = edges
        .into_iter()
        .filter(|&edge| (16..preferred_px).contains(&edge))
        .collect();
    smaller.sort_unstable_by(|a, b| b.cmp(a));
    smaller.dedup();
    for edge in smaller {
        if let Some(frame) = private_icon_frame(path, index, edge)
            && !is_plated_square_tile(&frame)
        {
            return normalize_to_square_with_upscale(frame, size, allow_upscale);
        }
    }
    normalize_to_square_scaled(raw, size, allow_upscale, false)
}

/// One frame of an icon resource exactly as the system loads it at `px`.
fn private_icon_frame(path: &str, index: i32, px: u32) -> Option<RawIcon> {
    let wide_path = wide(path);
    let mut hicon: HICON = std::ptr::null_mut();
    let mut icon_id: u32 = 0;
    // SAFETY: PrivateExtractIconsW writes one owned HICON destroyed below.
    unsafe {
        let count = PrivateExtractIconsW(
            wide_path.as_ptr(),
            index,
            px as i32,
            px as i32,
            &mut hicon,
            &mut icon_id,
            1,
            0,
        );
        if count == 0 || count == u32::MAX || hicon.is_null() {
            return None;
        }
        let icon = hicon_to_bgra(hicon);
        DestroyIcon(hicon);
        icon
    }
}

/// Artwork for an icon a window shows. Windows mostly carry a 32 px frame, which blurs when
/// enlarged. If it is pixel for pixel the frame its program file holds at that size, the
/// file's largest frame is used; a profile badge or a picture of its own stays as it is.
fn window_artwork(shown: RawIcon, exe: Option<&str>, size: u32) -> Option<RawIcon> {
    let own_frame = |exe: &str| {
        private_icon_frame(exe, 0, shown.width).is_some_and(|frame| {
            frame.width == shown.width
                && frame.height == shown.height
                && frame.pixels == shown.pixels
        })
    };
    exe.filter(|exe| shown.width < size && is_private_extract_extension(exe) && own_frame(exe))
        .and_then(|exe| extract_private_icon(exe, size))
        .or_else(|| normalize_to_square_with_upscale(shown, size, false))
}

/// Tier 1 for shell items: `IShellItemImageFactory::GetImage(SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK)`,
/// retrying without `SIIGBF_ICONONLY` if blank or failed.
fn extract_shell_image_factory(parsing_name: &str, size: u32) -> Option<RawIcon> {
    // SAFETY: COM STA initialized by caller; each HBITMAP is freed in `from_shell_hbitmap`.
    unsafe {
        let factory: IShellItemImageFactory =
            SHCreateItemFromParsingName(&HSTRING::from(parsing_name), None).ok()?;
        let dim = SIZE {
            cx: size as i32,
            cy: size as i32,
        };
        for flags in [SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK, SIIGBF_BIGGERSIZEOK] {
            if let Ok(bitmap) = factory.GetImage(dim, flags)
                && let Some(icon) = from_shell_hbitmap(bitmap, size)
            {
                return Some(icon);
            }
        }
        None
    }
}

/// Tier 2 for AppsFolder items: parse PIDL and extract via `SHGetFileInfoW(SHGFI_PIDL | SHGFI_ICON | SHGFI_LARGEICON)`.
fn extract_shell_icon_pidl(parsing_name: &str, size: u32) -> Option<RawIcon> {
    let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
    // SAFETY: COM STA initialized by caller; PIDL is freed with `ILFree` and HICON with `DestroyIcon`.
    unsafe {
        if SHParseDisplayName(&HSTRING::from(parsing_name), None, &mut pidl, 0, None).is_err()
            || pidl.is_null()
        {
            return None;
        }
        let mut shfi: SHFILEINFOW = std::mem::zeroed();
        let ok = SHGetFileInfoW(
            pidl.cast::<u16>().cast_const(),
            0,
            &mut shfi,
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_PIDL | SHGFI_ICON | SHGFI_LARGEICON,
        );
        ILFree(Some(pidl.cast_const()));
        if ok == 0 || shfi.hIcon.is_null() {
            return None;
        }
        let icon = hicon_to_bgra(shfi.hIcon);
        DestroyIcon(shfi.hIcon);
        icon.and_then(|raw| normalize_to_square(raw, size))
    }
}

/// Tier 3 for classic filesystem items: `SHGetFileInfoW(SHGFI_ICON | SHGFI_LARGEICON)`.
fn extract_shell_icon_path(path: &str, size: u32) -> Option<RawIcon> {
    let wide_path = wide(path);
    // SAFETY: `wide_path` is NUL-terminated UTF-16; returned HICON is destroyed below.
    unsafe {
        let mut shfi: SHFILEINFOW = std::mem::zeroed();
        let ok = SHGetFileInfoW(
            wide_path.as_ptr(),
            0,
            &mut shfi,
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        );
        if ok == 0 || shfi.hIcon.is_null() {
            return None;
        }
        let icon = hicon_to_bgra(shfi.hIcon);
        DestroyIcon(shfi.hIcon);
        icon.and_then(|raw| normalize_to_square(raw, size))
    }
}

// ============================================================================================
// Tier 3 for UWP/MSIX AppsFolder: AppxManifest.xml + MRT qualified PNG asset resolution
// ============================================================================================

fn manifest_logo_candidates(xml: &str, app_id: &str) -> Vec<String> {
    let Ok(doc) = roxmltree::Document::parse(xml) else {
        return Vec::new();
    };
    let mut logos = Vec::new();
    let apps: Vec<_> = doc
        .descendants()
        .filter(|n| n.tag_name().name() == "Application")
        .collect();
    let app_node = apps
        .iter()
        .copied()
        .find(|n| {
            n.attribute("Id")
                .is_some_and(|id| id.eq_ignore_ascii_case(app_id))
        })
        .or_else(|| (apps.len() == 1).then(|| apps[0]));

    if let Some(app) = app_node
        && let Some(visual) = app
            .children()
            .find(|n| n.tag_name().name() == "VisualElements")
    {
        for attr in [
            "Square44x44Logo",
            "Square150x150Logo",
            "Square30x30Logo",
            "SmallLogo",
            "Logo",
        ] {
            if let Some(val) = visual
                .attribute(attr)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                logos.push(val.to_owned());
            }
        }
    }

    if let Some(prop_logo) = doc
        .descendants()
        .find(|n| n.tag_name().name() == "Properties")
        .and_then(|props| props.children().find(|n| n.tag_name().name() == "Logo"))
        .and_then(|n| n.text())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        logos.push(prop_logo.to_owned());
    }

    logos
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct MrtRank {
    /// Non-contrast preferred over high-contrast.
    non_contrast: bool,
    /// 4 = targetsize+unplated, 3 = targetsize+lightunplated, 2 = targetsize, 1 = scale, 0 = plain.
    tier: u8,
    /// Primary size fitness (higher is better).
    size_fitness: i32,
    /// Secondary tiebreaker (higher is better).
    tiebreak: i32,
}

fn score_mrt_qualifiers(qualifier_text: &str, target_size: u32) -> MrtRank {
    let lower = qualifier_text.to_ascii_lowercase();
    let tokens: Vec<&str> = lower
        .split(['_', '.', '\\', '/'])
        .filter(|t| !t.is_empty())
        .collect();

    let is_contrast = tokens
        .iter()
        .any(|t| t.starts_with("contrast-") && *t != "contrast-standard");
    let is_unplated = tokens.contains(&"altform-unplated");
    let is_light_unplated = tokens.contains(&"altform-lightunplated");
    let targetsize = tokens
        .iter()
        .find_map(|t| t.strip_prefix("targetsize-")?.parse::<u32>().ok());
    let scale = tokens
        .iter()
        .find_map(|t| t.strip_prefix("scale-")?.parse::<u32>().ok());

    if let Some(ts) = targetsize {
        let tier = if is_unplated {
            4
        } else if is_light_unplated {
            3
        } else {
            2
        };
        // Prefer exact match, then preferred unplated sizes (>= target_size smallest overshoot,
        // otherwise largest available size below target_size).
        let (size_fitness, tiebreak) = if ts == target_size {
            (10_000, 0)
        } else if ts > target_size {
            (5_000 - (ts - target_size) as i32, ts as i32)
        } else {
            (ts as i32, -((target_size - ts) as i32))
        };
        return MrtRank {
            non_contrast: !is_contrast,
            tier,
            size_fitness,
            tiebreak,
        };
    }

    if let Some(sc) = scale {
        // Prefer scale-200 > scale-150 > scale-400/300 > scale-125 > scale-100.
        let size_fitness = match sc {
            200 => 500,
            150 => 450,
            400 => 400,
            300 => 380,
            125 => 300,
            100 => 250,
            other => 100 + (other.min(1000) as i32 / 10),
        };
        return MrtRank {
            non_contrast: !is_contrast,
            tier: 1,
            size_fitness,
            tiebreak: sc as i32,
        };
    }

    MrtRank {
        non_contrast: !is_contrast,
        tier: 0,
        size_fitness: 0,
        tiebreak: 0,
    }
}

#[link(name = "shlwapi")]
unsafe extern "system" {
    fn SHLoadIndirectString(
        source: *const u16,
        output: *mut u16,
        capacity: u32,
        reserved: *mut core::ffi::c_void,
    ) -> i32;
}

fn load_indirect_string(spec: &str) -> Option<String> {
    use std::os::windows::ffi::OsStringExt;

    let wide_spec = wide(spec);
    let mut out = vec![0u16; 1024];
    // SAFETY: `wide_spec` is NUL-terminated UTF-16 and `out` is a writable buffer of `out.len()` u16s.
    let hr = unsafe {
        SHLoadIndirectString(
            wide_spec.as_ptr(),
            out.as_mut_ptr(),
            out.len() as u32,
            std::ptr::null_mut(),
        )
    };
    if hr < 0 {
        return None;
    }
    let end = out.iter().position(|&c| c == 0).unwrap_or(out.len());
    let resolved = std::ffi::OsString::from_wide(&out[..end])
        .to_string_lossy()
        .trim()
        .to_owned();
    (!resolved.is_empty()).then_some(resolved)
}

fn resolve_indirect_logo_path(package_full_name: &str, relative_logo: &str) -> Option<PathBuf> {
    let trimmed = relative_logo.trim();
    if package_full_name.is_empty() || trimmed.is_empty() {
        return None;
    }
    let mut specs = Vec::new();
    if trimmed.to_ascii_lowercase().starts_with("ms-resource:") {
        specs.push(format!("@{{{package_full_name}?{trimmed}}}"));
    } else {
        let pkg_name = package_full_name
            .split('_')
            .next()
            .unwrap_or(package_full_name);
        let rel_slash = trimmed.replace('\\', "/");
        let rel_clean = rel_slash.trim_start_matches('/');
        specs.push(format!(
            "@{{{package_full_name}?ms-resource://{pkg_name}/Files/{rel_clean}}}"
        ));
        specs.push(format!(
            "@{{{package_full_name}?ms-resource:Files/{rel_clean}}}"
        ));
    }
    for spec in specs {
        if let Some(resolved) = load_indirect_string(&spec) {
            let path = PathBuf::from(resolved);
            if path.is_file() {
                return Some(path);
            }
        }
    }
    None
}

fn manifest_executable_path(xml: &str, app_id: &str, package_root: &Path) -> Option<PathBuf> {
    let doc = roxmltree::Document::parse(xml).ok()?;
    let apps: Vec<_> = doc
        .descendants()
        .filter(|n| n.tag_name().name() == "Application")
        .collect();
    let app_node = apps
        .iter()
        .copied()
        .find(|n| {
            n.attribute("Id")
                .is_some_and(|id| id.eq_ignore_ascii_case(app_id))
        })
        .or_else(|| (apps.len() == 1).then(|| apps[0]))?;
    let exe = app_node
        .attribute("Executable")
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    let normalized = exe.replace('/', "\\");
    let candidate = package_root.join(normalized);
    let is_exe = candidate
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("exe"));
    (is_exe && candidate.is_file()).then_some(candidate)
}

/// Detects plated square tiles (Windows 10 Start tiles and modern MRT tile
/// assets): near-opaque square art whose border ring is one solid colour
/// around a centered glyph. Modern assets draw the tile with rounded
/// corners (transparent corner cut-outs), so the ring is sampled at a
/// small inset from the edges instead of on the outermost pixel row:
/// sampling the literal corners missed every rounded tile and let the
/// MRT pipeline return the plated asset as if it were unplated art.
fn is_plated_square_tile(icon: &RawIcon) -> bool {
    let w = icon.width as usize;
    let h = icon.height as usize;
    if w < 16 || h < 16 || icon.pixels.len() < w * h * 4 {
        return false;
    }
    let pixel = |x: usize, y: usize| -> [u8; 4] {
        let idx = (y * w + x) * 4;
        [
            icon.pixels[idx],
            icon.pixels[idx + 1],
            icon.pixels[idx + 2],
            icon.pixels[idx + 3],
        ]
    };
    // Judge the visible bounding box, not the whole canvas: an icon that
    // already went through normalization carries transparent padding
    // around the plate, and the plate must still be recognized so a
    // better candidate can replace it.
    let (mut left, mut top, mut right, mut bottom) = (w, h, 0usize, 0usize);
    let mut visible = 0usize;
    for (index, px) in icon.pixels.as_chunks::<4>().0.iter().enumerate() {
        if px[3] != 0 {
            visible += 1;
            let (x, y) = (index % w, index / w);
            left = left.min(x);
            top = top.min(y);
            right = right.max(x + 1);
            bottom = bottom.max(y + 1);
        }
    }
    if right <= left || bottom <= top {
        return false;
    }
    let (bw, bh) = (right - left, bottom - top);
    if bw < 16 || bh < 16 {
        return false;
    }
    // Judge either the full canvas or a uniformly padded centered square
    // (the shape produced by `normalize_to_square_scaled`). An icon with a
    // single stripped outer edge or an off-center/rectangular shape (such as
    // a folder silhouette) must not crop into a false plated tile.
    let (left_pad, right_pad, top_pad, bottom_pad) = (left, w - right, top, h - bottom);
    let full_canvas = left_pad == 0 && right_pad == 0 && top_pad == 0 && bottom_pad == 0;
    let centered_square_padding = left_pad > 0
        && right_pad > 0
        && top_pad > 0
        && bottom_pad > 0
        && left_pad.abs_diff(right_pad) <= 1
        && top_pad.abs_diff(bottom_pad) <= 1
        && bw.min(bh) * 100 >= bw.max(bh) * 90;
    if !full_canvas && !centered_square_padding {
        return false;
    }
    // Near-opaque overall: a rounded tile still covers ~96% of its box,
    // while pictorial art with transparent corners/edges does not.
    if (visible as f64) < OPAQUE_SQUARE_MIN_COVERAGE * (bw * bh) as f64 {
        return false;
    }
    // Reference border colour from the top-middle of the inset ring, where
    // rounded corners cannot reach.
    let inset = (bw.min(bh) / 16).max(1);
    let reference = pixel(left + bw / 2, top + inset);
    if reference[3] < 250 {
        return false;
    }
    let matches_border = |p: [u8; 4]| -> bool {
        p[3] >= 250
            && p[0].abs_diff(reference[0]) <= 10
            && p[1].abs_diff(reference[1]) <= 10
            && p[2].abs_diff(reference[2]) <= 10
    };
    // Every outer edge midpoint must carry the border colour. This keeps a
    // tile whose whole outer border was stripped (the classic unplated
    // glyph) out, while rounded corners, which never reach the midpoints,
    // do not disqualify a real plated tile.
    for midpoint in [
        pixel(left + bw / 2, top),
        pixel(left + bw / 2, bottom - 1),
        pixel(left, top + bh / 2),
        pixel(right - 1, top + bh / 2),
    ] {
        if !matches_border(midpoint) {
            return false;
        }
    }

    // Ring agreement is measured over visible (opaque) ring pixels only:
    // rounded-corner cut-outs are transparent by design and must not count
    // against the tile, while any visible non-border colour must be rare.
    let mut visible_ring = 0usize;
    let mut matching = 0usize;
    let mut visit = |p: [u8; 4]| {
        if p[3] >= 250 {
            visible_ring += 1;
            if matches_border(p) {
                matching += 1;
            }
        }
    };
    for x in left + inset..right - inset {
        visit(pixel(x, top + inset));
        visit(pixel(x, bottom - 1 - inset));
    }
    for y in top + inset..bottom - inset {
        visit(pixel(left + inset, y));
        visit(pixel(right - 1 - inset, y));
    }
    visible_ring > 0 && matching * 100 >= visible_ring * 95
}

fn rank_mrt_asset_candidates_scored(
    base_stem: &str,
    candidates: &[PathBuf],
    target_size: u32,
) -> Vec<(MrtRank, PathBuf)> {
    let base_lower = base_stem.to_ascii_lowercase();
    let prefix = format!("{base_lower}.");
    let mut ranked: Vec<(MrtRank, PathBuf)> = Vec::new();

    for path in candidates {
        let is_png = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("png"));
        if !is_png {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let stem_lower = stem.to_ascii_lowercase();
        // Combine up to two ancestor directory names so nested qualifier folders
        // (e.g. `Assets\contrast-standard\targetsize-48_altform-unplated\Logo.png`) are scored.
        let mut parent_parts = Vec::new();
        let mut cur = path.parent();
        for _ in 0..2 {
            let Some(dir) = cur else {
                break;
            };
            if let Some(name) = dir.file_name().and_then(|n| n.to_str()) {
                parent_parts.push(name);
            }
            cur = dir.parent();
        }
        parent_parts.reverse();
        let parent_qualifier = parent_parts.join("_");

        let qualifier = if stem_lower == base_lower {
            parent_qualifier
        } else if let Some(rest) = stem_lower.strip_prefix(&prefix) {
            if parent_qualifier.is_empty() {
                rest.to_owned()
            } else {
                format!("{parent_qualifier}_{rest}")
            }
        } else {
            continue;
        };

        let rank = score_mrt_qualifiers(&qualifier, target_size);
        ranked.push((rank, path.clone()));
    }

    ranked.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    ranked
}

/// Ranks MRT-qualified PNG file paths matching `base_stem` (e.g. `Square44x44Logo`), best first.
#[cfg(test)]
fn rank_mrt_asset_candidates(
    base_stem: &str,
    candidates: &[PathBuf],
    target_size: u32,
) -> Vec<PathBuf> {
    rank_mrt_asset_candidates_scored(base_stem, candidates, target_size)
        .into_iter()
        .map(|(_, p)| p)
        .collect()
}

fn collect_png_files_bounded(dir: &Path, depth: u8, out: &mut Vec<PathBuf>) {
    const MAX_FILES: usize = 512;
    if out.len() >= MAX_FILES {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if out.len() >= MAX_FILES {
            break;
        }
        let path = entry.path();
        if path.is_file() {
            out.push(path);
        } else if depth > 0 && path.is_dir() {
            collect_png_files_bounded(&path, depth - 1, out);
        }
    }
}

fn collect_mrt_candidates_scored(
    package_root: &Path,
    relative_logo: &str,
    size: u32,
) -> Vec<(MrtRank, PathBuf)> {
    let normalized = relative_logo.replace('/', "\\");
    let rel_path = Path::new(&normalized);
    let Some(base_stem) = rel_path.file_stem().and_then(|s| s.to_str()) else {
        return Vec::new();
    };
    let parent_dir = rel_path
        .parent()
        .map(|p| package_root.join(p))
        .unwrap_or_else(|| package_root.to_path_buf());

    let mut files = Vec::new();
    collect_png_files_bounded(&parent_dir, 2, &mut files);
    rank_mrt_asset_candidates_scored(base_stem, &files, size)
}

fn extract_manifest_mrt_icon(aumid: &str, size: u32) -> Option<RawIcon> {
    let (family, app_id) = aumid.split_once('!')?;
    let mut roots: Vec<(Option<String>, PathBuf)> = registered_package_entries(family)
        .into_iter()
        .map(|(full_name, root)| (Some(full_name), root))
        .collect();
    for fallback_root in package_install_roots(family) {
        if !roots.iter().any(|(_, existing)| existing == &fallback_root) {
            roots.push((None, fallback_root));
        }
    }

    let mut best_plated: Option<RawIcon> = None;
    let mut exe_candidates: Vec<PathBuf> = Vec::new();

    for (full_name, root) in &roots {
        let Ok(xml) = fs::read_to_string(root.join("AppxManifest.xml")) else {
            continue;
        };
        if let Some(exe) = manifest_executable_path(&xml, app_id, root) {
            exe_candidates.push(exe);
        }
        for relative_logo in manifest_logo_candidates(&xml, app_id) {
            let mut scored = collect_mrt_candidates_scored(root, &relative_logo, size);
            if scored.is_empty()
                && let Some(pkg_full) = full_name.as_deref()
                && let Some(indirect_path) = resolve_indirect_logo_path(pkg_full, &relative_logo)
            {
                let stem = indirect_path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or_default();
                let rank = score_mrt_qualifiers(stem, size);
                scored.push((rank, indirect_path));
            }
            for (rank, candidate) in scored {
                let Some(icon) = decode_image_file(&candidate, size) else {
                    continue;
                };
                if rank.tier >= 3 || !is_plated_square_tile(&icon) {
                    return Some(icon);
                }
                if best_plated.is_none() {
                    best_plated = Some(icon);
                }
            }
        }
    }

    // If the manifest only exposed plated square tiles (or indirect resources failed),
    // prefer the package executable's own Win32 icon when it is not a solid square tile.
    for exe in exe_candidates {
        if let Some(exe_str) = exe.to_str()
            && let Some(icon) = extract_private_icon(exe_str, size)
            && !is_plated_square_tile(&icon)
        {
            return Some(icon);
        }
    }

    best_plated
}

fn extract_best_sized(spec: &str, size: u32) -> Option<RawIcon> {
    let trimmed = spec.trim();
    if trimmed.is_empty() || size == 0 || size > MAX_DIM {
        return None;
    }

    if let Some(aumid) = apps_folder_id(trimmed) {
        let canonical = format!("shell:AppsFolder\\{aumid}");
        return extract_manifest_mrt_icon(aumid, size)
            .or_else(|| extract_shell_image_factory(&canonical, size))
            .or_else(|| extract_shell_icon_pidl(&canonical, size));
    }

    if is_shell_spec(trimmed) {
        return extract_shell_image_factory(trimmed, size)
            .or_else(|| extract_shell_icon_pidl(trimmed, size));
    }

    let (path, _) = split_icon_location(trimmed);
    extract_private_icon(trimmed, size)
        .or_else(|| extract_shell_image_factory(path, size))
        .or_else(|| extract_shell_icon_path(path, size))
}

/// Maps a monitor DPI scale factor to the physical pixel bucket used for
/// Jump List menu icons (16 DIPs nominal), keeping cache keys bounded while
/// preserving sharpness across 100%–400% DPI.
#[must_use]
pub fn jumplist_icon_px_for_dpi(dpi: f32) -> u32 {
    let dpi = if dpi.is_finite() && dpi > 0.0 {
        dpi
    } else {
        1.0
    };
    let desired = (16.0 * dpi).ceil() as u32;
    if desired <= 32 {
        32
    } else if desired <= 48 {
        48
    } else {
        ICON_PX
    }
}

fn is_web_url(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

/// Resolves `ms-appx:///...` and `ms-appdata:///...` URIs published by UWP/MSIX
/// Jump List items (e.g. Windows Terminal per-profile icons) using the owning
/// package's registered install root or Local/Roaming/TempState directory.
fn extract_packaged_uri_icon(uri: &str, aumid_candidates: &[&str], size: u32) -> Option<RawIcon> {
    let lower = uri.to_ascii_lowercase();
    let family = aumid_candidates
        .iter()
        .find_map(|cand| cand.trim().split_once('!').map(|(fam, _)| fam))?;

    if lower.starts_with("ms-appx://") {
        let after_scheme = &uri["ms-appx://".len()..];
        let rel = after_scheme
            .strip_prefix('/')
            .or_else(|| after_scheme.split_once('/').map(|(_, rest)| rest))?
            .trim_start_matches('/');
        if rel.is_empty() {
            return None;
        }
        let rel_win = rel.replace('/', "\\");
        let mut roots: Vec<(Option<String>, PathBuf)> = registered_package_entries(family)
            .into_iter()
            .map(|(full_name, root)| (Some(full_name), root))
            .collect();
        for fallback_root in package_install_roots(family) {
            if !roots.iter().any(|(_, existing)| existing == &fallback_root) {
                roots.push((None, fallback_root));
            }
        }
        for (full_name, root) in &roots {
            let direct = root.join(&rel_win);
            if direct.is_file() {
                if let Some(icon) = decode_image_file(&direct, size) {
                    return Some(icon);
                }
                if let Some(s) = direct.to_str()
                    && let Some(icon) = extract_private_icon_by_path_index(s, 0, size, true)
                {
                    return Some(icon);
                }
            }
            for (_, candidate) in collect_mrt_candidates_scored(root, &rel_win, size) {
                if let Some(icon) = decode_image_file(&candidate, size) {
                    return Some(icon);
                }
            }
            if let Some(pkg_full) = full_name.as_deref()
                && let Some(indirect) = resolve_indirect_logo_path(pkg_full, &rel_win)
                && let Some(icon) = decode_image_file(&indirect, size)
            {
                return Some(icon);
            }
        }
        return None;
    }

    if lower.starts_with("ms-appdata://") {
        let after_scheme = &uri["ms-appdata://".len()..];
        let rel = after_scheme
            .strip_prefix('/')
            .or_else(|| after_scheme.split_once('/').map(|(_, rest)| rest))?
            .trim_start_matches('/');
        let (bucket, rest) = rel.split_once('/')?;
        let state_dir = match bucket.to_ascii_lowercase().as_str() {
            "local" => "LocalState",
            "roaming" => "RoamingState",
            "temp" => "TempState",
            _ => return None,
        };
        let local_app_data = std::env::var("LOCALAPPDATA").ok()?;
        let path = PathBuf::from(local_app_data)
            .join("Packages")
            .join(family)
            .join(state_dir)
            .join(rest.replace('/', "\\"));
        if path.is_file() {
            return decode_image_file(&path, size).or_else(|| {
                path.to_str()
                    .and_then(|s| extract_private_icon_by_path_index(s, 0, size, true))
            });
        }
    }

    None
}

/// Extracts an icon from an explicit `(icon_path, icon_index)` resource location.
/// Handles `@` indirect resources, `ms-appx://` / `ms-appdata://` package URIs,
/// `.exe`/`.dll`/`.ico`/`.mun` positive indices and negative resource IDs,
/// direct image assets (`.png`/`.bmp`/`.jpg`), and Shell fallback when `icon_index == 0`.
fn extract_explicit_icon_location(
    icon_path: &str,
    icon_index: i32,
    aumid_candidates: &[&str],
    size: u32,
) -> Option<RawIcon> {
    let trimmed = icon_path.trim().trim_matches('"').trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower_trimmed = trimmed.to_ascii_lowercase();
    if lower_trimmed.starts_with("ms-appx://") || lower_trimmed.starts_with("ms-appdata://") {
        return extract_packaged_uri_icon(trimmed, aumid_candidates, size);
    }
    let resolved_owned;
    let path = if trimmed.starts_with('@') {
        resolved_owned = load_indirect_string(trimmed)?;
        resolved_owned.as_str()
    } else {
        trimmed
    };

    if let Some(icon) = extract_private_icon_by_path_index(path, icon_index, size, true) {
        return Some(icon);
    }
    let lower = path.to_ascii_lowercase();
    if (is_image_icon_extension(path) || lower.ends_with(".ico"))
        && let Some(icon) = decode_image_file(Path::new(path), size)
    {
        return Some(icon);
    }
    if icon_index == 0 && Path::new(path).exists() {
        return extract_shell_image_factory(path, size)
            .or_else(|| extract_shell_icon_path(path, size));
    }
    None
}

/// Extracts an icon for a Jump List target path, shell parsing name, URL, or
/// offline/placeholder document without hydrating cloud files.
fn extract_jumplist_target_icon(target_path: &str, size: u32) -> Option<RawIcon> {
    let trimmed = target_path.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(aumid) = apps_folder_id(trimmed) {
        let canonical = format!("shell:AppsFolder\\{aumid}");
        return extract_manifest_mrt_icon(aumid, size)
            .or_else(|| extract_shell_image_factory(&canonical, size))
            .or_else(|| extract_shell_icon_pidl(&canonical, size));
    }
    if is_shell_spec(trimmed) {
        return extract_shell_image_factory(trimmed, size)
            .or_else(|| extract_shell_icon_pidl(trimmed, size));
    }
    if is_web_url(trimmed) {
        return fetch_generic_shell_icon("link.url", FILE_ATTRIBUTE_NORMAL, size);
    }

    let path = Path::new(trimmed);
    if path.exists() {
        if is_private_extract_extension(trimmed) {
            return extract_private_icon_by_path_index(trimmed, 0, size, true)
                .or_else(|| extract_shell_image_factory(trimmed, size))
                .or_else(|| extract_shell_icon_path(trimmed, size));
        }
        return extract_shell_image_factory(trimmed, size)
            .or_else(|| extract_shell_icon_path(trimmed, size));
    }

    // Offline, deleted, or unmounted destination: use SHGFI_USEFILEATTRIBUTES
    // so Windows supplies the default file/folder type icon without disk I/O.
    let looks_like_dir = trimmed.ends_with(['\\', '/'])
        || path
            .extension()
            .and_then(|e| e.to_str())
            .is_none_or(str::is_empty);
    if looks_like_dir {
        return fetch_generic_shell_icon("folder", FILE_ATTRIBUTE_DIRECTORY, size)
            .or_else(|| extract_private_icon(&imageres_spec(-3), size));
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::trim)
        .filter(|e| !e.is_empty() && e.len() <= 32);
    let dummy = ext.map_or_else(|| "file".to_owned(), |e| format!("file.{e}"));
    fetch_generic_shell_icon(&dummy, FILE_ATTRIBUTE_NORMAL, size)
        .or_else(|| fetch_generic_shell_icon("file", FILE_ATTRIBUTE_NORMAL, size))
}

/// Resolves a Jump List item's icon following Windows native taskbar priority:
/// 1. Explicit `IShellLinkW::GetIconLocation` `(icon_path, icon_index)`
/// 2. Target path / shell parsing name / document type icon
/// 3. Item `AppUserModelID` (`shell:AppsFolder\<aumid>`)
/// 4. Parent application fallback (for `Tasks` without an explicit icon or target)
///
/// Must be called off the UI thread; acquires a balanced `ComApartment::sta()`.
pub(crate) fn extract_jumplist_icon(
    icon_path: &str,
    icon_index: i32,
    target_path: &str,
    app_user_model_id: &str,
    is_task: bool,
    fallback_app_id: &str,
    size: u32,
) -> Option<RawIcon> {
    if size == 0 || size > MAX_DIM {
        return None;
    }
    let _com = ComApartment::sta();

    if let Some(icon) = extract_explicit_icon_location(
        icon_path,
        icon_index,
        &[app_user_model_id, fallback_app_id],
        size,
    ) {
        return Some(icon);
    }
    if let Some(icon) = extract_jumplist_target_icon(target_path, size) {
        return Some(icon);
    }
    let aumid = app_user_model_id.trim();
    if !aumid.is_empty() {
        let canonical = format!("shell:AppsFolder\\{aumid}");
        if let Some(icon) = extract_best_sized(&canonical, size) {
            return Some(icon);
        }
    }
    let fallback = fallback_app_id.trim();
    if is_task && !fallback.is_empty() {
        if fallback.contains('!') && apps_folder_id(fallback).is_none() {
            let canonical = format!("shell:AppsFolder\\{fallback}");
            if let Some(icon) = extract_best_sized(&canonical, size) {
                return Some(icon);
            }
        } else if let Some(icon) = extract_best_sized(fallback, size) {
            return Some(icon);
        }
    }
    None
}

// ============================================================================================
// Window HWND icon fallback (`WM_GETICON` + `GetClassLongPtrW`)
// ============================================================================================

fn get_class_long_ptr(hwnd: HWND, index: GET_CLASS_LONG_INDEX) -> usize {
    #[cfg(target_pointer_width = "64")]
    // SAFETY: reading window class icon handle from a borrowed HWND.
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::GetClassLongPtrW(hwnd, index)
    }
    #[cfg(target_pointer_width = "32")]
    // SAFETY: reading window class icon handle from a borrowed HWND.
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::GetClassLongW(hwnd, index) as usize
    }
}

/// Decodes every icon a window exposes and keeps the largest one.
///
/// `WM_GETICON(ICON_BIG)` is only answered after a window has applied its icon,
/// so a freshly created window can report null there (or only a 16 px
/// `ICON_SMALL2`) while its 32 px class icon is already set. Taking the first
/// decodable source would freeze that low-resolution choice in the dock's icon
/// cache; collecting all of them lets the caller see the native size and retry
/// once the window publishes a bigger frame. Stops early as soon as a source
/// reaches `wanted`, the normal case, so a 256 px `ICON_BIG` costs one decode.
fn largest_hwnd_icon(handle: HWND, wanted: u32) -> Option<RawIcon> {
    fn consider(best: &mut Option<RawIcon>, hicon: HICON, wanted: u32) -> bool {
        if let Some(icon) = hicon_to_bgra(hicon) {
            let edge = icon.width.max(icon.height);
            if best.as_ref().is_none_or(|b| edge > b.width.max(b.height)) {
                *best = Some(icon);
            }
        }
        best.as_ref()
            .is_some_and(|b| b.width.max(b.height) >= wanted)
    }

    let mut best: Option<RawIcon> = None;
    // SAFETY: bounded timeout messages & class queries; returned HICONs are owned by the window
    // and must NOT be destroyed by us.
    unsafe {
        let mut big_icon_seen = false;
        for wparam in [ICON_BIG as usize, ICON_SMALL2 as usize, ICON_SMALL as usize] {
            let mut result: usize = 0;
            let sent = SendMessageTimeoutW(
                handle,
                WM_GETICON,
                wparam,
                0,
                SMTO_ABORTIFHUNG,
                HWND_ICON_TIMEOUT_MS,
                &mut result,
            );
            if sent != 0 && result != 0 {
                if wparam == ICON_BIG as usize {
                    big_icon_seen = true;
                }
                if consider(&mut best, result as HICON, wanted) {
                    break;
                }
            }
        }
        if best.as_ref().is_none_or(|b| b.width.max(b.height) < wanted) {
            for index in [GCLP_HICON, GCLP_HICONSM] {
                let result = get_class_long_ptr(handle, index);
                if result != 0 && consider(&mut best, result as HICON, wanted) {
                    break;
                }
            }
        }
        // An absent `ICON_BIG` means the window has not applied its icon yet
        // (a window that intentionally has only a small icon still answers),
        // so poll briefly instead of freezing a small frame into the cache.
        if !big_icon_seen && best.as_ref().is_none_or(|b| b.width.max(b.height) < wanted) {
            for _ in 0..3 {
                std::thread::sleep(std::time::Duration::from_millis(40));
                let mut result: usize = 0;
                let sent = SendMessageTimeoutW(
                    handle,
                    WM_GETICON,
                    ICON_BIG as usize,
                    0,
                    SMTO_ABORTIFHUNG,
                    HWND_ICON_TIMEOUT_MS,
                    &mut result,
                );
                if sent != 0 && result != 0 && consider(&mut best, result as HICON, wanted) {
                    break;
                }
            }
        }
    }
    best
}

/// Extracts an application icon directly from a live top-level HWND via bounded
/// `SendMessageTimeoutW(WM_GETICON)` and `GetClassLongPtrW(GCLP_HICON / GCLP_HICONSM)`.
/// Rejects 0-alpha blank icons and normalizes to `size x size` without ever
/// upscaling: a result smaller than `size` is provisional and callers may retry
/// once the window exposes a larger frame. The returned [`RawIcon`] shares its
/// pixel buffer with the caller instead of copying it. `exe` is the window's
/// program file, used only for a sharper frame of the same icon.
pub fn extract_hwnd_icon_bgra(hwnd: isize, exe: Option<&str>, size: u32) -> Option<RawIcon> {
    if hwnd == 0 || size == 0 || size > MAX_DIM {
        return None;
    }
    let icon = largest_hwnd_icon(hwnd as HWND, size)?;
    window_artwork(icon, exe, size)
}

// ============================================================================================
// Instant non-blocking generic icon lookup for folder stacks (`SHGFI_USEFILEATTRIBUTES`)
// ============================================================================================

fn generic_extension_key(path: &Path, is_dir: bool) -> String {
    if is_dir {
        return "<dir>".to_owned();
    }
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(str::trim)
        .filter(|ext| !ext.is_empty() && ext.len() <= 32)
        .map(|ext| format!(".{}", ext.to_ascii_lowercase()))
        .unwrap_or_else(|| "<file>".to_owned())
}

fn fetch_generic_shell_icon(dummy_name: &str, attributes: u32, size: u32) -> Option<RawIcon> {
    let _com = ComApartment::sta();
    let wide_name = wide(dummy_name);
    // SAFETY: `SHGFI_USEFILEATTRIBUTES` never touches the filesystem or hydrates cloud files.
    unsafe {
        let mut shfi: SHFILEINFOW = std::mem::zeroed();
        let ok = SHGetFileInfoW(
            wide_name.as_ptr(),
            attributes,
            &mut shfi,
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_USEFILEATTRIBUTES | SHGFI_ICON | SHGFI_LARGEICON,
        );
        if ok == 0 || shfi.hIcon.is_null() {
            return None;
        }
        let icon = hicon_to_bgra(shfi.hIcon);
        DestroyIcon(shfi.hIcon);
        icon.and_then(|raw| normalize_to_square(raw, size))
    }
}

/// Returns an instant, extension-cached generic icon using `SHGFI_USEFILEATTRIBUTES`
/// (zero disk reads, zero OneDrive hydration). The cached buffer is shared with
/// the caller through [`RawIcon`], not copied.
pub fn instant_generic_icon_for_path(path: &Path, is_dir: bool) -> Option<RawIcon> {
    let key = generic_extension_key(path, is_dir);
    let cached = generic_icon_cache()
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&key)
        .cloned();
    if let Some(cached) = cached {
        return Some(cached);
    }

    let extracted = if is_dir {
        fetch_generic_shell_icon("folder", FILE_ATTRIBUTE_DIRECTORY, ICON_PX)
            .or_else(extract_default_folder_icon)
    } else {
        let dummy = if key == "<file>" {
            "file".to_owned()
        } else {
            format!("file{key}")
        };
        fetch_generic_shell_icon(&dummy, FILE_ATTRIBUTE_NORMAL, ICON_PX)
            .or_else(|| fetch_generic_shell_icon("file", FILE_ATTRIBUTE_NORMAL, ICON_PX))
    }?;

    {
        let mut guard = lock_bounded_cache_write(generic_icon_cache());
        guard.insert(key, extracted.clone());
    }
    Some(extracted)
}

// ============================================================================================
// Out-of-process icon worker (`OpenTaskBar.exe --extract-icons`) with per-request deadline
// ============================================================================================

fn parse_worker_request(line: &str) -> (u32, &str) {
    let trimmed = line.trim_end_matches(['\r', '\n']);
    if let Some((size_str, spec)) = trimmed.split_once('\t')
        && let Ok(size) = size_str.parse::<u32>()
    {
        return (size.clamp(12, MAX_DIM), spec);
    }
    (ICON_PX, trimmed)
}

/// Worker entry point (`OpenTaskBar.exe --extract-icons`).
pub fn run_worker() {
    // SAFETY: COM STA for IShellItemImageFactory, isolated to this short-lived worker process.
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut reader = stdin.lock();
    let mut writer = stdout.lock();
    let mut line = String::new();
    while reader.read_line(&mut line).unwrap_or(0) > 0 {
        let (size, spec) = parse_worker_request(&line);
        let icon = if spec.is_empty() {
            None
        } else {
            extract_best_sized(spec, size)
        };
        let ok = match icon {
            Some(ic) => writer
                .write_all(&[1u8])
                .and_then(|()| writer.write_all(&ic.width.to_le_bytes()))
                .and_then(|()| writer.write_all(&ic.height.to_le_bytes()))
                .and_then(|()| writer.write_all(&(ic.pixels.len() as u32).to_le_bytes()))
                .and_then(|()| writer.write_all(&ic.pixels)),
            None => writer.write_all(&[0u8]),
        };
        if ok.is_err() || writer.flush().is_err() {
            break;
        }
        line.clear();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WorkerError {
    Timeout,
    Disconnected,
}

struct Worker {
    child: Child,
    stdin: Option<ChildStdin>,
    rx: mpsc::Receiver<Result<Option<RawIcon>, ()>>,
    /// Set once the process answered at all; its start-up is over.
    started: bool,
}

/// Terminates and reaps a child that cannot be handed to `Worker`. `Child`'s
/// `Drop` does neither, so without this the worker process would outlive a
/// failed pipe setup.
fn cleanup_failed_child(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

fn read_worker_frame(stdout: &mut BufReader<ChildStdout>) -> Result<Option<RawIcon>, ()> {
    let mut status = [0u8; 1];
    stdout.read_exact(&mut status).map_err(|_| ())?;
    if status[0] == 0 {
        return Ok(None);
    }
    let mut hdr = [0u8; 12];
    stdout.read_exact(&mut hdr).map_err(|_| ())?;
    let width = u32::from_le_bytes(hdr[0..4].try_into().map_err(|_| ())?);
    let height = u32::from_le_bytes(hdr[4..8].try_into().map_err(|_| ())?);
    let len = u32::from_le_bytes(hdr[8..12].try_into().map_err(|_| ())?) as usize;
    let expected = (width as usize)
        .saturating_mul(height as usize)
        .saturating_mul(4);
    if width == 0 || height == 0 || width > MAX_DIM || height > MAX_DIM || len != expected {
        return Err(());
    }
    let mut pixels = vec![0u8; len];
    stdout.read_exact(&mut pixels).map_err(|_| ())?;
    if !has_visible_pixels(&pixels, width, height) {
        return Ok(None);
    }
    Ok(Some(RawIcon {
        width,
        height,
        pixels: Arc::from(pixels),
    }))
}

impl Worker {
    fn spawn() -> Option<Self> {
        let exe = std::env::current_exe().ok()?;
        let child = Command::new(exe)
            .arg(WORKER_ARG)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .ok()?;
        Self::from_child(child)
    }

    /// Takes ownership of a spawned child; on any missing pipe the child is
    /// killed and waited for instead of being dropped alive.
    fn from_child(mut child: Child) -> Option<Self> {
        let Some(stdin) = child.stdin.take() else {
            cleanup_failed_child(&mut child);
            return None;
        };
        let Some(stdout) = child.stdout.take() else {
            cleanup_failed_child(&mut child);
            return None;
        };
        let (tx, rx) = mpsc::channel();
        let spawn_result = std::thread::Builder::new()
            .name("opentaskbar-icon-worker-rx".into())
            .spawn(move || {
                let mut reader = BufReader::new(stdout);
                loop {
                    let frame = read_worker_frame(&mut reader);
                    let is_err = frame.is_err();
                    if tx.send(frame).is_err() || is_err {
                        break;
                    }
                }
            });
        if spawn_result.is_err() {
            cleanup_failed_child(&mut child);
            return None;
        }
        Some(Self {
            child,
            stdin: Some(stdin),
            rx,
            started: false,
        })
    }

    fn request_sized(
        &mut self,
        spec: &str,
        size: u32,
        deadline: Duration,
    ) -> Result<Option<RawIcon>, WorkerError> {
        if spec.contains(['\r', '\n', '\t']) {
            return Ok(None);
        }
        if !self.started {
            // An empty spec is answered with a miss as soon as the worker is up.
            self.round_trip("", size, WORKER_START_DEADLINE)?;
            self.started = true;
        }
        self.round_trip(spec, size, deadline)
    }

    fn round_trip(
        &mut self,
        spec: &str,
        size: u32,
        deadline: Duration,
    ) -> Result<Option<RawIcon>, WorkerError> {
        let stdin = self.stdin.as_mut().ok_or(WorkerError::Disconnected)?;
        writeln!(stdin, "{size}\t{spec}").map_err(|_| WorkerError::Disconnected)?;
        stdin.flush().map_err(|_| WorkerError::Disconnected)?;
        match self.rx.recv_timeout(deadline) {
            Ok(Ok(icon)) => Ok(icon),
            Ok(Err(())) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                Err(WorkerError::Disconnected)
            }
            Err(mpsc::RecvTimeoutError::Timeout) => Err(WorkerError::Timeout),
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.stdin.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Idle extractor processes kept for reuse. Resolving a batch of icons used to
/// pay one process create + image-load + COM preamble per `resolve_first_valid`
/// call; a worker is single-request-at-a-time, so at most this many idle ones
/// are enough to cover the dock, flyout and editor threads without retaining an
/// unbounded set of child processes.
const WORKER_POOL_CAPACITY: usize = 2;

#[derive(Default)]
struct WorkerPool {
    idle: Vec<Worker>,
}

static WORKER_POOL: Mutex<WorkerPool> = Mutex::new(WorkerPool { idle: Vec::new() });

/// A worker borrowed from [`WORKER_POOL`] for the duration of one resolve call.
/// The process is spawned lazily on the first cache miss and recycled on drop;
/// a timed-out or disconnected worker is discarded (killed and reaped) so the
/// next request always starts on a fresh request/response stream.
struct WorkerLease {
    worker: Option<Worker>,
}

impl WorkerLease {
    fn new() -> Self {
        Self { worker: None }
    }

    fn get_or_spawn(&mut self) -> Option<&mut Worker> {
        if self.worker.is_none() {
            let idle = WORKER_POOL
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .idle
                .pop();
            self.worker = idle.or_else(Worker::spawn);
        }
        self.worker.as_mut()
    }

    /// Drops the current process; its `Drop` terminates and reaps the child.
    fn discard(&mut self) {
        self.worker = None;
    }
}

impl Drop for WorkerLease {
    fn drop(&mut self) {
        let Some(worker) = self.worker.take() else {
            return;
        };
        let mut pool = WORKER_POOL
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if pool.idle.len() < WORKER_POOL_CAPACITY {
            pool.idle.push(worker);
        }
    }
}

/// Decodes an image file (PNG/ICO/JPG/BMP) into straight BGRA32, validates visible pixels,
/// and normalizes it onto a square `size x size` canvas.
fn decode_image_file(path: &Path, size: u32) -> Option<RawIcon> {
    if std::fs::metadata(path).ok()?.len() > MAX_DECODE_FILE_BYTES {
        return None;
    }
    let format = image::ImageFormat::from_path(path).ok()?;
    let (header_w, header_h) = {
        let mut header_reader = image::ImageReader::open(path).ok()?;
        header_reader.set_format(format);
        header_reader.into_dimensions().ok()?
    };
    if header_w == 0 || header_h == 0 || header_w > MAX_DECODE_DIM || header_h > MAX_DECODE_DIM {
        return None;
    }
    let mut reader = image::ImageReader::open(path).ok()?;
    reader.set_format(format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_DECODE_DIM);
    limits.max_image_height = Some(MAX_DECODE_DIM);
    limits.max_alloc = Some(MAX_DECODE_ALLOC_BYTES);
    reader.limits(limits);
    let decoded = reader.decode().ok()?.to_rgba8();
    let (width, height) = decoded.dimensions();
    if width == 0 || height == 0 {
        return None;
    }
    let mut pixels = Vec::with_capacity(width as usize * height as usize * 4);
    for pixel in decoded.as_raw().as_chunks::<4>().0 {
        pixels.extend_from_slice(&[pixel[2], pixel[1], pixel[0], pixel[3]]);
    }
    if width <= MAX_DIM && height <= MAX_DIM {
        let raw = RawIcon {
            width,
            height,
            pixels: pixels.into(),
        };
        return normalize_to_square(raw, size);
    }
    // Downscale oversized source images (> MAX_DIM) before square normalization.
    let (scaled_w, scaled_h) = if width >= height {
        let h = ((f64::from(height) * f64::from(size) / f64::from(width)).round() as u32)
            .clamp(1, size);
        (size, h)
    } else {
        let w = ((f64::from(width) * f64::from(size) / f64::from(height)).round() as u32)
            .clamp(1, size);
        (w, size)
    };
    let resized = resize_lanczos3(
        decoded.as_raw(),
        width as usize,
        (width, height),
        (scaled_w, scaled_h),
    )?;
    let mut small_bgra = Vec::with_capacity(scaled_w as usize * scaled_h as usize * 4);
    for pixel in resized.as_chunks::<4>().0 {
        small_bgra.extend_from_slice(&[pixel[2], pixel[1], pixel[0], pixel[3]]);
    }
    normalize_to_square(
        RawIcon {
            width: scaled_w,
            height: scaled_h,
            pixels: small_bgra.into(),
        },
        size,
    )
}

/// The worker's extraction tiers already normalize to a square `size x size`
/// canvas, so a frame honouring that contract is returned as-is instead of
/// being normalized (alpha scan, premultiply, resample) a second time in the
/// parent. A misbehaving worker frame is still rejected.
fn accept_worker_icon(icon: Option<RawIcon>, size: u32) -> Option<RawIcon> {
    icon.filter(|raw| raw.width == size && raw.height == size)
}

fn fetch_from_worker_sized(worker: &mut WorkerLease, spec: &str, size: u32) -> Option<RawIcon> {
    fetch_from_worker(worker, spec, size, Worker::spawn)
}

fn fetch_from_worker(
    worker: &mut WorkerLease,
    spec: &str,
    size: u32,
    spawn: fn() -> Option<Worker>,
) -> Option<RawIcon> {
    for retry in [false, true] {
        if retry {
            // Idle workers can all be gone at once, so the second try never takes another one.
            worker.worker = spawn();
        }
        let outcome = worker
            .get_or_spawn()?
            .request_sized(spec, size, WORKER_REQUEST_DEADLINE);
        match outcome {
            Ok(icon) => return accept_worker_icon(icon, size),
            Err(WorkerError::Timeout) => {
                // Kill the stalled worker and do not waste another deadline on the same item.
                worker.discard();
                return None;
            }
            Err(WorkerError::Disconnected) => worker.discard(),
        }
    }
    None
}

fn resolve_single_with_worker(worker: &mut WorkerLease, spec: &str, size: u32) -> Option<RawIcon> {
    let trimmed = spec.trim();
    if trimmed.is_empty() || size == 0 || size > MAX_DIM {
        return None;
    }
    if let Some(hit) = lookup_memory_cached_raw(trimmed, size) {
        return Some(hit);
    }
    if let Some(cached) = read_cached_sized(trimmed, size) {
        insert_memory_cache(trimmed, size, &cached);
        return Some(cached);
    }
    let source_state = fingerprint(trimmed);
    let extracted = fetch_from_worker_sized(worker, trimmed, size)?;
    if let Some(fp) = source_state {
        write_cached_sized(trimmed, size, fp, &extracted);
    }
    insert_memory_cache(trimmed, size, &extracted);
    Some(extracted)
}

/// Resolves the first candidate spec that yields a valid visible icon at `size x size`.
pub fn resolve_first_valid(specs: &[String], size: u32) -> Option<RawIcon> {
    resolve_ranked(specs, size).map(|(_, icon)| icon)
}

/// Like [`resolve_first_valid`], together with the index of the candidate that answered.
pub fn resolve_ranked(specs: &[String], size: u32) -> Option<(usize, RawIcon)> {
    if specs.is_empty() || size == 0 || size > MAX_DIM {
        return None;
    }
    let mut worker = WorkerLease::new();
    // A plated tile from an AppsFolder/shell/shortcut candidate must not
    // win over a later executable or image candidate's plain glyph; keep it
    // only as the fallback when nothing better resolves. Non-shell specs
    // (such as `.exe` or `.ico`) are returned directly so genuinely square
    // brand artwork never triggers needless probing or regresses to a `.lnk`.
    let mut plated_fallback: Option<(usize, RawIcon)> = None;
    let mut first_failed: Option<usize> = None;
    for (rank, spec) in specs.iter().enumerate() {
        if let Some(icon) = resolve_single_with_worker(&mut worker, spec, size) {
            let defer_plated = is_shell_spec(spec)
                || Path::new(spec.trim())
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"));
            if rank + 1 < specs.len() && defer_plated && is_plated_square_tile(&icon) {
                plated_fallback.get_or_insert((rank, icon));
            } else {
                // Do not report a deferred plated candidate as a missed prefix,
                // or `sync/icons.rs` would re-query it alone and overwrite this icon.
                let reported_rank = if plated_fallback.is_some() {
                    first_failed.unwrap_or(0)
                } else {
                    rank
                };
                return Some((reported_rank, icon));
            }
        } else {
            first_failed.get_or_insert(rank);
        }
    }
    plated_fallback
}

pub fn resolve_batch_raw(specs: &[String]) -> HashMap<String, Option<RawIcon>> {
    let mut result = HashMap::with_capacity(specs.len());
    let mut worker = WorkerLease::new();

    for spec in specs {
        if result.contains_key(spec) {
            continue;
        }
        let raw = resolve_single_with_worker(&mut worker, spec, ICON_PX);
        result.insert(spec.clone(), raw);
    }
    result
}

/// Resolves a batch of icon specs on a background thread, falling back to an instant
/// extension-based generic icon whenever a filesystem item fails or hits the worker deadline.
pub fn resolve_batch_with_fallback(
    specs: &[String],
    size: u32,
) -> HashMap<String, (u32, u32, Vec<u8>)> {
    let mut result = HashMap::with_capacity(specs.len());
    if size == 0 || size > MAX_DIM {
        return result;
    }
    let mut worker = WorkerLease::new();

    for spec in specs {
        if result.contains_key(spec) {
            continue;
        }
        if let Some(icon) = resolve_single_with_worker(&mut worker, spec, size) {
            result.insert(spec.clone(), raw_to_tuple(icon));
            continue;
        }
        let trimmed = spec.trim();
        if trimmed.is_empty() || is_shell_spec(trimmed) {
            continue;
        }
        let (path_str, _) = split_icon_location(trimmed);
        let path = Path::new(path_str);
        let is_dir = path.is_dir();
        if let Some(icon) = instant_generic_icon_for_path(path, is_dir)
            && let Some(normalized) = normalize_to_square(icon, size)
        {
            result.insert(spec.clone(), raw_to_tuple(normalized));
        }
    }
    result
}

// ============================================================================================
// ApplicationIconProvider (`Services/App/ApplicationIconProvider.cs` parity)
// ============================================================================================

/// Canonical icon sizes used by `SnappedSize` (12..256 px).
pub const ICON_SIZES: &[u32] = &[12, 16, 20, 24, 32, 40, 48, 64, 96, 128, 256];

/// Snaps a requested DIP size to the nearest supported rasterisation size, clamped to 12..256.
pub fn snap_icon_size(requested: u32) -> u32 {
    let requested = requested.clamp(12, 256);
    ICON_SIZES
        .iter()
        .copied()
        .min_by_key(|s| ((*s as i64) - (requested as i64)).abs())
        .unwrap_or(64)
}

/// Converts straight (unassociated) BGRA32 to premultiplied alpha in place.
pub fn straight_to_premultiplied(pixels: &mut [u8]) {
    for p in pixels.as_chunks_mut::<4>().0 {
        let a = p[3] as u16;
        if a != 255 {
            p[0] = ((p[0] as u16 * a + 127) / 255) as u8;
            p[1] = ((p[1] as u16 * a + 127) / 255) as u8;
            p[2] = ((p[2] as u16 * a + 127) / 255) as u8;
        }
    }
}

/// Converts premultiplied BGRA32 back to straight alpha (clamped; loses information for a=0).
pub fn premultiplied_to_straight(pixels: &mut [u8]) {
    for p in pixels.as_chunks_mut::<4>().0 {
        let a = p[3] as u16;
        if a == 0 {
            p[0] = 0;
            p[1] = 0;
            p[2] = 0;
        } else if a != 255 {
            let b = (p[0] as u16).min(a);
            let g = (p[1] as u16).min(a);
            let r = (p[2] as u16).min(a);
            p[0] = ((b * 255 + a / 2) / a).min(255) as u8;
            p[1] = ((g * 255 + a / 2) / a).min(255) as u8;
            p[2] = ((r * 255 + a / 2) / a).min(255) as u8;
        }
    }
}

/// Key for a hover icon variant (`ConditionalWeakTable` replacement).
pub fn hover_variant_key(spec: &str, hovered: bool) -> String {
    if hovered {
        format!("{spec}#hover")
    } else {
        spec.to_owned()
    }
}

#[cfg(test)]
#[path = "../tests/unit/icon_cache_icon_provider_tests.rs"]
mod icon_provider_tests;
#[cfg(test)]
#[path = "../tests/unit/icon_cache_tests.rs"]
mod tests;

#[cfg(test)]
mod bounded_cache_tests {
    use super::*;

    fn icon(bytes: usize) -> RawIcon {
        RawIcon {
            width: 1,
            height: 1,
            pixels: Arc::from(vec![0u8; bytes]),
        }
    }

    #[test]
    fn entry_cap_clears_the_map_and_resets_the_byte_total() {
        let mut cache = BoundedIconCache::new(4, 1024);
        for step in 0..6 {
            cache.insert(format!("k{step}"), icon(16));
        }
        // The fifth insert crossed the entry cap and started a fresh map.
        assert_eq!(cache.entries.len(), 2);
        assert_eq!(cache.retained_bytes(), 32);
    }

    #[test]
    fn byte_cap_clears_before_the_budget_breaks() {
        let mut cache = BoundedIconCache::new(64, 64);
        cache.insert("first".to_owned(), icon(40));
        cache.insert("second".to_owned(), icon(40));
        assert_eq!(cache.entries.len(), 1);
        assert_eq!(cache.retained_bytes(), 40);
        assert!(cache.get("second").is_some());
    }

    #[test]
    fn payload_larger_than_the_whole_budget_is_not_cached() {
        let mut cache = BoundedIconCache::new(8, 64);
        cache.insert("big".to_owned(), icon(128));
        assert!(cache.get("big").is_none());
        assert_eq!(cache.retained_bytes(), 0);
    }

    #[test]
    fn release_drops_entries_and_bytes() {
        let mut cache = BoundedIconCache::new(8, 1024);
        cache.insert("a".to_owned(), icon(16));
        cache.insert("b".to_owned(), icon(16));
        cache.release();
        assert!(cache.entries.is_empty());
        assert_eq!(cache.retained_bytes(), 0);
    }

    #[test]
    fn negative_process_icon_entries_count_zero_bytes() {
        let mut cache = BoundedIconCache::new(8, 1024);
        let missing = || ProcessIconSlot::Missing(Instant::now());
        cache.insert("missing.exe".to_owned(), missing());
        cache.insert("present.exe".to_owned(), ProcessIconSlot::Found(icon(32)));
        assert_eq!(cache.retained_bytes(), 32);
        assert!(
            cache
                .get("missing.exe")
                .is_some_and(|entry| matches!(entry, ProcessIconSlot::Missing(_)))
        );
    }

    #[test]
    fn reinserting_same_key_with_same_size_does_not_inflate_bytes_or_evict() {
        let mut cache = BoundedIconCache::new(4, 64);
        for step in 0..4 {
            cache.insert(format!("k{step}"), icon(16));
        }
        assert_eq!(cache.entries.len(), 4);
        assert_eq!(cache.retained_bytes(), 64);

        // Repeatedly replacing an existing key at full entry and byte capacity
        // must subtract the previous payload and avoid spurious eviction.
        for _ in 0..5 {
            cache.insert("k1".to_owned(), icon(16));
        }
        assert_eq!(cache.entries.len(), 4);
        assert_eq!(cache.retained_bytes(), 64);
        for step in 0..4 {
            assert!(cache.get(&format!("k{step}")).is_some());
        }
    }

    #[test]
    fn reinserting_same_key_with_different_sizes_updates_bytes_and_eviction() {
        let mut cache = BoundedIconCache::new(4, 64);
        cache.insert("a".to_owned(), icon(40));
        cache.insert("b".to_owned(), icon(16));
        assert_eq!(cache.retained_bytes(), 56);

        // Shrink existing entry: retained total drops and siblings stay intact.
        cache.insert("a".to_owned(), icon(20));
        assert_eq!(cache.entries.len(), 2);
        assert_eq!(cache.retained_bytes(), 36);
        assert!(cache.get("b").is_some());

        // Grow existing entry right up to the exact byte cap without eviction.
        cache.insert("a".to_owned(), icon(48));
        assert_eq!(cache.entries.len(), 2);
        assert_eq!(cache.retained_bytes(), 64);
        assert!(cache.get("b").is_some());

        // Grow existing entry beyond the remaining budget: triggers wholesale clear.
        cache.insert("a".to_owned(), icon(56));
        assert_eq!(cache.entries.len(), 1);
        assert_eq!(cache.retained_bytes(), 56);
        assert!(cache.get("a").is_some());
        assert!(cache.get("b").is_none());

        // Oversized replacement (> max_bytes) is rejected and leaves existing entry intact.
        cache.insert("a".to_owned(), icon(128));
        assert_eq!(cache.entries.len(), 1);
        assert_eq!(cache.retained_bytes(), 56);
    }

    #[test]
    fn process_cache_reinserting_found_and_missing_tracks_bytes_accurately() {
        let mut cache = BoundedIconCache::new(4, 64);
        let found = |bytes| ProcessIconSlot::Found(icon(bytes));
        let missing = || ProcessIconSlot::Missing(Instant::now());
        cache.insert("app.exe".to_owned(), missing());
        cache.insert("other.exe".to_owned(), found(24));
        assert_eq!(cache.retained_bytes(), 24);

        cache.insert("app.exe".to_owned(), found(32));
        assert_eq!(cache.entries.len(), 2);
        assert_eq!(cache.retained_bytes(), 56);

        cache.insert("app.exe".to_owned(), found(16));
        assert_eq!(cache.entries.len(), 2);
        assert_eq!(cache.retained_bytes(), 40);

        cache.insert("app.exe".to_owned(), missing());
        assert_eq!(cache.entries.len(), 2);
        assert_eq!(cache.retained_bytes(), 24);
    }

    #[test]
    fn concurrent_reinserts_on_same_key_keep_byte_accounting_exact() {
        let cache = Arc::new(RwLock::new(BoundedIconCache::new(16, 256)));
        let handles: Vec<_> = (0..6)
            .map(|tid| {
                let cache = Arc::clone(&cache);
                std::thread::spawn(move || {
                    for round in 0..40 {
                        let key = format!(".ext{}", (round + tid) % 4);
                        let size = 16 + ((round + tid) % 4) * 8;
                        let (retained, actual, len) = {
                            let mut guard = cache.write().unwrap();
                            guard.insert(key, icon(size));
                            let actual: usize =
                                guard.entries.values().map(IconEntryBytes::icon_bytes).sum();
                            (guard.retained_bytes(), actual, guard.entries.len())
                        };
                        assert_eq!(retained, actual);
                        assert!(retained <= 256);
                        assert!(len <= 16);
                    }
                })
            })
            .collect();
        for handle in handles {
            handle.join().unwrap();
        }
        let (retained, actual) = {
            let guard = cache.read().unwrap();
            let actual: usize = guard.entries.values().map(IconEntryBytes::icon_bytes).sum();
            (guard.retained_bytes(), actual)
        };
        assert_eq!(retained, actual);
    }

    #[test]
    // Intentionally panics while holding the write guard to poison the RwLock.
    #[allow(clippy::significant_drop_tightening)]
    fn poisoned_write_lock_recomputes_bytes_and_clears_poison() {
        let cache = Arc::new(RwLock::new(BoundedIconCache::new(8, 256)));
        let poison_handle = {
            let cache = Arc::clone(&cache);
            std::thread::spawn(move || {
                let mut guard = cache.write().unwrap();
                guard.insert(".txt".to_owned(), icon(24));
                // Simulate a panic mid-update that left `bytes` inconsistent.
                guard.bytes = 999;
                panic!("simulated panic while holding write lock");
            })
        };
        assert!(poison_handle.join().is_err());
        assert!(cache.is_poisoned());

        let (recovered_bytes, after_insert_bytes) = {
            let mut guard = lock_bounded_cache_write(&cache);
            let recovered = guard.retained_bytes();
            guard.insert(".md".to_owned(), icon(16));
            (recovered, guard.retained_bytes())
        };
        assert_eq!(recovered_bytes, 24);
        assert_eq!(after_insert_bytes, 40);
        assert!(!cache.is_poisoned());
        assert!(cache.write().is_ok());
    }

    #[test]
    fn detects_solid_opaque_plated_square_tile() {
        let size = 32usize;
        // Solid blue background (BGRA: 215, 120, 0, 255) with a white center glyph.
        let mut pixels = vec![0u8; size * size * 4];
        for y in 0..size {
            for x in 0..size {
                let idx = (y * size + x) * 4;
                if (10..22).contains(&x) && (10..22).contains(&y) {
                    pixels[idx..idx + 4].copy_from_slice(&[255, 255, 255, 255]);
                } else {
                    pixels[idx..idx + 4].copy_from_slice(&[215, 120, 0, 255]);
                }
            }
        }
        let plated = RawIcon {
            width: size as u32,
            height: size as u32,
            pixels: Arc::from(pixels.clone()),
        };
        assert!(is_plated_square_tile(&plated));

        // Making the outer border transparent makes it an unplated icon.
        for x in 0..size {
            pixels[x * 4 + 3] = 0;
        }
        let unplated = RawIcon {
            width: size as u32,
            height: size as u32,
            pixels: Arc::from(pixels),
        };
        assert!(!is_plated_square_tile(&unplated));
    }

    #[test]
    fn plated_detection_handles_normalized_padding_and_rejects_tiny_boxes() {
        let make_plate = |canvas: usize, start: usize, end: usize| -> RawIcon {
            let mut pixels = vec![0u8; canvas * canvas * 4];
            let glyph_pad = (end - start) / 3;
            for y in start..end {
                for x in start..end {
                    let idx = (y * canvas + x) * 4;
                    let in_glyph = (start + glyph_pad..end - glyph_pad).contains(&x)
                        && (start + glyph_pad..end - glyph_pad).contains(&y);
                    let color = if in_glyph {
                        [255, 255, 255, 255]
                    } else {
                        [215, 120, 0, 255]
                    };
                    pixels[idx..idx + 4].copy_from_slice(&color);
                }
            }
            RawIcon {
                width: canvas as u32,
                height: canvas as u32,
                pixels: Arc::from(pixels),
            }
        };

        // Matches normalize_to_square_scaled(64, 86%): 55x55 plate at offset 4.
        let normalized_plate = make_plate(64, 4, 59);
        assert!(is_plated_square_tile(&normalized_plate));

        // Plates smaller than 16x16 must be rejected both by canvas and by bbox.
        let tiny_canvas = make_plate(15, 0, 15);
        assert!(!is_plated_square_tile(&tiny_canvas));
        let tiny_padded_box = make_plate(32, 9, 23);
        assert!(!is_plated_square_tile(&tiny_padded_box));
    }

    #[test]
    fn nested_mrt_unplated_directory_outranks_plated_scale_asset() {
        let tmp = std::env::temp_dir().join(format!(
            "ot_mrt_nested_{}",
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let plated = tmp.join("Assets").join("Square44x44Logo.scale-200.png");
        let nested_unplated = tmp
            .join("Assets")
            .join("contrast-standard")
            .join("targetsize-48_altform-unplated")
            .join("Square44x44Logo.png");
        let _ = fs::create_dir_all(nested_unplated.parent().unwrap());
        let _ = fs::write(&plated, b"");
        let _ = fs::write(&nested_unplated, b"");

        let ranked = collect_mrt_candidates_scored(&tmp, r"Assets\Square44x44Logo.png", 64);
        let _ = fs::remove_dir_all(&tmp);

        assert!(
            ranked
                .first()
                .is_some_and(|(rank, path)| rank.tier >= 3 && path == &nested_unplated),
            "expected nested unplated PNG to rank first, got {ranked:?}"
        );
    }

    #[test]
    fn manifest_executable_path_resolves_packaged_exe() {
        let tmp = std::env::temp_dir().join(format!(
            "ot_manifest_exe_{}",
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let exe_path = tmp.join("app").join("ChatGPT.exe");
        let _ = fs::create_dir_all(exe_path.parent().unwrap());
        let _ = fs::write(&exe_path, b"");

        let xml = r#"<Package><Applications><Application Id="App" Executable="app\ChatGPT.exe" /></Applications></Package>"#;
        let resolved = manifest_executable_path(xml, "App", &tmp);
        let _ = fs::remove_dir_all(&tmp);

        assert_eq!(resolved, Some(exe_path));
    }

    #[test]
    fn select_best_icon_frame_edge_prefers_largest_for_dock_sizes_and_hinted_for_small() {
        let frames = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256];
        // Dock sizes (> 32 px) prefer the largest native frame so Lanczos3 downscales once.
        assert_eq!(select_best_icon_frame_edge(&frames, 48), Some(256));
        assert_eq!(select_best_icon_frame_edge(&frames, 64), Some(256));
        assert_eq!(select_best_icon_frame_edge(&frames, 96), Some(256));
        assert_eq!(select_best_icon_frame_edge(&frames, 128), Some(256));
        assert_eq!(select_best_icon_frame_edge(&frames, 192), Some(256));
        assert_eq!(select_best_icon_frame_edge(&frames, 256), Some(256));

        // Legacy icons without a 256 px frame pick their native max instead of GDI upscaling.
        assert_eq!(select_best_icon_frame_edge(&[16, 32, 48], 96), Some(48));

        // Small UI sizes (<= 32 px) preserve hinted small frames.
        assert_eq!(select_best_icon_frame_edge(&frames, 16), Some(16));
        assert_eq!(select_best_icon_frame_edge(&frames, 20), Some(20));
        assert_eq!(select_best_icon_frame_edge(&frames, 32), Some(32));
        assert_eq!(select_best_icon_frame_edge(&[16, 48, 256], 24), Some(48));
        assert_eq!(select_best_icon_frame_edge(&[16], 32), Some(16));
        assert_eq!(select_best_icon_frame_edge(&[], 64), None);
    }

    #[test]
    fn parse_ico_and_group_icon_frame_edges_decode_zero_as_256() {
        // ICONDIR header (count = 2) + 2 x 16-byte entries (32x32 and 0x0 -> 256).
        let mut ico = vec![0u8; 6 + 2 * 16];
        ico[2] = 1; // type = ICON
        ico[4] = 2; // count = 2
        ico[6] = 32;
        ico[7] = 32;
        ico[22] = 0;
        ico[23] = 0;
        assert_eq!(parse_ico_frame_edges(&ico), vec![32, 256]);

        // GRPICONDIR header (count = 2) + 2 x 14-byte entries (48x48 and 0x0 -> 256).
        let mut grp = vec![0u8; 6 + 2 * 14];
        grp[2] = 1;
        grp[4] = 2;
        grp[6] = 48;
        grp[7] = 48;
        grp[20] = 0;
        grp[21] = 0;
        assert_eq!(parse_group_icon_frame_edges(&grp), vec![48, 256]);

        // Invalid header returns empty.
        assert_eq!(parse_ico_frame_edges(&[0, 0, 2, 0, 1, 0]).len(), 0);
    }

    #[test]
    fn embedded_opentaskbar_ico_contains_all_expected_crisp_frames() {
        let ico_path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("opentaskbar-app")
            .join("resources")
            .join("OpenTaskBar.ico");
        let bytes = fs::read(&ico_path).expect("read OpenTaskBar.ico");
        let edges = parse_ico_frame_edges(&bytes);
        assert_eq!(edges, vec![16, 20, 24, 32, 40, 48, 64, 96, 128, 256]);
        let ico_str = ico_path.to_string_lossy();
        for target in [64u32, 96, 128, 256] {
            let extracted = extract_private_icon(&ico_str, target)
                .unwrap_or_else(|| panic!("extract OpenTaskBar.ico at {target}px"));
            assert_eq!((extracted.width, extracted.height), (target, target));
        }
    }
}
