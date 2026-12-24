//! Baked icon look filters for dock app icons.
//!
//! Each look is baked once on a worker thread for a given `(art, look, edge)`
//! combination and held in a bounded in-memory LRU cache. Nothing is written to
//! disk and nothing runs per frame: the UI thread only performs a cheap cache
//! lookup via [`baked`] and falls back to the original icon until [`bake`]
//! finishes.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use opentaskbar_core::settings::IconStyle;

use crate::icon_cache::RawIcon;

const MAX_EDGE_PX: u32 = 512;
const MAX_CACHE_ENTRIES: usize = 160;
const MAX_CACHE_BYTES: usize = 8 * 1024 * 1024;
const TILE_COVERAGE: f32 = 0.92;

/// Resolved icon look paired with the dock tone when the style depends on it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct IconLook {
    style: IconStyle,
    dark: bool,
}

impl IconLook {
    /// Builds a canonical look. `IconStyle::Unknown` resolves to `Original`,
    /// and `dark` is normalised to `false` for looks that ignore dock tone.
    #[must_use]
    pub const fn new(style: IconStyle, dock_is_dark: bool) -> Self {
        let style = style.resolved();
        let dark = match style {
            IconStyle::Monochrome
            | IconStyle::FrostedGlass
            | IconStyle::LiquidGlass
            | IconStyle::MinimalLine => dock_is_dark,
            IconStyle::Original
            | IconStyle::Neon
            | IconStyle::Round
            | IconStyle::Squircle
            | IconStyle::Unknown => false,
        };
        Self { style, dark }
    }

    /// Returns the resolved [`IconStyle`].
    #[must_use]
    pub const fn style(self) -> IconStyle {
        self.style
    }

    /// Returns `true` when no pixel filter should be applied.
    #[must_use]
    pub const fn is_original(self) -> bool {
        matches!(self.style, IconStyle::Original)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct CacheKey {
    pixel_hash: u64,
    source_width: u32,
    edge: u32,
    look: IconLook,
}

struct CacheEntry {
    /// `None` remembers artwork that cannot be restyled.
    icon: Option<RawIcon>,
    last_used: u64,
}

struct BakeCache {
    entries: HashMap<CacheKey, CacheEntry>,
    bytes: usize,
    tick: u64,
    max_entries: usize,
    max_bytes: usize,
}

impl BakeCache {
    fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            entries: HashMap::with_capacity(max_entries.min(32)),
            bytes: 0,
            tick: 0,
            max_entries,
            max_bytes,
        }
    }

    fn get(&mut self, key: CacheKey) -> Option<&CacheEntry> {
        let entry = self.entries.get_mut(&key)?;
        self.tick = self.tick.wrapping_add(1);
        entry.last_used = self.tick;
        Some(entry)
    }

    fn evict_oldest(&mut self) -> bool {
        let Some(oldest) = self
            .entries
            .iter()
            .min_by_key(|(_, entry)| entry.last_used)
            .map(|(key, _)| *key)
        else {
            return false;
        };
        if let Some(entry) = self.entries.remove(&oldest)
            && let Some(icon) = entry.icon
        {
            self.bytes = self.bytes.saturating_sub(icon.pixels.len());
        }
        true
    }

    fn insert(&mut self, key: CacheKey, icon: Option<RawIcon>) {
        let size = icon.as_ref().map_or(0, |raw| raw.pixels.len());
        if self.max_entries == 0 || size > self.max_bytes {
            return;
        }
        if let Some(previous) = self.entries.remove(&key)
            && let Some(prev_icon) = previous.icon
        {
            self.bytes = self.bytes.saturating_sub(prev_icon.pixels.len());
        }
        while self.entries.len() >= self.max_entries
            || self.bytes.saturating_add(size) > self.max_bytes
        {
            if !self.evict_oldest() {
                break;
            }
        }
        self.tick = self.tick.wrapping_add(1);
        self.bytes += size;
        self.entries.insert(
            key,
            CacheEntry {
                icon,
                last_used: self.tick,
            },
        );
    }
}

static BAKE_CACHE: LazyLock<Mutex<BakeCache>> =
    LazyLock::new(|| Mutex::new(BakeCache::new(MAX_CACHE_ENTRIES, MAX_CACHE_BYTES)));

