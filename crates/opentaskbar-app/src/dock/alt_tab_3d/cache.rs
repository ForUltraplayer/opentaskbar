//! In-memory warm preview cache and pre-show readiness logic for the 3D window switcher.
//!
//! Previews stay strictly in RAM (never persisted to disk), are bounded by both entry count
//! and total byte budget, and are released immediately under memory pressure or when their
//! owning window changes, closes, or becomes ineligible for capture.
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Maximum number of cached window previews kept in memory.
pub(super) const MAX_PREVIEW_ENTRIES: usize = 16;
/// Hard byte cap across all cached premultiplied BGRA preview buffers (8 MiB).
pub(super) const MAX_CACHE_BYTES: usize = 8 * 1024 * 1024;
/// Maximum downscaled preview width stored in the warm cache.
pub(super) const MAX_CACHE_WIDTH: u32 = 448;
/// Maximum downscaled preview height stored in the warm cache.
pub(super) const MAX_CACHE_HEIGHT: u32 = 252;
/// Age after which an untouched cached preview is treated as stale.
pub(super) const PREVIEW_TTL: Duration = Duration::from_secs(300);
/// System memory load percentage at or above which the preview cache is released.
pub(super) const LOW_MEMORY_LOAD_PCT: u32 = 85;
/// Available physical RAM floor below which the preview cache is released (512 MiB).
pub(super) const MIN_AVAIL_PHYS_BYTES: u64 = 512 * 1024 * 1024;
/// Maximum pre-show wait for cold captures before revealing the switcher (1 frame at 60 Hz).
pub(super) const PRE_SHOW_WAIT: Duration = Duration::from_millis(16);
/// Timer granularity slack so a single 15.6 ms system timer tick does not spill to 31 ms.
pub(super) const PRE_SHOW_TIMER_SLACK: Duration = Duration::from_millis(2);

/// Unique window identity pairing handle and process ID so recycled handles never collide.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct PreviewKey {
    pub hwnd: usize,
    pub pid: u32,
}

impl PreviewKey {
    pub const fn new(hwnd: usize, pid: u32) -> Self {
        Self { hwnd, pid }
    }
}

/// Compact premultiplied BGRA8 snapshot held purely in RAM.
#[derive(Clone, Debug)]
pub(super) struct CachedPreview {
    pub width: u32,
    pub height: u32,
    pub bgra: Arc<[u8]>,
    pub source_size: Option<(u32, u32)>,
    pub captured_at: Instant,
    last_used_seq: u64,
}

impl CachedPreview {
    pub fn byte_len(&self) -> usize {
        self.bgra.len()
    }
}

/// Computes bounded cache bitmap dimensions preserving the source window's aspect ratio.
pub(super) fn cache_dimensions(source_w: f32, source_h: f32) -> Option<(u32, u32)> {
    if !source_w.is_finite() || !source_h.is_finite() || source_w <= 0.0 || source_h <= 0.0 {
        return None;
    }
    let scale = (MAX_CACHE_WIDTH as f32 / source_w)
        .min(MAX_CACHE_HEIGHT as f32 / source_h)
        .min(1.0);
    let w = ((source_w * scale).round() as u32).clamp(2, MAX_CACHE_WIDTH);
    let h = ((source_h * scale).round() as u32).clamp(2, MAX_CACHE_HEIGHT);
    Some((w, h))
}

/// Returns `true` when a cached preview's source geometry still closely matches the
/// window's current geometry (or either side is unknown, such as a minimized window).
pub(super) fn dimensions_compatible(
    cached: Option<(u32, u32)>,
    current: Option<(u32, u32)>,
) -> bool {
    let (Some((cw, ch)), Some((nw, nh))) = (cached, current) else {
        return true;
    };
    if cw == 0 || ch == 0 || nw == 0 || nh == 0 {
        return false;
    }
    let cached_aspect = cw as f32 / ch as f32;
    let current_aspect = nw as f32 / nh as f32;
    let aspect_ratio = (cached_aspect / current_aspect).max(current_aspect / cached_aspect);
    if aspect_ratio > 1.25 {
        return false;
    }
    let width_ratio = (cw as f32 / nw as f32).max(nw as f32 / cw as f32);
    let height_ratio = (ch as f32 / nh as f32).max(nh as f32 / ch as f32);
    width_ratio <= 1.5 && height_ratio <= 1.5
}