fn hash_pixels(pixels: &[u8]) -> u64 {
    const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut hash = FNV_OFFSET;
    let (chunks, remainder) = pixels.as_chunks::<8>();
    for chunk in chunks {
        hash ^= u64::from_le_bytes(*chunk);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    if !remainder.is_empty() {
        let mut tail = [0u8; 8];
        tail[..remainder.len()].copy_from_slice(remainder);
        hash ^= u64::from_le_bytes(tail);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

fn validate_and_key(icon: &RawIcon, look: IconLook, edge_px: u32) -> Option<(CacheKey, u32)> {
    if look.is_original() {
        return None;
    }
    if icon.width == 0 || icon.width != icon.height || icon.width > MAX_EDGE_PX {
        return None;
    }
    let expected = (icon.width as usize)
        .checked_mul(icon.height as usize)?
        .checked_mul(4)?;
    if icon.pixels.len() != expected {
        return None;
    }
    let edge = icon.width.max(edge_px.min(MAX_EDGE_PX));
    let key = CacheKey {
        pixel_hash: hash_pixels(&icon.pixels),
        source_width: icon.width,
        edge,
        look,
    };
    Some((key, edge))
}

/// Cache lookup only, cheap enough for the UI thread.
#[must_use]
pub fn baked(icon: &RawIcon, look: IconLook, edge_px: u32) -> Option<RawIcon> {
    let (key, _) = validate_and_key(icon, look, edge_px)?;
    let mut cache = BAKE_CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    cache.get(key).and_then(|entry| entry.icon.clone())
}

/// Bakes (or returns the cached bake). Worker threads only.
/// Returns `None` for `Original` or unusable art.
#[must_use]
pub fn bake(icon: &RawIcon, look: IconLook, edge_px: u32) -> Option<RawIcon> {
    let (key, edge) = validate_and_key(icon, look, edge_px)?;
    {
        let mut cache = BAKE_CACHE.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(entry) = cache.get(key) {
            return entry.icon.clone();
        }
    }
    let result = render_look(icon, look, edge);
    let mut cache = BAKE_CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    cache.insert(key, result.clone());
    result
}

/// Small built-in artwork for previews when no app icon is available.
#[must_use]
pub fn sample_icon(edge_px: u32) -> RawIcon {
    let edge = edge_px.clamp(1, MAX_EDGE_PX);
    let s = edge as usize;
    let sf = s as f32;
    let mut out = Plane::new(s);

    // Rounded tile with a vertical blue-to-indigo gradient and a centered white mark.
    let tile_half = 0.42 * sf;
    let tile_radius = 0.12 * sf;
    let mark_r = 0.21 * sf;
    let mark_inner = 0.095 * sf;
    let top_col = [0.24, 0.56, 0.98];
    let bot_col = [0.16, 0.30, 0.78];

    for y in 0..s {
        let py = y as f32 + 0.5 - sf * 0.5;
        let v = y as f32 / sf;
        let bg = mix3(top_col, bot_col, v);
        for x in 0..s {
            let px = x as f32 + 0.5 - sf * 0.5;
            let qx = (px.abs() - (tile_half - tile_radius)).max(0.0);
            let qy = (py.abs() - (tile_half - tile_radius)).max(0.0);
            let tile_sd = qx.hypot(qy) - tile_radius;
            let tile_cov = sat(0.5 - tile_sd);
            if tile_cov <= 0.0 {
                continue;
            }
            let idx = (y * s + x) * 4;
            over(&mut out, idx, bg, tile_cov);

            // White rounded diamond ring mark.
            let d_outer = (px.abs() + py.abs()) * std::f32::consts::FRAC_1_SQRT_2 - mark_r;
            let d_inner = mark_inner - px.hypot(py);
            let mark_sd = d_outer.max(d_inner);
            let mark_cov = sat(0.5 - mark_sd) * tile_cov;
            if mark_cov > 0.0 {
                over(&mut out, idx, [0.97, 0.98, 1.0], mark_cov);
            }
        }
    }

    RawIcon {
        width: edge,
        height: edge,
        pixels: Arc::from(to_bgra(&out)),
    }
}

fn render_look(icon: &RawIcon, look: IconLook, edge: u32) -> Option<RawIcon> {
    if !icon.pixels.as_chunks::<4>().0.iter().any(|p| p[3] != 0) {
        return None;
    }
    let src_s = icon.width as usize;
    let dst_s = edge as usize;
    let raw_art = from_bgra(&icon.pixels, src_s);
    let art = if dst_s > src_s {
        let src_rect = Rect {
            x: 0.0,
            y: 0.0,
            w: src_s as f32,
            h: src_s as f32,
        };
        let dst_rect = Rect {
            x: 0.0,
            y: 0.0,
            w: dst_s as f32,
            h: dst_s as f32,
        };
        place(&raw_art, src_rect, dst_rect, dst_s)
    } else {
        raw_art
    };

    let info = analyse(&art)?;
    let out = match look.style {
        IconStyle::Original | IconStyle::Unknown => return None,
        IconStyle::Monochrome => monochrome(&art, look.dark),
        IconStyle::FrostedGlass => frosted(&art, &info, look.dark),
        IconStyle::LiquidGlass => liquid(&art, &info, look.dark),
        IconStyle::Neon => neon(&art, &info),
        IconStyle::Round => masked(&art, &info, 0.47, 2.0, 0.6, false),
        IconStyle::Squircle => masked(&art, &info, 0.46, 5.0, 0.66, true),
        IconStyle::MinimalLine => minimal_line(&art, &info, look.dark),
    };

    Some(RawIcon {
        width: edge,
        height: edge,
        pixels: Arc::from(to_bgra(&out)),
    })
}

// ---- scalar & colour helpers ------------------------------------------------------------

#[inline]
fn clamp(v: f32, lo: f32, hi: f32) -> f32 {
    v.max(lo).min(hi)
}

#[inline]
fn sat(v: f32) -> f32 {
    clamp(v, 0.0, 1.0)
}

#[inline]
fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[inline]
fn step(lo: f32, hi: f32, v: f32) -> f32 {
    let span = hi - lo;
    if span.abs() < 1e-12 {
        return if v >= hi { 1.0 } else { 0.0 };
    }
    let t = sat((v - lo) / span);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn mix3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [mix(a[0], b[0], t), mix(a[1], b[1], t), mix(a[2], b[2], t)]
}

#[inline]
fn luma(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

#[inline]
fn lin(v: f32) -> f32 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

#[inline]
fn lin_luma(c: [f32; 3]) -> f32 {
    0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2])
}

#[inline]
fn sign(v: f32) -> f32 {
    if v > 0.0 {
        1.0
    } else if v < 0.0 {
        -1.0
    } else {
        0.0
    }
}

#[inline]
fn hypot3(a: f32, b: f32, c: f32) -> f32 {
    (a * a + b * b + c * c).sqrt()
}

// ---- planes: premultiplied RGBA ---------------------------------------------------------

struct Plane {
    s: usize,
    px: Vec<f32>,
}

impl Plane {
    fn new(s: usize) -> Self {
        Self {
            s,
            px: vec![0.0; s * s * 4],
        }
    }
}

#[derive(Clone, Copy)]
struct Rect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

#[derive(Clone, Copy)]
struct BoxBounds {
    l: usize,
    t: usize,
    r: usize,
    b: usize,
}

impl BoxBounds {
    fn rect(self) -> Rect {
        Rect {
            x: self.l as f32,
            y: self.t as f32,
            w: (self.r - self.l) as f32,
            h: (self.b - self.t) as f32,
        }
    }
}

fn from_bgra(bytes: &[u8], s: usize) -> Plane {
    let mut p = Plane::new(s);
    for (src, dst) in bytes
        .as_chunks::<4>()
        .0
        .iter()
        .zip(p.px.as_chunks_mut::<4>().0)
    {
        let a = f32::from(src[3]) / 255.0;
        dst[0] = (f32::from(src[2]) / 255.0) * a;
        dst[1] = (f32::from(src[1]) / 255.0) * a;
        dst[2] = (f32::from(src[0]) / 255.0) * a;
        dst[3] = a;
    }
    p
}

fn to_bgra(p: &Plane) -> Vec<u8> {
    let mut out = vec![0u8; p.px.len()];
    for (src, dst) in
        p.px.as_chunks::<4>()
            .0
            .iter()
            .zip(out.as_chunks_mut::<4>().0)
    {
        let a = sat(src[3]);
        if a < 0.5 / 255.0 {
            continue;
        }
        let inv_a = 1.0 / a;
        dst[0] = (sat(src[2] * inv_a) * 255.0).round() as u8;
        dst[1] = (sat(src[1] * inv_a) * 255.0).round() as u8;
        dst[2] = (sat(src[0] * inv_a) * 255.0).round() as u8;
        dst[3] = (a * 255.0).round() as u8;
    }
    out
}

#[inline]
fn cubic(x: f32) -> f32 {
    let x = x.abs();
    if x < 1.0 {
        1.5 * x * x * x - 2.5 * x * x + 1.0
    } else if x < 2.0 {
        -0.5 * x * x * x + 2.5 * x * x - 4.0 * x + 2.0
    } else {
        0.0
    }
}

struct ResampleTaps {
    /// For each destination index: `(k_start, weights_offset, weights_len)`.
    spans: Vec<(usize, usize, usize)>,
    weights: Vec<f32>,
}

fn build_taps(
    src_len: usize,
    dst_len: usize,
    f0: f32,
    f_len: f32,
    t0: f32,
    t_len: f32,
) -> ResampleTaps {
    let mut spans = Vec::with_capacity(dst_len);
    let mut weights = Vec::with_capacity(dst_len * 6);
    if t_len.abs() < 1e-9 || src_len == 0 {
        spans.resize(dst_len, (0, 0, 0));
        return ResampleTaps { spans, weights };
    }
    let scale = f_len / t_len;
    let width = scale.max(1.0);
    let src_limit = src_len as isize;
    let mut raw = Vec::new();
    for d in 0..dst_len {
        let centre = f0 + (d as f32 + 0.5 - t0) * scale - 0.5;
        let lo = (centre - 2.0 * width).ceil() as isize;
        let hi = (centre + 2.0 * width).floor() as isize;
        raw.clear();
        let mut sum = 0.0_f32;
        for k in lo..=hi {
            let v = cubic((k as f32 - centre) / width);
            raw.push(v);
            sum += v;
        }
        let w_offset = weights.len();
        let mut k_start = 0usize;
        let mut count = 0usize;
        if sum.abs() > 1e-9 {
            let inv_sum = 1.0 / sum;
            for (idx, &v) in raw.iter().enumerate() {
                let k = lo + idx as isize;
                if k < 0 || k >= src_limit {
                    continue;
                }
                if count == 0 {
                    k_start = k as usize;
                }
                weights.push(v * inv_sum);
                count += 1;
            }
        }
        spans.push((k_start, w_offset, count));
    }
    ResampleTaps { spans, weights }
}

/// Separable resample of `src` so that `from` maps onto `to`; outside is clear.
fn place(src: &Plane, from: Rect, to: Rect, size: usize) -> Plane {
    let s = src.s;
    if s == 0 || size == 0 || to.w.abs() < 1e-9 || to.h.abs() < 1e-9 {
        return Plane::new(size);
    }
    let x_taps = build_taps(s, size, from.x, from.w, to.x, to.w);
    let y_taps = build_taps(s, size, from.y, from.h, to.y, to.h);

    // `tmp` is `size` wide and `s` tall.
    let mut tmp = vec![0.0_f32; size * s * 4];
    let src_px = src.px.as_chunks::<4>().0;
    let tmp_px = tmp.as_chunks_mut::<4>().0;
    for y in 0..s {
        let src_row = &src_px[y * s..(y + 1) * s];
        let tmp_row = &mut tmp_px[y * size..(y + 1) * size];
        for (x, dst) in tmp_row.iter_mut().enumerate() {
            let (k_start, w_off, w_len) = x_taps.spans[x];
            let mut acc = [0.0_f32; 4];
            let w_slice = &x_taps.weights[w_off..w_off + w_len];
            let s_slice = &src_row[k_start..k_start + w_len];
            for (px, &w) in s_slice.iter().zip(w_slice) {
                acc[0] += px[0] * w;
                acc[1] += px[1] * w;
                acc[2] += px[2] * w;
                acc[3] += px[3] * w;
            }
            *dst = acc;
        }
    }

    let mut out = Plane::new(size);
    let tmp_ro = tmp.as_chunks::<4>().0;
    let out_px = out.px.as_chunks_mut::<4>().0;
    for y in 0..size {
        let (k_start, w_off, w_len) = y_taps.spans[y];
        let w_slice = &y_taps.weights[w_off..w_off + w_len];
        let out_row = &mut out_px[y * size..(y + 1) * size];
        for (x, dst) in out_row.iter_mut().enumerate() {
            let mut acc = [0.0_f32; 4];
            for (offset, &w) in w_slice.iter().enumerate() {
                let px = tmp_ro[(k_start + offset) * size + x];
                acc[0] += px[0] * w;
                acc[1] += px[1] * w;
                acc[2] += px[2] * w;
                acc[3] += px[3] * w;
            }
            let a = sat(acc[3]);
            *dst = [
                clamp(acc[0], 0.0, a),
                clamp(acc[1], 0.0, a),
                clamp(acc[2], 0.0, a),
                a,
            ];
        }
    }
    out
}

/// Three box passes per axis: a close Gaussian at a cost independent of the radius.
fn box_radius(sigma: f32) -> usize {
    if sigma <= 0.0 {
        return 0;
    }
    (((4.0 * sigma * sigma + 1.0).sqrt() - 1.0) / 2.0)
        .round()
        .max(0.0) as usize
}

fn blur(buf: &[f32], s: usize, channels: usize, sigma: f32) -> Vec<f32> {
    let r = box_radius(sigma);
    if r == 0 || s == 0 || channels == 0 {
        return buf.to_vec();
    }
    let mut a = buf.to_vec();
    let mut b = vec![0.0_f32; buf.len()];
    let inv_n = 1.0 / (2 * r + 1) as f32;
    let box_pass = |src: &[f32], dst: &mut [f32], stride: usize, line: usize| {
        let init_end = r.min(s - 1);
        for l in 0..s {
            for c in 0..channels {
                let base = l * line + c;
                let mut sum = 0.0_f32;
                for k in 0..=init_end {
                    sum += src[base + k * stride];
                }
                for i in 0..s {
                    dst[base + i * stride] = sum * inv_n;
                    if i + r + 1 < s {
                        sum += src[base + (i + r + 1) * stride];
                    }
                    if i >= r {
                        sum -= src[base + (i - r) * stride];
                    }
                }
            }
        }
    };
    for _ in 0..3 {
        box_pass(&a, &mut b, channels, s * channels);
        box_pass(&b, &mut a, s * channels, channels);
    }
    a
}

fn blur_plane(p: &Plane, sigma: f32) -> Plane {
    Plane {
        s: p.s,
        px: blur(&p.px, p.s, 4, sigma),
    }
}

// ---- analysis ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct Ground {
    coef: [[f32; 3]; 3],
}

impl Ground {
    #[inline]
    fn at(self, u: f32, w: f32) -> [f32; 3] {
        let du = u - 0.5;
        let dw = w - 0.5;
        [
            sat(self.coef[0][0] + self.coef[0][1] * du + self.coef[0][2] * dw),
            sat(self.coef[1][0] + self.coef[1][1] * du + self.coef[1][2] * dw),
            sat(self.coef[2][0] + self.coef[2][1] * du + self.coef[2][2] * dw),
        ]
    }
}

struct ToneInfo {
    light: f32,
    vividness: f32,
    low: f32,
    high: f32,
    hue: [f32; 3],
    colourful: bool,
}

struct ArtInfo {
    box_rect: Rect,
    tile: bool,
    disc: bool,
    keyed: bool,
    ground: Option<Ground>,
    subject: Option<Plane>,
    tones: ToneInfo,
}

impl ArtInfo {
    fn figure<'a>(&'a self, art: &'a Plane) -> &'a Plane {
        self.subject.as_ref().unwrap_or(art)
    }
}

fn analyse(art: &Plane) -> Option<ArtInfo> {
    let s = art.s;
    let mut l = s;
    let mut t = s;
    let mut r = 0usize;
    let mut b = 0usize;
    let mut visible = 0usize;
    for (i, px) in art.px.as_chunks::<4>().0.iter().enumerate() {
        if px[3] > 0.02 {
            let x = i % s;
            let y = i / s;
            visible += 1;
            l = l.min(x);
            r = r.max(x + 1);
            t = t.min(y);
            b = b.max(y + 1);
        }
    }
    if visible == 0 {
        return None;
    }
    let bounds = BoxBounds { l, t, r, b };
    let box_rect = bounds.rect();
    let square = box_rect.w.min(box_rect.h) / box_rect.w.max(box_rect.h) >= 0.94;
    let tile = square && (visible as f32) / (box_rect.w * box_rect.h) >= TILE_COVERAGE;
    let ground = if tile { fit_ground(art, bounds) } else { None };
    let subject = ground.and_then(|g| cut_out(art, bounds, g));
    let keyed = subject.is_some();
    let figure = subject.as_ref().unwrap_or(art);
    let tone_info = tones(figure, art);
    let disc = !tile && square && is_disc(art, bounds);
    Some(ArtInfo {
        box_rect,
        tile,
        disc,
        keyed,
        ground: if keyed { ground } else { None },
        subject,
        tones: tone_info,
    })
}

fn is_disc(art: &Plane, bounds: BoxBounds) -> bool {
    let box_rect = bounds.rect();
    let mut miss = 0usize;
    let mut area = 0usize;
    let px = art.px.as_chunks::<4>().0;
    for y in bounds.t..bounds.b {
        let v = ((y as f32 + 0.5 - box_rect.y) / box_rect.h) * 2.0 - 1.0;
        let row = &px[y * art.s..(y + 1) * art.s];
        for (x, p) in row.iter().enumerate().take(bounds.r).skip(bounds.l) {
            let u = ((x as f32 + 0.5 - box_rect.x) / box_rect.w) * 2.0 - 1.0;
            let inside = u * u + v * v <= 1.0;
            let solid = p[3] > 0.5;
            if inside {
                area += 1;
            }
            if inside != solid {
                miss += 1;
            }
        }
    }
    area > 0 && (miss as f32) / (area as f32) < 0.05
}

/// Least-squares colour plane through the tile's border band.
fn fit_ground(art: &Plane, bounds: BoxBounds) -> Option<Ground> {
    let s = art.s;
    let box_rect = bounds.rect();
    let inner = 0.05_f32;
    let outer = 0.13_f32;
    let mut m = [0.0_f32; 6];
    let mut v = [[0.0_f32; 3]; 3];
    let mut band: Vec<(f32, f32, [f32; 3])> = Vec::new();
    let px = art.px.as_chunks::<4>().0;

    for y in bounds.t..bounds.b {
        let w = (y as f32 + 0.5 - box_rect.y) / box_rect.h;
        let row = &px[y * s..(y + 1) * s];
        for (x, p) in row.iter().enumerate().take(bounds.r).skip(bounds.l) {
            let u = (x as f32 + 0.5 - box_rect.x) / box_rect.w;
            let e = u.min(w).min(1.0 - u).min(1.0 - w);
            let a = p[3];
            if e < inner || e > outer || a < 0.98 {
                continue;
            }
            let c = [p[0] / a, p[1] / a, p[2] / a];
            band.push((u - 0.5, w - 0.5, c));
        }
    }
    if band.len() < 24 {
        return None;
    }
    for &(x, y, c) in &band {
        m[0] += 1.0;
        m[1] += x;
        m[2] += y;
        m[3] += x * x;
        m[4] += x * y;
        m[5] += y * y;
        for k in 0..3 {
            v[k][0] += c[k];
            v[k][1] += c[k] * x;
            v[k][2] += c[k] * y;
        }
    }
    let [n, sx, sy, xx, xy, yy] = m;
    let det = n * (xx * yy - xy * xy) - sx * (sx * yy - xy * sy) + sy * (sx * xy - xx * sy);
    if det.abs() < 1e-6 {
        return None;
    }
    let mut coef = [[0.0_f32; 3]; 3];
    for k in 0..3 {
        let [p, q, w] = v[k];
        coef[k] = [
            (p * (xx * yy - xy * xy) - sx * (q * yy - xy * w) + sy * (q * xy - xx * w)) / det,
            (n * (q * yy - xy * w) - p * (sx * yy - xy * sy) + sy * (sx * w - q * sy)) / det,
            (n * (xx * w - q * xy) - sx * (sx * w - q * sy) + p * (sx * xy - xx * sy)) / det,
        ];
    }
    let ground = Ground { coef };
    let mut err = 0.0_f32;
    for &(x, y, c) in &band {
        let g = ground.at(x + 0.5, y + 0.5);
        err += (c[0] - g[0]).powi(2) + (c[1] - g[1]).powi(2) + (c[2] - g[2]).powi(2);
    }
    if (err / band.len() as f32).sqrt() <= 0.09 {
        Some(ground)
    } else {
        None
    }
}

/// Lifts the glyph off its tile. Returns `None` when nothing sensible stands out.
fn cut_out(art: &Plane, bounds: BoxBounds, ground: Ground) -> Option<Plane> {
    let s = art.s;
    let box_rect = bounds.rect();
    let mut dist = vec![0.0_f32; s * s];
    let mut hist = [0u32; 128];
    let mut count = 0usize;
    let px = art.px.as_chunks::<4>().0;

    for y in bounds.t..bounds.b {
        let w = (y as f32 + 0.5 - box_rect.y) / box_rect.h;
        for x in bounds.l..bounds.r {
            let u = (x as f32 + 0.5 - box_rect.x) / box_rect.w;
            let i = y * s + x;
            let p = px[i];
            let a = p[3];
            if u.min(w).min(1.0 - u).min(1.0 - w) < 0.05 || a < 0.5 {
                continue;
            }
            let g = ground.at(u, w);
            let d = hypot3(p[0] / a - g[0], p[1] / a - g[1], p[2] / a - g[2]);
            dist[i] = d;
            let bin = ((d * 72.0).max(0.0) as usize).min(127);
            hist[bin] += 1;
            count += 1;
        }
    }
    if count == 0 {
        return None;
    }
    let mut far = 127usize;
    let mut left = count as f32 * 0.02;
    while far > 0 {
        left -= hist[far] as f32;
        if left < 0.0 {
            break;
        }
        far -= 1;
    }
    let peak = (far as f32 + 0.5) / 72.0;
    if peak < 0.22 {
        return None;
    }
    let mut out = Plane::new(s);
    let mut kept = 0.0_f32;
    for ((src, dst), &d) in px
        .iter()
        .zip(out.px.as_chunks_mut::<4>().0)
        .zip(dist.iter())
    {
        let m = step(0.16, 0.46, d / peak);
        kept += m;
        dst[0] = src[0] * m;
        dst[1] = src[1] * m;
        dst[2] = src[2] * m;
        dst[3] = src[3] * m;
    }
    let share = kept / count as f32;
    if (0.02..=0.72).contains(&share) {
        Some(out)
    } else {
        None
    }
}

fn tones(figure: &Plane, art: &Plane) -> ToneInfo {
    let mut tint = [0.0_f32; 3];
    let mut area = 0.0_f32;
    let mut chroma = 0.0_f32;
    let mut light = 0.0_f32;
    let mut vividness = 0.0_f32;
    let mut hist = [0.0_f32; 64];

    for px in figure.px.as_chunks::<4>().0 {
        let a = px[3];
        if a < 0.02 {
            continue;
        }
        let c = [px[0] / a, px[1] / a, px[2] / a];
        let c_max = c[0].max(c[1]).max(c[2]);
        let c_min = c[0].min(c[1]).min(c[2]);
        area += a;
        light += lin_luma(c) * a;
        vividness += (c_max - c_min) * a;
        let bin = ((luma(c) * 64.0).clamp(0.0, 63.0)) as usize;
        hist[bin] += a;
    }
    for px in art.px.as_chunks::<4>().0 {
        let a = px[3];
        if a < 0.02 {
            continue;
        }
        let c = [px[0] / a, px[1] / a, px[2] / a];
        let spread_c = c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2]);
        let w = spread_c * spread_c * a;
        chroma += w;
        tint[0] += c[0] * w;
        tint[1] += c[1] * w;
        tint[2] += c[2] * w;
    }
    if area <= 1e-6 {
        return ToneInfo {
            light: 0.5,
            vividness: 0.0,
            low: 0.0,
            high: 1.0,
            hue: [0.62, 0.74, 0.86],
            colourful: false,
        };
    }
    let quantile = |q: f32| {
        let mut left = area * q;
        let mut k = 0usize;
        while k < 63 {
            left -= hist[k];
            if left <= 0.0 {
                break;
            }
            k += 1;
        }
        (k as f32 + 0.5) / 64.0
    };
    let colourful = chroma / area.max(1.0) > 0.012;
    let hue = if colourful && chroma > 1e-9 {
        [tint[0] / chroma, tint[1] / chroma, tint[2] / chroma]
    } else {
        [0.62, 0.74, 0.86]
    };
    ToneInfo {
        light: light / area,
        vividness: vividness / area,
        low: quantile(0.03),
        high: quantile(0.97),
        hue,
        colourful,
    }
}