/// Samples a uniform grid over a premultiplied BGRA8 buffer to reject blank or
/// capture-excluded frames without scanning every pixel.
pub(super) fn has_non_blank_content(width: u32, height: u32, bgra: &[u8]) -> bool {
    let Some(expected) = (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))
    else {
        return false;
    };
    if expected == 0 || bgra.len() < expected {
        return false;
    }
    let cols = width.min(12) as usize;
    let rows = height.min(8) as usize;
    let w = width as usize;
    let h = height as usize;
    for ry in 0..rows {
        let y = (ry * h + h / 2) / rows;
        for cx in 0..cols {
            let x = (cx * w + w / 2) / cols;
            let offset = (y * w + x) * 4;
            let px = &bgra[offset..offset + 4];
            if px[3] > 0 && (px[0] > 2 || px[1] > 2 || px[2] > 2) {
                return true;
            }
        }
    }
    false
}

/// Bounded LRU in-memory preview cache.
pub(super) struct PreviewCache {
    entries: HashMap<PreviewKey, CachedPreview>,
    total_bytes: usize,
    seq: u64,
    max_entries: usize,
    max_bytes: usize,
    ttl: Duration,
}

impl PreviewCache {
    pub fn new() -> Self {
        Self::with_limits(MAX_PREVIEW_ENTRIES, MAX_CACHE_BYTES, PREVIEW_TTL)
    }

    pub fn with_limits(max_entries: usize, max_bytes: usize, ttl: Duration) -> Self {
        Self {
            entries: HashMap::new(),
            total_bytes: 0,
            seq: 0,
            max_entries,
            max_bytes,
            ttl,
        }
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    pub fn total_bytes(&self) -> usize {
        self.total_bytes
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.total_bytes = 0;
    }

    pub fn remove(&mut self, key: PreviewKey) {
        if let Some(removed) = self.entries.remove(&key) {
            self.total_bytes = self.total_bytes.saturating_sub(removed.byte_len());
        }
    }

    /// Evicts closed or expired windows so RAM stays proportional to live windows.
    pub fn prune_to_live(&mut self, live_keys: &HashSet<PreviewKey>, now: Instant) {
        let ttl = self.ttl;
        let mut kept_bytes = 0usize;
        self.entries.retain(|key, entry| {
            let alive =
                live_keys.contains(key) && now.saturating_duration_since(entry.captured_at) <= ttl;
            if alive {
                kept_bytes = kept_bytes.saturating_add(entry.byte_len());
            }
            alive
        });
        self.total_bytes = kept_bytes;
    }

    /// Clears the cache and reports `true` when system memory is under pressure.
    pub fn handle_memory_pressure(&mut self, memory_load_pct: u32, avail_phys_bytes: u64) -> bool {
        let under_pressure =
            memory_load_pct >= LOW_MEMORY_LOAD_PCT || avail_phys_bytes < MIN_AVAIL_PHYS_BYTES;
        if under_pressure {
            self.clear();
        }
        under_pressure
    }

    /// Inserts or updates a window preview, enforcing count and byte budgets via LRU eviction.
    pub fn insert(
        &mut self,
        key: PreviewKey,
        width: u32,
        height: u32,
        bgra: Vec<u8>,
        source_size: Option<(u32, u32)>,
        now: Instant,
    ) -> bool {
        if key.hwnd == 0 || width == 0 || height == 0 || self.max_entries == 0 {
            return false;
        }
        let Some(expected_len) = (width as usize)
            .checked_mul(height as usize)
            .and_then(|px| px.checked_mul(4))
        else {
            return false;
        };
        if bgra.len() != expected_len || expected_len > self.max_bytes {
            return false;
        }

        self.remove(key);
        self.evict_expired(now);

        while self.entries.len() >= self.max_entries
            || self.total_bytes.saturating_add(expected_len) > self.max_bytes
        {
            let Some(&victim) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.last_used_seq)
                .map(|(k, _)| k)
            else {
                break;
            };
            self.remove(victim);
        }

        self.seq = self.seq.wrapping_add(1);
        let entry = CachedPreview {
            width,
            height,
            bgra: Arc::from(bgra),
            source_size,
            captured_at: now,
            last_used_seq: self.seq,
        };
        self.total_bytes = self.total_bytes.saturating_add(expected_len);
        self.entries.insert(key, entry);
        true
    }