// ---- plates -----------------------------------------------------------------------------

struct Shape {
    cover: Vec<f32>,
    depth: Vec<f32>,
    nx: Vec<f32>,
    ny: Vec<f32>,
}

/// Superellipse coverage and depth. `n = 2.0` is a circle.
fn shape(s: usize, radius: f32, n: f32) -> Shape {
    let len = s * s;
    let mut cover = vec![0.0_f32; len];
    let mut depth = vec![0.0_f32; len];
    let mut nx = vec![0.0_f32; len];
    let mut ny = vec![0.0_f32; len];
    let r = (radius * s as f32).max(1e-6);
    let half_s = s as f32 * 0.5;
    let inv_r = 1.0 / r;
    let inv_n = 1.0 / n;
    for y in 0..s {
        let v = (y as f32 + 0.5 - half_s) * inv_r;
        let av = v.abs();
        let av_n = av.powf(n);
        let sv = sign(v);
        for x in 0..s {
            let u = (x as f32 + 0.5 - half_s) * inv_r;
            let au = u.abs();
            let i = y * s + x;
            let f = (au.powf(n) + av_n).powf(inv_n);
            if f < 1e-4 {
                cover[i] = 1.0;
                depth[i] = r;
                continue;
            }
            let gx = (au / f).powf(n - 1.0) * sign(u);
            let gy = (av / f).powf(n - 1.0) * sv;
            let g = gx.hypot(gy);
            if g < 1e-9 {
                cover[i] = 1.0;
                depth[i] = r;
                continue;
            }
            depth[i] = ((1.0 - f) / g) * r;
            cover[i] = sat(depth[i] + 0.5);
            nx[i] = gx / g;
            ny[i] = gy / g;
        }
    }
    Shape {
        cover,
        depth,
        nx,
        ny,
    }
}