    /// Looks up a warm preview if it is unexpired and dimensionally compatible with the
    /// window's current geometry. Stale or resized entries are evicted on lookup.
    pub fn get(
        &mut self,
        key: PreviewKey,
        current_source_size: Option<(u32, u32)>,
        now: Instant,
    ) -> Option<CachedPreview> {
        let is_valid = self.entries.get(&key).is_some_and(|entry| {
            now.saturating_duration_since(entry.captured_at) <= self.ttl
                && dimensions_compatible(entry.source_size, current_source_size)
        });
        if !is_valid {
            self.remove(key);
            return None;
        }
        self.seq = self.seq.wrapping_add(1);
        let seq = self.seq;
        let entry = self.entries.get_mut(&key)?;
        entry.last_used_seq = seq;
        Some(entry.clone())
    }

    fn evict_expired(&mut self, now: Instant) {
        let ttl = self.ttl;
        let mut kept_bytes = 0usize;
        self.entries.retain(|_, entry| {
            let fresh = now.saturating_duration_since(entry.captured_at) <= ttl;
            if fresh {
                kept_bytes = kept_bytes.saturating_add(entry.byte_len());
            }
            fresh
        });
        self.total_bytes = kept_bytes;
    }
}

/// Snapshot of how many prioritized visible cards have a preview or settled fallback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ReadinessSnapshot {
    pub selected_ready: bool,
    pub visible_expected: usize,
    pub visible_ready: usize,
}

impl ReadinessSnapshot {
    pub const fn all_ready(self) -> bool {
        self.selected_ready && self.visible_ready >= self.visible_expected
    }
}

/// Decision made by the pre-show readiness gate before revealing the switcher window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RevealDecision {
    /// All prioritized visible cards already have previews or settled fallbacks.
    RevealReady,
    /// Bounded wait elapsed; reveal now and cross-fade remaining cold cards as frames arrive.
    RevealTimeout,
    /// Still within the bounded pre-show wait window; keep popup hidden.
    Wait,
}

/// Evaluates whether the switcher should be revealed now or continue waiting for initial frames.
pub(super) fn evaluate_reveal(
    snapshot: ReadinessSnapshot,
    elapsed: Duration,
    max_wait: Duration,
) -> RevealDecision {
    if snapshot.all_ready() {
        RevealDecision::RevealReady
    } else if elapsed >= max_wait {
        RevealDecision::RevealTimeout
    } else {
        RevealDecision::Wait
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid_bgra(width: u32, height: u32, pixel: [u8; 4]) -> Vec<u8> {
        let count = (width as usize) * (height as usize);
        let mut buf = Vec::with_capacity(count * 4);
        for _ in 0..count {
            buf.extend_from_slice(&pixel);
        }
        buf
    }

    #[test]
    fn cache_evicts_least_recently_used_entry_when_entry_cap_hit() {
        let now = Instant::now();
        let mut cache = PreviewCache::with_limits(2, 1024, Duration::from_secs(60));
        let k1 = PreviewKey::new(1, 100);
        let k2 = PreviewKey::new(2, 100);
        let k3 = PreviewKey::new(3, 100);

        assert!(cache.insert(k1, 4, 4, solid_bgra(4, 4, [10, 20, 30, 255]), None, now));
        assert!(cache.insert(k2, 4, 4, solid_bgra(4, 4, [40, 50, 60, 255]), None, now));
        // Touch k1 so k2 becomes the least recently used entry.
        assert!(cache.get(k1, None, now).is_some());
        assert!(cache.insert(k3, 4, 4, solid_bgra(4, 4, [70, 80, 90, 255]), None, now));

        assert_eq!(cache.len(), 2);
        assert!(cache.get(k1, None, now).is_some());
        assert!(cache.get(k2, None, now).is_none());
        assert!(cache.get(k3, None, now).is_some());
    }

    #[test]
    fn cache_enforces_byte_budget_and_rejects_invalid_inserts() {
        let now = Instant::now();
        // Each 4x4 BGRA preview is 64 bytes; cap at 128 bytes (2 entries).
        let mut cache = PreviewCache::with_limits(8, 128, Duration::from_secs(60));
        let k1 = PreviewKey::new(1, 10);
        let k2 = PreviewKey::new(2, 10);
        let k3 = PreviewKey::new(3, 10);

        // Desktop key (hwnd == 0), mismatched buffer, and oversized entry are rejected.
        assert!(!cache.insert(
            PreviewKey::new(0, 0),
            4,
            4,
            solid_bgra(4, 4, [1, 2, 3, 255]),
            None,
            now
        ));
        assert!(!cache.insert(k1, 4, 4, vec![0; 12], None, now));
        assert!(!cache.insert(k1, 8, 8, solid_bgra(8, 8, [1, 2, 3, 255]), None, now));
        assert_eq!(cache.len(), 0);
        assert_eq!(cache.total_bytes(), 0);

        assert!(cache.insert(k1, 4, 4, solid_bgra(4, 4, [1, 2, 3, 255]), None, now));
        assert!(cache.insert(k2, 4, 4, solid_bgra(4, 4, [4, 5, 6, 255]), None, now));
        assert_eq!(cache.total_bytes(), 128);

        // Inserting a third 64-byte preview evicts k1 so total_bytes stays within 128.
        assert!(cache.insert(k3, 4, 4, solid_bgra(4, 4, [7, 8, 9, 255]), None, now));
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.total_bytes(), 128);
        assert!(cache.get(k1, None, now).is_none());
    }

    #[test]
    fn cache_invalidates_on_ttl_pid_change_resize_and_prune() {
        let start = Instant::now();
        let mut cache = PreviewCache::with_limits(4, 4096, Duration::from_secs(30));
        let k1 = PreviewKey::new(100, 10);
        let k1_reused_pid = PreviewKey::new(100, 20);
        let k2 = PreviewKey::new(200, 10);

        assert!(cache.insert(
            k1,
            4,
            4,
            solid_bgra(4, 4, [10, 20, 30, 255]),
            Some((1200, 800)),
            start
        ));
        assert!(cache.insert(
            k2,
            4,
            4,
            solid_bgra(4, 4, [10, 20, 30, 255]),
            Some((1200, 800)),
            start
        ));

        // Recycled HWND with a different PID never gets the old window's preview.
        assert!(cache.get(k1_reused_pid, Some((1200, 800)), start).is_none());
        // Minor resize stays valid; minimized (None) stays valid.
        assert!(cache.get(k1, Some((1260, 820)), start).is_some());
        assert!(cache.get(k1, None, start).is_some());
        // Major aspect-ratio change invalidates and evicts the cached preview.
        assert!(cache.get(k1, Some((500, 1000)), start).is_none());
        assert_eq!(cache.len(), 1);

        // TTL expiry invalidates k2.
        let expired = start + Duration::from_secs(31);
        assert!(cache.get(k2, Some((1200, 800)), expired).is_none());
        assert_eq!(cache.len(), 0);
        assert_eq!(cache.total_bytes(), 0);

        // Pruning drops closed windows while keeping live ones.
        assert!(cache.insert(k1, 4, 4, solid_bgra(4, 4, [1, 1, 1, 255]), None, start));
        assert!(cache.insert(k2, 4, 4, solid_bgra(4, 4, [2, 2, 2, 255]), None, start));
        let mut live = HashSet::new();
        live.insert(k2);
        cache.prune_to_live(&live, start);
        assert_eq!(cache.len(), 1);
        assert!(cache.get(k1, None, start).is_none());
        assert!(cache.get(k2, None, start).is_some());
    }

    #[test]
    fn cache_clears_under_memory_pressure() {
        let now = Instant::now();
        let mut cache = PreviewCache::new();
        let key = PreviewKey::new(42, 7);
        assert!(cache.insert(key, 8, 8, solid_bgra(8, 8, [5, 6, 7, 255]), None, now));
        assert_eq!(cache.len(), 1);

        // Healthy memory keeps the cache intact.
        assert!(!cache.handle_memory_pressure(60, 4 * 1024 * 1024 * 1024));
        assert_eq!(cache.len(), 1);

        // High memory load clears the cache.
        assert!(cache.handle_memory_pressure(LOW_MEMORY_LOAD_PCT, 4 * 1024 * 1024 * 1024));
        assert_eq!(cache.len(), 0);
        assert_eq!(cache.total_bytes(), 0);

        // Low available physical memory also clears the cache.
        assert!(cache.insert(key, 8, 8, solid_bgra(8, 8, [5, 6, 7, 255]), None, now));
        assert!(cache.handle_memory_pressure(50, MIN_AVAIL_PHYS_BYTES - 1));
        assert_eq!(cache.len(), 0);
    }

    #[test]
    fn cache_dimensions_preserve_aspect_and_bound_size() {
        assert_eq!(cache_dimensions(1920.0, 1080.0), Some((448, 252)));
        assert_eq!(cache_dimensions(320.0, 200.0), Some((320, 200)));
        assert_eq!(cache_dimensions(1000.0, 2000.0), Some((126, 252)));
        assert_eq!(cache_dimensions(0.0, 100.0), None);
        assert_eq!(cache_dimensions(f32::NAN, 100.0), None);
    }

    #[test]
    fn non_blank_probe_distinguishes_blank_and_visible_frames() {
        let blank = solid_bgra(16, 16, [0, 0, 0, 255]);
        assert!(!has_non_blank_content(16, 16, &blank));

        let transparent = solid_bgra(16, 16, [255, 255, 255, 0]);
        assert!(!has_non_blank_content(16, 16, &transparent));

        let visible = solid_bgra(16, 16, [30, 40, 50, 255]);
        assert!(has_non_blank_content(16, 16, &visible));

        assert!(!has_non_blank_content(16, 16, &[255; 8]));
    }

    #[test]
    fn reveal_gate_reveals_immediately_when_ready_and_bounds_cold_waits() {
        let max_wait = PRE_SHOW_WAIT;

        // Warm cache hit: all visible cards ready at t = 0 -> reveal immediately.
        let warm = ReadinessSnapshot {
            selected_ready: true,
            visible_expected: 7,
            visible_ready: 7,
        };
        assert_eq!(
            evaluate_reveal(warm, Duration::ZERO, max_wait),
            RevealDecision::RevealReady
        );

        // Cold start: wait while within budget.
        let cold = ReadinessSnapshot {
            selected_ready: false,
            visible_expected: 7,
            visible_ready: 0,
        };
        assert_eq!(
            evaluate_reveal(cold, Duration::from_millis(8), max_wait),
            RevealDecision::Wait
        );

        // Selected ready but side cards still arriving within budget -> keep waiting briefly.
        let partial = ReadinessSnapshot {
            selected_ready: true,
            visible_expected: 7,
            visible_ready: 4,
        };
        assert_eq!(
            evaluate_reveal(partial, Duration::from_millis(10), max_wait),
            RevealDecision::Wait
        );

        // Hard cap reached -> reveal even if some cold cards are still pending.
        assert_eq!(
            evaluate_reveal(partial, max_wait, max_wait),
            RevealDecision::RevealTimeout
        );
        assert_eq!(
            evaluate_reveal(cold, max_wait + Duration::from_millis(2), max_wait),
            RevealDecision::RevealTimeout
        );

        // Non-capture styles (0 expected, selected ready) always reveal immediately.
        let non_capture = ReadinessSnapshot {
            selected_ready: true,
            visible_expected: 0,
            visible_ready: 0,
        };
        assert_eq!(
            evaluate_reveal(non_capture, Duration::ZERO, max_wait),
            RevealDecision::RevealReady
        );
    }
}