#[inline]
fn over(dst: &mut Plane, i: usize, c: [f32; 3], a: f32) {
    let k = 1.0 - a;
    dst.px[i] = c[0] * a + dst.px[i] * k;
    dst.px[i + 1] = c[1] * a + dst.px[i + 1] * k;
    dst.px[i + 2] = c[2] * a + dst.px[i + 2] * k;
    dst.px[i + 3] = a + dst.px[i + 3] * k;
}

fn over_plane(dst: &mut Plane, src: &Plane, gain: Option<&[f32]>) {
    let dst_px = dst.px.as_chunks_mut::<4>().0;
    let src_px = src.px.as_chunks::<4>().0;
    if let Some(gain) = gain {
        for ((d, s), &g) in dst_px.iter_mut().zip(src_px).zip(gain) {
            let k = 1.0 - s[3] * g;
            d[0] = s[0] * g + d[0] * k;
            d[1] = s[1] * g + d[1] * k;
            d[2] = s[2] * g + d[2] * k;
            d[3] = s[3] * g + d[3] * k;
        }
    } else {
        for (d, s) in dst_px.iter_mut().zip(src_px) {
            let k = 1.0 - s[3];
            d[0] = s[0] + d[0] * k;
            d[1] = s[1] + d[1] * k;
            d[2] = s[2] + d[2] * k;
            d[3] = s[3] + d[3] * k;
        }
    }
}

fn centred(s: usize, edge: f32) -> Rect {
    let sf = s as f32;
    let span = edge * sf;
    Rect {
        x: (sf - span) * 0.5,
        y: (sf - span) * 0.5,
        w: span,
        h: span,
    }
}

/// Where the figure lands: tile glyphs keep their place inside the tile, free
/// glyphs are centred on `glyph` of the canvas.
fn place_figure(art: &Plane, info: &ArtInfo, tile_edge: f32, glyph: f32, s: usize) -> Plane {
    let figure = info.figure(art);
    if info.keyed {
        return place(figure, info.box_rect, centred(s, tile_edge), s);
    }
    let edge = info.box_rect.w.max(info.box_rect.h);
    let from = Rect {
        x: info.box_rect.x + (info.box_rect.w - edge) * 0.5,
        y: info.box_rect.y + (info.box_rect.h - edge) * 0.5,
        w: edge,
        h: edge,
    };
    place(figure, from, centred(s, glyph), s)
}

/// The icon's colours spread past its silhouette (normalised blur).
fn spread(p: &Plane, sigma: f32) -> Plane {
    let mut b = blur_plane(p, sigma);
    let mut total = [0.0_f32; 4];
    for px in p.px.as_chunks::<4>().0 {
        total[0] += px[0];
        total[1] += px[1];
        total[2] += px[2];
        total[3] += px[3];
    }
    let mean = if total[3] > 1e-6 {
        [
            total[0] / total[3],
            total[1] / total[3],
            total[2] / total[3],
        ]
    } else {
        [0.0, 0.0, 0.0]
    };
    let k = 0.04_f32;
    for px in b.px.as_chunks_mut::<4>().0 {
        let a = px[3];
        let inv = 1.0 / (a + k);
        px[0] = (px[0] + mean[0] * k) * inv;
        px[1] = (px[1] + mean[1] * k) * inv;
        px[2] = (px[2] + mean[2] * k) * inv;
        px[3] = 1.0;
    }
    b
}

fn ground_plane(ground: Ground, s: usize, edge: f32) -> Plane {
    let mut p = Plane::new(s);
    let at = centred(s, edge);
    let inv_w = if at.w.abs() > 1e-9 { 1.0 / at.w } else { 0.0 };
    let inv_h = if at.h.abs() > 1e-9 { 1.0 / at.h } else { 0.0 };
    let px = p.px.as_chunks_mut::<4>().0;
    for y in 0..s {
        let w = sat((y as f32 + 0.5 - at.y) * inv_h);
        let row = &mut px[y * s..(y + 1) * s];
        for (x, dst) in row.iter_mut().enumerate() {
            let u = sat((x as f32 + 0.5 - at.x) * inv_w);
            let c = ground.at(u, w);
            *dst = [c[0], c[1], c[2], 1.0];
        }
    }
    p
}

#[inline]
fn contrast(a: f32, b: f32) -> f32 {
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// True when the figure would sink into a plate of luminance `plate`.
#[inline]
fn clashes(info: &ArtInfo, plate: f32) -> bool {
    contrast(info.tones.light, plate) < mix(2.1, 1.12, step(0.2, 0.5, info.tones.vividness))
}

fn vivid(c: [f32; 3], floor: f32) -> [f32; 3] {
    let hi = c[0].max(c[1]).max(c[2]).max(1e-3);
    let lo = c[0].min(c[1]).min(c[2]);
    let have = (hi - lo) / hi;
    let want = have.max(mix(have, floor, step(0.1, 0.24, hi - lo)));
    if have < 1e-3 {
        [1.0, 1.0, 1.0]
    } else {
        let inv_span = 1.0 / (hi - lo);
        [
            1.0 - ((hi - c[0]) * inv_span) * want,
            1.0 - ((hi - c[1]) * inv_span) * want,
            1.0 - ((hi - c[2]) * inv_span) * want,
        ]
    }
}

fn shadow(dst: &mut Plane, fig: &Plane, dy: f32, sigma: f32, strength: f32, clip: &[f32]) {
    let s = dst.s;
    let off = dy.round().max(0.0) as usize;
    let a: Vec<f32> = fig.px.as_chunks::<4>().0.iter().map(|p| p[3]).collect();
    let b = blur(&a, s, 1, sigma);
    for y in 0..s {
        for x in 0..s {
            let i = y * s + x;
            let from = if y >= off { b[(y - off) * s + x] } else { 0.0 };
            over(dst, i * 4, [0.02, 0.03, 0.06], from * strength * clip[i]);
        }
    }
}

// ---- looks ------------------------------------------------------------------------------

fn monochrome(art: &Plane, dark: bool) -> Plane {
    let mut out = Plane::new(art.s);
    let t = tones(art, art);
    let range = t.high - t.low;
    let flat = range < 0.16;
    let lo = if dark { 0.27 } else { 0.1 };
    let hi = if dark { 0.97 } else { 0.8 };
    let mid = (t.low + t.high) * 0.5;
    let flat_base = if dark { 0.93 } else { 0.17 };

    for (src, dst) in art
        .px
        .as_chunks::<4>()
        .0
        .iter()
        .zip(out.px.as_chunks_mut::<4>().0)
    {
        let a = src[3];
        if a <= 0.0 {
            continue;
        }
        let y = luma([src[0] / a, src[1] / a, src[2] / a]);
        let v = if flat {
            flat_base + (y - mid) * 0.5
        } else {
            mix(lo, hi, sat((y - t.low) / range).powf(0.92))
        };
        let g = sat(v);
        *dst = [g * 0.985 * a, g * 0.995 * a, sat(g * 1.015) * a, a];
    }
    out
}

#[inline]
fn grain(x: usize, y: usize) -> f32 {
    let mut h = (x as u32)
        .wrapping_mul(374_761_393)
        .wrapping_add((y as u32).wrapping_mul(668_265_263));
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    f32::from(((h ^ (h >> 16)) & 255) as u8) / 255.0 - 0.5
}

fn frosted(art: &Plane, info: &ArtInfo, dark: bool) -> Plane {
    let s = art.s;
    let sf = s as f32;
    let mut out = Plane::new(s);
    let sh = shape(s, 0.46, 5.0);
    let fig = place_figure(art, info, 0.92, 0.64, s);
    let back = match info.ground {
        Some(g) if info.keyed => blur_plane(&ground_plane(g, s, 0.92), 0.02 * sf),
        _ => spread(&place_figure(art, info, 0.92, 0.92, s), 0.13 * sf),
    };
    let smoke = [0.17, 0.19, 0.23];
    let milk = [0.95, 0.965, 0.985];
    let night = if info.keyed {
        dark
    } else {
        dark != clashes(info, if dark { 0.035 } else { 0.86 })
    };
    let frost = if night { smoke } else { milk };
    let veil = if info.keyed {
        if night {
            0.4
        } else if info.tones.light > 0.6 {
            0.2
        } else {
            0.38
        }
    } else {
        0.64
    };
    let tile_alpha = if info.keyed { 0.86 } else { 0.8 };
    let haze_scale = if night { 0.13 } else { 0.3 };
    let rim_scale = if night { 0.6 } else { 1.0 };
    let haze_denom = (0.045 * sf).max(1e-6);
    let rim_denom = (0.011 * sf).max(0.8);
    let back_px = back.px.as_chunks::<4>().0;

    for y in 0..s {
        let v = y as f32 / sf;
        let base_shade = mix(0.055, -0.045, v);
        let rim_v = mix(0.55, 0.2, v) * rim_scale;
        for x in 0..s {
            let i = y * s + x;
            let c = sh.cover[i];
            if c <= 0.0 {
                continue;
            }
            let b = back_px[i];
            let own = [b[0], b[1], b[2]];
            let mixed = mix3(own, frost, veil);
            let shade = base_shade + grain(x, y) * 0.05;
            let col = [
                sat(mixed[0] + shade),
                sat(mixed[1] + shade),
                sat(mixed[2] + shade),
            ];
            over(&mut out, i * 4, col, c * tile_alpha);
            let haze = (-sh.depth[i].max(0.0) / haze_denom).exp() * haze_scale;
            let rim = sat(1.0 - (sh.depth[i] - 0.011 * sf).abs() / rim_denom) * rim_v;
            over(&mut out, i * 4, [1.0, 1.0, 1.0], sat(haze + rim) * c);
        }
    }
    shadow(
        &mut out,
        &fig,
        0.014 * sf,
        0.018 * sf,
        if night { 0.34 } else { 0.2 },
        &sh.cover,
    );
    over_plane(&mut out, &fig, Some(&sh.cover));
    out
}

fn liquid(art: &Plane, info: &ArtInfo, dark: bool) -> Plane {
    let s = art.s;
    let sf = s as f32;
    let mut out = Plane::new(s);
    let sh = shape(s, 0.47, 3.4);
    let fig = place_figure(art, info, 0.94, 0.66, s);
    let scene = match info.ground {
        Some(g) if info.keyed => ground_plane(g, s, 0.94),
        _ => spread(&place_figure(art, info, 0.94, 0.94, s), 0.05 * sf),
    };
    let night = if info.keyed {
        dark
    } else {
        dark != clashes(info, if dark { 0.04 } else { 0.82 })
    };
    let body = if night {
        [0.1, 0.12, 0.16]
    } else {
        [0.93, 0.96, 1.0]
    };
    let band = (0.15 * sf).max(1e-6);
    let lx = -0.6_f32;
    let ly = -0.8_f32;
    let max_coord = (s - 1) as f32;
    let scene_px = scene.px.as_chunks::<4>().0;
    let own_mix = if info.keyed { 0.65 } else { 0.3 };
    let body_alpha_lo = if night { 0.5 } else { 0.42 };

    for y in 0..s {
        for x in 0..s {
            let i = y * s + x;
            let c = sh.cover[i];
            if c <= 0.0 {
                continue;
            }
            let e = sat(1.0 - sh.depth[i].max(0.0) / band);
            let bend = e * e * 0.26 * sf;
            let qx = clamp((x as f32 - sh.nx[i] * bend).round(), 0.0, max_coord) as usize;
            let qy = clamp((y as f32 - sh.ny[i] * bend).round(), 0.0, max_coord) as usize;
            let sp = scene_px[qy * s + qx];
            let raw_scene = [sp[0], sp[1], sp[2]];
            let own = vivid(raw_scene, 0.5);
            let facing = sh.nx[i] * lx + sh.ny[i] * ly;
            let tint_amount = if info.keyed {
                mix(0.88, 0.97, e)
            } else {
                mix(0.1, 0.78, e * e)
            };
            let mut col = mix3(body, mix3(own, raw_scene, own_mix), tint_amount);
            let pool = step(0.25, 1.0, -facing) * step(0.1, 0.75, e) * (1.0 - e * 0.4);
            col = mix3(col, [1.0, 1.0, 1.0], pool * 0.34);
            let a = if info.keyed {
                mix(0.8, 0.95, e)
            } else {
                mix(body_alpha_lo, 0.88, e * e)
            };
            over(&mut out, i * 4, col, a * c);
        }
    }
    shadow(&mut out, &fig, 0.02 * sf, 0.022 * sf, 0.26, &sh.cover);
    over_plane(&mut out, &fig, Some(&sh.cover));

    let line_denom = (0.013 * sf).max(1e-6);
    let inner_denom = (0.028 * sf).max(1e-6);
    for y in 0..s {
        let w = (y as f32 + 0.5) / sf - 0.5;
        let gloss_v = mix(0.24, 0.05, sat((w + 0.45) / 0.36));
        for x in 0..s {
            let i = y * s + x;
            let c = sh.cover[i];
            if c <= 0.0 {
                continue;
            }
            let facing = sh.nx[i] * lx + sh.ny[i] * ly;
            let d = sh.depth[i];
            let line = sat(1.15 - (d - 0.013 * sf).abs() / line_denom);
            let spec =
                line * (0.16 + 0.84 * step(0.25, 0.95, facing).max(0.8 * step(0.45, 1.0, -facing)));
            let inner =
                sat(1.0 - (d - 0.05 * sf).abs() / inner_denom) * 0.13 * step(-0.2, 0.9, -facing);
            over(&mut out, i * 4, [0.02, 0.04, 0.08], inner * c);
            let u = (x as f32 + 0.5) / sf - 0.5;
            let gloss =
                step(0.02, -0.02, w + 0.1 - 0.55 * u * u) * step(0.02 * sf, 0.06 * sf, d) * gloss_v;
            over(
                &mut out,
                i * 4,
                [1.0, 1.0, 1.0],
                sat(gloss + spec * 0.95) * c,
            );
        }
    }
    out
}

// ---- contours ---------------------------------------------------------------------------

struct FieldLayer {
    f: Vec<f32>,
    inside: Option<Vec<f32>>,
}

/// Contours of the figure as signed fields in `[0, 1]` with the edge at `0.5`.
fn fields(fig: &Plane, sigma: f32) -> Vec<FieldLayer> {
    let s = fig.s;
    let fig_px = fig.px.as_chunks::<4>().0;
    let alpha: Vec<f32> = fig_px.iter().map(|p| p[3]).collect();
    let soft = blur(&alpha, s, 1, sigma);
    let mut list = vec![FieldLayer {
        f: soft.clone(),
        inside: None,
    }];

    let mut mean = [0.0_f32; 3];
    let mut cov = [0.0_f32; 6];
    let mut area = 0.0_f32;
    for p in fig_px {
        let a = p[3];
        if a > 0.5 {
            area += a;
            mean[0] += p[0];
            mean[1] += p[1];
            mean[2] += p[2];
        }
    }
    if area < 8.0 {
        return list;
    }
    mean[0] /= area;
    mean[1] /= area;
    mean[2] /= area;
    for p in fig_px {
        let a = p[3];
        if a > 0.5 {
            let d0 = p[0] / a - mean[0];
            let d1 = p[1] / a - mean[1];
            let d2 = p[2] / a - mean[2];
            cov[0] += d0 * d0 * a;
            cov[1] += d0 * d1 * a;
            cov[2] += d0 * d2 * a;
            cov[3] += d1 * d1 * a;
            cov[4] += d1 * d2 * a;
            cov[5] += d2 * d2 * a;
        }
    }
    let mut m = [
        cov[0] / area,
        cov[1] / area,
        cov[2] / area,
        cov[3] / area,
        cov[4] / area,
        cov[5] / area,
    ];
    for axis in 0..2 {
        let mut v = if axis == 0 {
            [0.5_f32, 0.62, 0.6]
        } else {
            [0.7_f32, -0.1, -0.7]
        };
        let mut len = 0.0_f32;
        for _ in 0..24 {
            let w = [
                m[0] * v[0] + m[1] * v[1] + m[2] * v[2],
                m[1] * v[0] + m[3] * v[1] + m[4] * v[2],
                m[2] * v[0] + m[4] * v[1] + m[5] * v[2],
            ];
            len = hypot3(w[0], w[1], w[2]);
            if len < 1e-9 {
                break;
            }
            v = [w[0] / len, w[1] / len, w[2] / len];
        }
        if len < 0.006 {
            break;
        }
        m = [
            m[0] - len * v[0] * v[0],
            m[1] - len * v[0] * v[1],
            m[2] - len * v[0] * v[2],
            m[3] - len * v[1] * v[1],
            m[4] - len * v[1] * v[2],
            m[5] - len * v[2] * v[2],
        ];
        let Some((split_at, split_gap)) = otsu(fig_px, mean, v) else {
            continue;
        };
        let mut num = vec![0.0_f32; s * s];
        let mut den = vec![0.0_f32; s * s];
        let lo = split_at - split_gap * 0.22;
        let hi = split_at + split_gap * 0.22;
        for (i, p) in fig_px.iter().enumerate() {
            let a = p[3];
            if a > 0.5 {
                let proj = (p[0] / a - mean[0]) * v[0]
                    + (p[1] / a - mean[1]) * v[1]
                    + (p[2] / a - mean[2]) * v[2];
                num[i] = step(lo, hi, proj) * a;
                den[i] = a;
            }
        }
        let mut bn = blur(&num, s, 1, sigma);
        let bd = blur(&den, s, 1, sigma);
        for (n_val, &d_val) in bn.iter_mut().zip(bd.iter()) {
            *n_val = if d_val > 0.02 { *n_val / d_val } else { 0.5 };
        }
        list.push(FieldLayer {
            f: bn,
            inside: Some(soft.clone()),
        });
    }
    list
}

fn otsu(fig_px: &[[f32; 4]], mean: [f32; 3], v: [f32; 3]) -> Option<(f32, f32)> {
    const BINS: usize = 64;
    const SPAN: f64 = 1.8;
    let mut hist = [0.0_f64; BINS];
    for p in fig_px {
        let a = p[3];
        if a > 0.5 {
            let proj = f64::from(
                (p[0] / a - mean[0]) * v[0]
                    + (p[1] / a - mean[1]) * v[1]
                    + (p[2] / a - mean[2]) * v[2],
            );
            let idx = (((proj / SPAN + 0.5) * BINS as f64).floor() as isize)
                .clamp(0, (BINS - 1) as isize) as usize;
            hist[idx] += f64::from(a);
        }
    }
    let mut total = 0.0_f64;
    let mut sum = 0.0_f64;
    let mut sq = 0.0_f64;
    for (k, &h) in hist.iter().enumerate() {
        let kf = k as f64;
        total += h;
        sum += h * kf;
        sq += h * kf * kf;
    }
    if total <= 0.0 {
        return None;
    }
    let variance = sq / total - (sum / total).powi(2);
    let mut w0 = 0.0_f64;
    let mut s0 = 0.0_f64;
    let mut best = 0.0_f64;
    let mut first = 0usize;
    let mut last = 0usize;
    let mut lo = 0.0_f64;
    let mut hi = 0.0_f64;
    for (k, &h) in hist.iter().enumerate().take(BINS - 1) {
        w0 += h;
        s0 += h * k as f64;
        let w1 = total - w0;
        if w0 <= 0.0 || w1 <= 0.0 {
            continue;
        }
        let m0 = s0 / w0;
        let m1 = (sum - s0) / w1;
        let between = (w0 * w1 * (m1 - m0).powi(2)) / (total * total);
        if between > best * 1.0001 {
            best = between;
            first = k;
            last = k;
            lo = m0;
            hi = m1;
        } else if between >= best * 0.9999 {
            last = k;
        }
    }
    if variance <= 0.0 || best / variance < 0.55 {
        return None;
    }
    let unit = SPAN / BINS as f64;
    let gap = (hi - lo) * unit;
    if gap < 0.16 {
        return None;
    }
    let at = ((first + last) as f64 * 0.5 + 1.0) * unit - SPAN * 0.5;
    Some((at as f32, gap as f32))
}

/// Contour drawing of the figure at the icon size. Small icons are traced at
/// twice the size so thin marks survive.
fn trace(art: &Plane, info: &ArtInfo, tile_edge: f32, glyph: f32, weight: f32) -> Vec<f32> {
    let s = art.s;
    let zoom = if s < 128 { 2 } else { 1 };
    let w = s * zoom;
    let r = box_radius(0.3 * weight * w as f32).max(1);
    let sigma = ((r * (r + 1)) as f32).sqrt();
    let placed = place_figure(art, info, tile_edge, glyph, w);
    let layer_list = fields(&placed, sigma);
    let line = strokes(&layer_list, w, (weight * w as f32) * 0.5, sigma);
    if zoom == 1 {
        return line;
    }
    let mut out = vec![0.0_f32; s * s];
    for y in 0..s {
        for x in 0..s {
            let i = y * 2 * w + x * 2;
            out[y * s + x] = (line[i] + line[i + 1] + line[i + w] + line[i + w + 1]) * 0.25;
        }
    }
    out
}

/// Even-weight strokes: distance to the `0.5` level estimated from the field slope.
fn strokes(list: &[FieldLayer], s: usize, half: f32, sigma: f32) -> Vec<f32> {
    let mut out = vec![0.0_f32; s * s];
    if s < 3 || sigma <= 1e-6 {
        return out;
    }
    let edge = 1.0 / (sigma * 2.5066);
    let min_g = edge * 0.08;
    let inv_two_sigma_sq = 1.0 / (2.0 * sigma * sigma);
    for layer in list {
        let f = &layer.f;
        let inside = layer.inside.as_deref();
        for y in 1..s - 1 {
            for x in 1..s - 1 {
                let i = y * s + x;
                let gx = (f[i + 1] - f[i - 1]) * 0.5;
                let gy = (f[i + s] - f[i - s]) * 0.5;
                let g = gx.hypot(gy);
                if g < min_g {
                    continue;
                }
                let t = clamp(2.0 * f[i] - 1.0, -0.985, 0.985);
                let ln = (1.0 - t * t).ln();
                let k = 4.3307 + ln * 0.5;
                let d = ((k * k - ln / 0.147).max(0.0).sqrt() - k).max(0.0).sqrt()
                    * std::f32::consts::SQRT_2
                    * sigma;
                let slope = (-d * d * inv_two_sigma_sq).exp() * edge;
                if slope <= 1e-9 {
                    continue;
                }
                let mut keep = step(0.5, 0.82, g / slope);
                if let Some(ins) = inside {
                    keep *= step(0.62, 0.86, ins[i]);
                }
                out[i] = out[i].max(sat(half - d + 0.5) * keep);
            }
        }
    }
    let near = blur(&out, s, 1, 0.018 * s as f32);
    for (o, &n_val) in out.iter_mut().zip(near.iter()) {
        *o = (*o).max(step(0.6, 0.76, n_val));
    }
    out
}

fn neon(art: &Plane, info: &ArtInfo) -> Plane {
    let s = art.s;
    let sf = s as f32;
    let mut out = Plane::new(s);
    let sh = shape(s, 0.45, 5.0);
    let fig = place_figure(art, info, 0.9, 0.6, s);
    let line = trace(art, info, 0.9, 0.6, 0.037);
    let near = spread(&fig, 0.03 * sf);
    let hue = vivid(info.tones.hue, 0.62);
    let mut tube = Plane::new(s);

    let near_px = near.px.as_chunks::<4>().0;
    let tube_px = tube.px.as_chunks_mut::<4>().0;
    for i in 0..s * s {
        let local = [near_px[i][0], near_px[i][1], near_px[i][2]];
        let chroma = local[0].max(local[1]).max(local[2]) - local[0].min(local[1]).min(local[2]);
        let c = mix3(hue, vivid(local, 0.62), step(0.1, 0.3, chroma));
        let rim = sat(0.0095 * sf - (sh.depth[i] - 0.026 * sf).abs() + 0.5) * 0.62;
        let a = line[i].max(rim);
        tube_px[i] = [c[0] * a, c[1] * a, c[2] * a, a];
    }

    let tight = blur_plane(&tube, 0.022 * sf);
    let wide = blur_plane(&tube, 0.07 * sf);
    let deep = mix3([0.03, 0.03, 0.055], hue, 0.07);
    let tight_px = tight.px.as_chunks::<4>().0;
    let wide_px = wide.px.as_chunks::<4>().0;
    let tube_ro = tube.px.as_chunks::<4>().0;

    for y in 0..s {
        let v = y as f32 / sf;
        let scale_v = mix(1.35, 0.75, v);
        let base_col = [deep[0] * scale_v, deep[1] * scale_v, deep[2] * scale_v];
        for x in 0..s {
            let i = y * s + x;
            let c = sh.cover[i];
            if c <= 0.0 {
                continue;
            }
            let mut col = base_col;
            let tp = tube_ro[i];
            let ta = tp[3];
            let inv_ta = 1.0 / ta.max(1e-4);
            for k in 0..3 {
                let glow = tight_px[i][k] * 0.85 + wide_px[i][k] * 1.25;
                col[k] = 1.0 - (1.0 - col[k]) * (1.0 - sat(glow) * 0.86);
                let own = tp[k] * inv_ta;
                col[k] = mix(col[k], own, ta);
            }
            over(
                &mut out,
                i * 4,
                mix3(col, [1.0, 1.0, 1.0], step(0.55, 1.0, line[i]) * 0.58),
                c * 0.97,
            );
        }
    }
    out
}

fn masked(art: &Plane, info: &ArtInfo, radius: f32, n: f32, glyph: f32, relief: bool) -> Plane {
    let s = art.s;
    let sf = s as f32;
    let mut out = Plane::new(s);
    let sh = shape(s, radius, n);
    let fills = info.tile || (n == 2.0 && info.disc);
    let (base, fig, light_plate) = if fills {
        let factor = if info.disc || n == 2.0 { 1.0 } else { 1.045 };
        let edge = 2.0 * radius * factor;
        let fig = place(art, info.box_rect, centred(s, edge), s);
        let base = match info.ground {
            Some(g) => ground_plane(g, s, edge),
            None => spread(&fig, 0.05 * sf),
        };
        (base, fig, false)
    } else {
        let light_plate =
            (0.95 / (info.tones.light + 0.05)) * 1.5 >= (info.tones.light + 0.05) / 0.07;
        let hue = info.tones.hue;
        let k = if info.tones.colourful { 1.0 } else { 0.35 };
        let top = if light_plate {
            mix3([1.0, 1.0, 1.0], hue, 0.05 * k)
        } else {
            mix3([0.2, 0.215, 0.25], hue, 0.12 * k)
        };
        let low = if light_plate {
            mix3([0.9, 0.915, 0.94], hue, 0.14 * k)
        } else {
            mix3([0.085, 0.095, 0.12], hue, 0.1 * k)
        };
        let mut base = Plane::new(s);
        let base_px = base.px.as_chunks_mut::<4>().0;
        for y in 0..s {
            let col = mix3(top, low, y as f32 / sf);
            let px_val = [col[0], col[1], col[2], 1.0];
            base_px[y * s..(y + 1) * s].fill(px_val);
        }
        let fig = place_figure(art, info, 2.0 * radius, glyph, s);
        (base, fig, light_plate)
    };

    over_plane(&mut out, &base, Some(&sh.cover));
    if !fills {
        shadow(
            &mut out,
            &fig,
            0.012 * sf,
            0.014 * sf,
            if light_plate { 0.16 } else { 0.3 },
            &sh.cover,
        );
    }
    over_plane(&mut out, &fig, Some(&sh.cover));

    let rim_denom = (0.009 * sf).max(0.9);
    for y in 0..s {
        let v = y as f32 / sf;
        for x in 0..s {
            let i = y * s + x;
            let c = sh.cover[i];
            if c <= 0.0 {
                continue;
            }
            let d = sh.depth[i];
            let rim = sat(1.0 - (d - 0.008 * sf).abs() / rim_denom);
            if relief {
                over(
                    &mut out,
                    i * 4,
                    [1.0, 1.0, 1.0],
                    c * (mix(0.16, 0.0, sat(v / 0.5)) + rim * mix(0.42, 0.0, sat(v / 0.55))),
                );
                over(
                    &mut out,
                    i * 4,
                    [0.0, 0.01, 0.03],
                    c * (mix(0.0, 0.17, sat((v - 0.55) / 0.45))
                        + rim * mix(0.0, 0.22, sat((v - 0.45) / 0.55))),
                );
            } else {
                over(
                    &mut out,
                    i * 4,
                    if light_plate {
                        [0.1, 0.13, 0.2]
                    } else {
                        [1.0, 1.0, 1.0]
                    },
                    c * rim * if light_plate { 0.2 } else { 0.26 },
                );
            }
        }
    }
    out
}

fn minimal_line(art: &Plane, info: &ArtInfo, dark: bool) -> Plane {
    let s = art.s;
    let sf = s as f32;
    let mut out = Plane::new(s);
    let ink = if dark {
        [0.95, 0.965, 0.985]
    } else {
        [0.09, 0.105, 0.135]
    };
    let half = 0.0215 * sf;
    let fig = place_figure(art, info, 0.92, 0.88, s);
    let line = trace(art, info, 0.92, 0.88, 0.043);
    let sh = if info.keyed {
        Some(shape(s, 0.46, 5.0))
    } else {
        None
    };
    let fig_px = fig.px.as_chunks::<4>().0;
    for i in 0..s * s {
        let frame = match &sh {
            Some(sh) => sat(half - (sh.depth[i] - half - 0.5).abs() + 0.5),
            None => 0.0,
        };
        let wash = fig_px[i][3] * 0.13;
        over(&mut out, i * 4, ink, sat(line[i].max(frame).max(wash)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const NON_ORIGINAL: [IconStyle; 7] = [
        IconStyle::Monochrome,
        IconStyle::FrostedGlass,
        IconStyle::LiquidGlass,
        IconStyle::Neon,
        IconStyle::Round,
        IconStyle::Squircle,
        IconStyle::MinimalLine,
    ];

    fn make_icon(s: u32, draw: impl Fn(usize, usize, usize) -> [u8; 4]) -> RawIcon {
        let n = s as usize;
        let mut pixels = vec![0u8; n * n * 4];
        for y in 0..n {
            for x in 0..n {
                let bgra = draw(x, y, n);
                let i = (y * n + x) * 4;
                pixels[i..i + 4].copy_from_slice(&bgra);
            }
        }
        RawIcon {
            width: s,
            height: s,
            pixels: Arc::from(pixels),
        }
    }

    /// Filled rounded-square coloured tile with a white glyph inside.
    fn art_tile_with_white_glyph(s: u32) -> RawIcon {
        make_icon(s, |x, y, n| {
            let u = (x as f32 + 0.5) / n as f32;
            let v = (y as f32 + 0.5) / n as f32;
            if !(0.08..=0.92).contains(&u) || !(0.08..=0.92).contains(&v) {
                return [0, 0, 0, 0];
            }
            let du = (u - 0.5).abs();
            let dv = (v - 0.5).abs();
            if du < 0.18 && dv < 0.18 && (du > 0.07 || dv > 0.07) {
                [255, 255, 255, 255]
            } else {
                let b = (210.0 - v * 60.0) as u8;
                let g = (110.0 + u * 40.0) as u8;
                let r = 45;
                [b, g, r, 255]
            }
        })
    }

    /// Coloured disc with a contrasting inner ring.
    fn art_coloured_disc(s: u32) -> RawIcon {
        make_icon(s, |x, y, n| {
            let u = ((x as f32 + 0.5) / n as f32) * 2.0 - 1.0;
            let v = ((y as f32 + 0.5) / n as f32) * 2.0 - 1.0;
            let d = u.hypot(v);
            if d > 0.86 {
                [0, 0, 0, 0]
            } else if d < 0.34 {
                [80, 220, 250, 255]
            } else {
                [50, 140, 240, 255]
            }
        })
    }

    /// Free-standing white mark on transparent ground.
    fn art_white_mark(s: u32) -> RawIcon {
        make_icon(s, |x, y, n| {
            let u = (x as f32 + 0.5) / n as f32 - 0.5;
            let v = (y as f32 + 0.5) / n as f32 - 0.5;
            let bar = (u.abs() < 0.09 && v.abs() < 0.34) || (v.abs() < 0.09 && u.abs() < 0.34);
            if bar {
                [250, 250, 252, 255]
            } else {
                [0, 0, 0, 0]
            }
        })
    }

    /// Free-standing black mark on transparent ground.
    fn art_black_mark(s: u32) -> RawIcon {
        make_icon(s, |x, y, n| {
            let u = (x as f32 + 0.5) / n as f32 - 0.5;
            let v = (y as f32 + 0.5) / n as f32 - 0.5;
            let bar = (u.abs() < 0.09 && v.abs() < 0.34) || (v.abs() < 0.09 && u.abs() < 0.34);
            if bar { [18, 18, 22, 255] } else { [0, 0, 0, 0] }
        })
    }

    /// Two-tone folder silhouette on transparent ground.
    fn art_two_tone_folder(s: u32) -> RawIcon {
        make_icon(s, |x, y, n| {
            let u = (x as f32 + 0.5) / n as f32;
            let v = (y as f32 + 0.5) / n as f32;
            let tab = (0.12..=0.45).contains(&u) && (0.20..=0.34).contains(&v);
            let body = (0.12..=0.88).contains(&u) && (0.34..=0.80).contains(&v);
            if tab {
                [40, 155, 225, 255]
            } else if body {
                [70, 200, 250, 255]
            } else {
                [0, 0, 0, 0]
            }
        })
    }

    fn mean_pixel_diff(a: &RawIcon, b: &RawIcon) -> f32 {
        assert_eq!(a.pixels.len(), b.pixels.len());
        let sum: f32 = a
            .pixels
            .iter()
            .zip(b.pixels.iter())
            .map(|(&x, &y)| (f32::from(x) - f32::from(y)).abs())
            .sum();
        sum / a.pixels.len() as f32
    }

    fn composite_luma_spread(icon: &RawIcon, bg_rgb: [u8; 3]) -> f32 {
        let mut min_y = f32::MAX;
        let mut max_y = f32::MIN;
        let bg = [
            f32::from(bg_rgb[0]) / 255.0,
            f32::from(bg_rgb[1]) / 255.0,
            f32::from(bg_rgb[2]) / 255.0,
        ];
        for px in icon.pixels.as_chunks::<4>().0 {
            let a = f32::from(px[3]) / 255.0;
            let r = mix(bg[0], f32::from(px[2]) / 255.0, a);
            let g = mix(bg[1], f32::from(px[1]) / 255.0, a);
            let b = mix(bg[2], f32::from(px[0]) / 255.0, a);
            let y = luma([r, g, b]);
            min_y = min_y.min(y);
            max_y = max_y.max(y);
        }
        max_y - min_y
    }

    #[test]
    fn every_non_original_look_has_expected_size_transparency_and_visibility() {
        let arts = [
            art_tile_with_white_glyph(64),
            art_coloured_disc(64),
            art_white_mark(64),
            art_black_mark(64),
            art_two_tone_folder(64),
        ];
        for art in &arts {
            for style in NON_ORIGINAL {
                for dark in [false, true] {
                    let look = IconLook::new(style, dark);
                    let out = render_look(art, look, 64).expect("valid art must bake");
                    assert_eq!(out.width, 64);
                    assert_eq!(out.height, 64);
                    assert_eq!(out.pixels.len(), 64 * 64 * 4);
                    assert_eq!(out.pixels[3], 0, "top-left corner should be transparent");
                    assert!(
                        out.pixels.as_chunks::<4>().0.iter().any(|p| p[3] > 20),
                        "look {style:?} (dark={dark}) must have visible pixels"
                    );
                }
            }
        }
    }

    #[test]
    fn all_looks_and_original_differ_clearly_for_every_art() {
        let arts = [
            art_tile_with_white_glyph(64),
            art_coloured_disc(64),
            art_white_mark(64),
            art_black_mark(64),
            art_two_tone_folder(64),
        ];
        for art in &arts {
            let mut variants: Vec<(IconStyle, RawIcon)> = vec![(IconStyle::Original, art.clone())];
            for style in NON_ORIGINAL {
                let out = render_look(art, IconLook::new(style, true), 64).unwrap();
                variants.push((style, out));
            }
            for (i, (first, first_art)) in variants.iter().enumerate() {
                for (second, second_art) in &variants[i + 1..] {
                    let diff = mean_pixel_diff(first_art, second_art);
                    assert!(
                        diff > 1.5,
                        "looks {first:?} and {second:?} are too similar (mean diff {diff:.3})"
                    );
                }
            }
        }
    }

    #[test]
    fn white_and_black_marks_stay_readable_over_dark_and_light_docks() {
        let marks = [art_white_mark(64), art_black_mark(64)];
        for mark in &marks {
            for style in NON_ORIGINAL {
                for (dark, bg) in [(true, [30, 34, 48]), (false, [232, 236, 244])] {
                    let out = render_look(mark, IconLook::new(style, dark), 64).unwrap();
                    let spread_y = composite_luma_spread(&out, bg);
                    assert!(
                        spread_y >= 0.18,
                        "style {style:?} (dark={dark}) lost readability (luma spread {spread_y:.3})"
                    );
                }
            }
        }
    }

    #[test]
    fn tone_independent_looks_normalize_dark_and_monochrome_tracks_dock_tone() {
        for style in [
            IconStyle::Original,
            IconStyle::Neon,
            IconStyle::Round,
            IconStyle::Squircle,
        ] {
            assert_eq!(IconLook::new(style, false), IconLook::new(style, true));
        }
        for style in [
            IconStyle::Monochrome,
            IconStyle::FrostedGlass,
            IconStyle::LiquidGlass,
            IconStyle::MinimalLine,
        ] {
            assert_ne!(IconLook::new(style, false), IconLook::new(style, true));
        }

        let art = art_two_tone_folder(64);
        let on_dark = render_look(&art, IconLook::new(IconStyle::Monochrome, true), 64).unwrap();
        let on_light = render_look(&art, IconLook::new(IconStyle::Monochrome, false), 64).unwrap();
        let mean_luma = |icon: &RawIcon| -> f32 {
            let mut sum = 0.0_f32;
            let mut count = 0.0_f32;
            for p in icon.pixels.as_chunks::<4>().0 {
                if p[3] > 0 {
                    sum += luma([
                        f32::from(p[2]) / 255.0,
                        f32::from(p[1]) / 255.0,
                        f32::from(p[0]) / 255.0,
                    ]);
                    count += 1.0;
                }
            }
            sum / count
        };
        assert!(mean_luma(&on_dark) > mean_luma(&on_light) + 0.1);
    }

    #[test]
    fn monochrome_keeps_alpha_and_stays_near_neutral_chroma() {
        let art = art_two_tone_folder(64);
        for dark in [false, true] {
            let out = render_look(&art, IconLook::new(IconStyle::Monochrome, dark), 64).unwrap();
            for (src, dst) in art
                .pixels
                .as_chunks::<4>()
                .0
                .iter()
                .zip(out.pixels.as_chunks::<4>().0)
            {
                assert_eq!(src[3], dst[3], "monochrome must preserve alpha exactly");
                if dst[3] > 0 {
                    let max_c = dst[0].max(dst[1]).max(dst[2]);
                    let min_c = dst[0].min(dst[1]).min(dst[2]);
                    assert!(
                        max_c - min_c <= 10,
                        "monochrome chroma exceeded cool tint: {dst:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn transparent_pixels_are_zeroed_and_plate_edge_alpha_rises_monotonically() {
        let art = art_two_tone_folder(64);
        for style in NON_ORIGINAL {
            let out = render_look(&art, IconLook::new(style, true), 64).unwrap();
            for p in out.pixels.as_chunks::<4>().0 {
                if p[3] == 0 {
                    assert_eq!(*p, [0, 0, 0, 0], "zero-alpha pixel must have zero RGB");
                }
            }
        }

        for style in [IconStyle::Round, IconStyle::Squircle] {
            let out = render_look(&art, IconLook::new(style, false), 64).unwrap();
            let px = out.pixels.as_chunks::<4>().0;
            let mut prev = 0u8;
            for d in 0..32 {
                let a = px[d * 64 + d][3];
                assert!(
                    a >= prev,
                    "{style:?} diagonal alpha dropped at {d}: {prev} -> {a}"
                );
                prev = a;
            }
            assert_eq!(prev, 255);
        }
    }

    #[test]
    fn small_source_enlarges_to_requested_edge() {
        let small = art_tile_with_white_glyph(32);
        let out = render_look(&small, IconLook::new(IconStyle::Squircle, false), 128).unwrap();
        assert_eq!(out.width, 128);
        assert_eq!(out.height, 128);
        assert_eq!(out.pixels.len(), 128 * 128 * 4);
    }

    #[test]
    fn degenerate_inputs_never_panic() {
        let single_px_1x1 = make_icon(1, |_, _, _| [200, 120, 40, 255]);
        let two_by_two = make_icon(2, |x, y, _| {
            if x == 0 && y == 0 {
                [255, 255, 255, 255]
            } else {
                [0, 0, 0, 0]
            }
        });
        let sixteen = art_two_tone_folder(16);
        let single_visible_in_32 = make_icon(32, |x, y, _| {
            if x == 16 && y == 16 {
                [10, 200, 250, 255]
            } else {
                [0, 0, 0, 0]
            }
        });
        let flat_colour = make_icon(32, |_, _, _| [120, 120, 120, 255]);

        for art in [
            &single_px_1x1,
            &two_by_two,
            &sixteen,
            &single_visible_in_32,
            &flat_colour,
        ] {
            for style in NON_ORIGINAL {
                let _ = render_look(art, IconLook::new(style, true), art.width);
            }
        }

        // Rejected inputs return None cleanly.
        let empty = RawIcon {
            width: 0,
            height: 0,
            pixels: Arc::from(Vec::new()),
        };
        let non_square = RawIcon {
            width: 16,
            height: 32,
            pixels: Arc::from(vec![255u8; 16 * 32 * 4]),
        };
        let mis_sized = RawIcon {
            width: 16,
            height: 16,
            pixels: Arc::from(vec![255u8; 16]),
        };
        let transparent = RawIcon {
            width: 16,
            height: 16,
            pixels: Arc::from(vec![0u8; 16 * 16 * 4]),
        };
        let oversized = RawIcon {
            width: 513,
            height: 513,
            pixels: Arc::from(vec![255u8; 513 * 513 * 4]),
        };
        let look = IconLook::new(IconStyle::Neon, false);
        for bad in [&empty, &non_square, &mis_sized, &transparent, &oversized] {
            assert!(bake(bad, look, 64).is_none());
            assert!(baked(bad, look, 64).is_none());
        }
        assert!(bake(&sixteen, IconLook::new(IconStyle::Original, false), 64).is_none());
    }

    #[test]
    fn lru_cache_hits_misses_evicts_and_remembers_unusable_art() {
        let icon_a = art_coloured_disc(16);
        let icon_b = art_white_mark(16);
        let icon_c = art_black_mark(16);
        let look = IconLook::new(IconStyle::Round, false);

        let (key_a, edge) = validate_and_key(&icon_a, look, 16).unwrap();
        let (key_b, _) = validate_and_key(&icon_b, look, 16).unwrap();
        let (key_c, _) = validate_and_key(&icon_c, look, 16).unwrap();
        assert_ne!(key_a, key_b);

        let baked_a = render_look(&icon_a, look, edge).unwrap();
        let baked_b = render_look(&icon_b, look, edge).unwrap();
        let baked_c = render_look(&icon_c, look, edge).unwrap();

        // Entry-limit eviction: capacity 2 evicts least recently used.
        let mut cache = BakeCache::new(2, 1024 * 1024);
        assert!(cache.get(key_a).is_none());
        cache.insert(key_a, Some(baked_a.clone()));
        assert_eq!(
            cache.get(key_a).and_then(|entry| entry.icon.as_ref()),
            Some(&baked_a)
        );
        cache.insert(key_b, Some(baked_b.clone()));
        // Touch A so B becomes least recently used.
        assert!(cache.get(key_a).is_some());
        cache.insert(key_c, Some(baked_c.clone()));
        assert!(
            cache.get(key_b).is_none(),
            "oldest entry B should be evicted"
        );
        assert!(cache.get(key_a).is_some());
        assert!(cache.get(key_c).is_some());

        // Changed pixels produce a different key and miss.
        let mut modified = icon_a.pixels.to_vec();
        modified[0] ^= 0xff;
        let icon_a_mod = RawIcon {
            width: icon_a.width,
            height: icon_a.height,
            pixels: Arc::from(modified),
        };
        let (key_a_mod, _) = validate_and_key(&icon_a_mod, look, 16).unwrap();
        assert_ne!(key_a, key_a_mod);
        assert!(cache.get(key_a_mod).is_none());

        // Byte-limit eviction: budget holds at most one 16x16 icon (1024 bytes).
        let mut byte_cache = BakeCache::new(10, 16 * 16 * 4);
        byte_cache.insert(key_a, Some(baked_a));
        byte_cache.insert(key_b, Some(baked_b));
        assert!(byte_cache.get(key_a).is_none());
        assert!(byte_cache.get(key_b).is_some());

        // Unusable art is remembered as a cache hit returning None.
        let transparent = RawIcon {
            width: 16,
            height: 16,
            pixels: Arc::from(vec![0u8; 16 * 16 * 4]),
        };
        let (key_bad, _) = validate_and_key(&transparent, look, 16).unwrap();
        cache.insert(key_bad, None);
        assert!(cache.get(key_bad).is_some_and(|entry| entry.icon.is_none()));
    }

    #[test]
    fn line_looks_draw_strokes_at_64_px() {
        let arts = [
            art_tile_with_white_glyph(64),
            art_coloured_disc(64),
            art_two_tone_folder(64),
        ];
        for art in &arts {
            let p = from_bgra(&art.pixels, 64);
            let info = analyse(&p).unwrap();
            let neon_line = trace(&p, &info, 0.9, 0.6, 0.037);
            let min_line = trace(&p, &info, 0.92, 0.88, 0.043);
            let neon_lit = neon_line.iter().filter(|&&v| v > 0.4).count();
            let min_lit = min_line.iter().filter(|&&v| v > 0.4).count();
            assert!(neon_lit >= 40, "neon trace drew too few pixels: {neon_lit}");
            assert!(
                min_lit >= 40,
                "minimal line trace drew too few pixels: {min_lit}"
            );
        }
    }

    #[test]
    fn sample_icon_produces_valid_square_art() {
        let icon = sample_icon(64);
        assert_eq!(icon.width, 64);
        assert_eq!(icon.height, 64);
        assert_eq!(icon.pixels.len(), 64 * 64 * 4);
        assert_eq!(icon.pixels[3], 0);
        assert!(icon.pixels.as_chunks::<4>().0.iter().any(|p| p[3] == 255));
    }
}
