//! Embedded UI localization catalogs — Engine V4 (`OTL4`, unified `t()` API).
//!
//! Canonical JSON files live in `crates/opentaskbar-core/locales` and are
//! compiled at build time (`build.rs`) into a compact binary table
//! (`catalogs.bin`, magic `OTL4`) embedded in read-only executable memory
//! (`.rdata`). The default locale (`en-US`) remains uncompressed for zero
//! startup allocation and zero-cost fallback; every other locale and the
//! string-key lookup blob are independently Deflate-compressed and inflated
//! lazily on first access into bounded `OnceLock` slots.
//!
//! Public translation lookup and formatting converge on a single entry point:
//! [`t`]. It accepts typed [`Key`] values, borrowed string keys (`&str`),
//! fixed-size batches (`[Key; N]`, `[&str; N]`), component bundles
//! ([`translation_bundle!`]), explicit locale overrides, positional/named
//! formatting descriptors, and CLDR plural queries.
//!
//! Default-locale lookups perform zero JSON parsing, zero decompression, zero
//! locking, and zero heap allocation. Non-default locales inflate once on first
//! use and then serve O(1) borrowed `&'static str` slices. Active locale
//! index, writing direction, and invalidation generation are packed in a single
//! `AtomicU64`.

use flate2::read::DeflateDecoder;
use std::borrow::Cow;
use std::io::Read as _;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

#[allow(clippy::unreadable_literal)]
mod generated {
    include!(concat!(env!("OUT_DIR"), "/catalogs.rs"));
}

pub use generated::{DEFAULT_LOCALE_INDEX, Key, LANG_TAGS, NUM_KEYS, NUM_LANGS};

/// BCP 47 tag and native display name, in the order shown by the language picker.
///
/// The `languages!` macro invocation syntax is parsed by `cargo xtask gate i18n`
/// and `build.rs`.
macro_rules! languages {
    ($(($tag:literal, $name:literal)),+ $(,)?) => {
        /// BCP 47 tag and native display name, in the order shown by the language picker.
        pub const LANGUAGES: &[(&str, &str)] = &[$(($tag, $name)),+];
    };
}

languages! {
    ("ar", "العربية"),
    ("bg-BG", "Български"),
    ("de-DE", "Deutsch"),
    ("en-US", "English"),
    ("es-ES", "Español"),
    ("fr-FR", "Français"),
    ("hi-IN", "हिन्दी"),
    ("id-ID", "Bahasa Indonesia"),
    ("it-IT", "Italiano"),
    ("ja-JP", "日本語"),
    ("ko-KR", "한국어"),
    ("nl-NL", "Nederlands"),
    ("pl-PL", "Polski"),
    ("pt-BR", "Português (Brasil)"),
    ("ru-RU", "Русский"),
    ("si-LK", "සිංහල"),
    ("sr-Cyrl-RS", "Српски (ћирилица)"),
    ("sr-Latn-RS", "Srpski (latinica)"),
    ("sv-SE", "Svenska"),
    ("ta-LK", "தமிழ்"),
    ("tr-TR", "Türkçe"),
    ("uk-UA", "Українська"),
    ("yue-Hant-HK", "粵語 (香港)"),
    ("zh-CN", "中文(简体)"),
    ("zh-TW", "中文(台灣)"),
}

pub const DEFAULT_LANGUAGE: &str = "en-US";

const VALUE_LEN_BITS: u32 = 11;
const VALUE_LEN_MASK: u32 = (1 << VALUE_LEN_BITS) - 1;
const FMT_TAG_MASK: u32 = 0xC000_0000;
const FMT_POS_ARG_TAG: u32 = 0x8000_0000;
const FMT_NAMED_ARG_TAG: u32 = 0xC000_0000;
const FMT_NAMED_LEN_BITS: u32 = 11;
const FMT_NAMED_LEN_MASK: u32 = (1 << FMT_NAMED_LEN_BITS) - 1;

/// Compact immutable handle for one embedded catalog.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LocaleId(u8);

impl LocaleId {
    pub const fn index(self) -> usize {
        self.0 as usize
    }

    pub const fn tag(self) -> &'static str {
        LANGUAGES[self.0 as usize].0
    }

    pub const fn native_name(self) -> &'static str {
        LANGUAGES[self.0 as usize].1
    }

    #[inline]
    pub const fn direction(self) -> Direction {
        if is_rtl_tag_bytes(self.tag().as_bytes()) {
            Direction::Rtl
        } else {
            Direction::Ltr
        }
    }
}

/// Consistent snapshot of active locale, direction, and invalidation generation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocaleSnapshot {
    locale: LocaleId,
    direction: Direction,
    generation: u64,
}

impl LocaleSnapshot {
    /// Captures active locale, direction, and generation in one atomic `Acquire` load.
    #[inline]
    pub fn current() -> Self {
        let (idx, direction, generation) = current_state_full();
        Self {
            locale: LocaleId(idx as u8),
            direction,
            generation,
        }
    }

    /// Creates a snapshot targeting an explicit locale tag (falling back to `en-US`).
    /// `generation == 0` marks an explicit override that must not poison `LocaleCache`.
    #[inline]
    pub fn for_culture(culture: &str) -> Self {
        let idx = resolve_index(culture).unwrap_or(DEFAULT_LOCALE_INDEX);
        Self {
            locale: LocaleId(idx as u8),
            direction: Direction::from_locale(culture),
            generation: 0,
        }
    }

    #[inline]
    pub const fn locale(self) -> LocaleId {
        self.locale
    }

    #[inline]
    pub const fn direction(self) -> Direction {
        self.direction
    }

    #[inline]
    pub const fn generation(self) -> u64 {
        self.generation
    }

    #[inline]
    pub const fn is_override(self) -> bool {
        self.generation == 0
    }
}

/// Component-local cache that recomputes `T` only when the active locale changes.
///
/// No global cache or lock is maintained: each component owns its resolved state.
#[derive(Clone, Debug)]
pub struct LocaleCache<T> {
    generation: u64,
    value: Option<T>,
}

impl<T> Default for LocaleCache<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> LocaleCache<T> {
    pub const fn new() -> Self {
        Self {
            generation: 0,
            value: None,
        }
    }

    /// Returns the cached value for the active locale, invoking `build` only on
    /// first access or after a runtime language switch.
    pub fn get_or_update(&mut self, build: impl FnOnce(LocaleSnapshot) -> T) -> &T {
        let snap = LocaleSnapshot::current();
        if self.value.is_none() || self.generation == 0 || self.generation != snap.generation {
            self.value = Some(build(snap));
            self.generation = snap.generation;
        }
        // SAFETY: `self.value` is always `Some` after the branch above.
        self.value.as_ref().unwrap_or_else(|| unreachable!())
    }

    /// Marks the cached entry stale so the next lookup refreshes it.
    pub fn invalidate(&mut self) {
        self.value = None;
        self.generation = 0;
    }
}

/// Unified atomic state packing:
/// - `[0..8]`   `locale_index: u8`
/// - `[8..16]`  `is_rtl: u8`
/// - `[16..64]` `generation: u48` (monotonic, starts at `1`, wraps past `0` -> `1`)
///
/// Packing locale, direction, and generation into one `AtomicU64` makes
/// `LocaleSnapshot::current()` tear-free on all architectures (including ARM64)
/// and prevents stale `LocaleCache<T>` poisoning across concurrent switches.
static LOCALE_STATE: AtomicU64 = AtomicU64::new((DEFAULT_LOCALE_INDEX as u64) | (1u64 << 16));

const GEN_MASK: u64 = (1u64 << 48) - 1;

#[inline]
fn next_generation(prev_gen: u64) -> u64 {
    let next = (prev_gen.wrapping_add(1)) & GEN_MASK;
    if next == 0 { 1 } else { next }
}

#[inline]
fn pack_state(locale_idx: usize, rtl: bool, generation: u64) -> u64 {
    (locale_idx as u64 & 0xFF) | (u64::from(rtl) << 8) | ((generation & GEN_MASK) << 16)
}

#[inline]
fn current_state_full() -> (usize, Direction, u64) {
    let raw = LOCALE_STATE.load(Ordering::Acquire);
    let idx = (raw & 0xFF) as usize;
    let safe_idx = if idx < LANGUAGES.len() {
        idx
    } else {
        DEFAULT_LOCALE_INDEX
    };
    let dir = if ((raw >> 8) & 0xFF) != 0 {
        Direction::Rtl
    } else {
        Direction::Ltr
    };
    let generation = (raw >> 16) & GEN_MASK;
    (safe_idx, dir, generation)
}

/// Current locale change generation for UI invalidation checks.
#[inline]
pub fn locale_generation() -> u32 {
    ((LOCALE_STATE.load(Ordering::Acquire) >> 16) & GEN_MASK) as u32
}

/// Embedded immutable catalog table (`catalogs.bin`, magic `OTL4`).
static CATALOG_BIN: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/catalogs.bin"));

const MAX_LOCALE_RAW_LEN: usize = 256 * 1024;
const MAX_KEYS_RAW_LEN: usize = 256 * 1024;

struct LoadedLocale {
    raw: Box<[u8]>,
    entries: Box<[u32]>,
}

static LOCALE_SLOTS: [OnceLock<Option<LoadedLocale>>; NUM_LANGS] =
    [const { OnceLock::new() }; NUM_LANGS];
static KEYS_BLOB: OnceLock<Option<Box<[u8]>>> = OnceLock::new();

#[inline]
fn read_u16_le(bytes: &[u8], pos: usize) -> Option<u16> {
    let end = pos.checked_add(2)?;
    let slice = bytes.get(pos..end)?;
    Some(u16::from_le_bytes([slice[0], slice[1]]))
}

#[inline]
fn read_u32_le(bytes: &[u8], pos: usize) -> Option<u32> {
    let end = pos.checked_add(4)?;
    let slice = bytes.get(pos..end)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

#[derive(Clone, Copy)]
struct TableHeader {
    num_langs: usize,
    num_keys: usize,
    full_keys_pos: usize,
    leaf_keys_pos: usize,
    keys_comp_pos: usize,
    keys_comp_len: usize,
    keys_raw_len: usize,
    num_fmt_keys: usize,
    fmt_key_map_pos: usize,
    fmt_entries_pos: usize,
    fmt_ops_pos: usize,
}

/// Compile-time validated header snapshot (zero runtime header parsing, zero `unsafe`).
const TABLE_HEADER: TableHeader = TableHeader {
    num_langs: generated::NUM_LANGS,
    num_keys: generated::NUM_KEYS,
    full_keys_pos: generated::FULL_KEYS_POS,
    leaf_keys_pos: generated::LEAF_KEYS_POS,
    keys_comp_pos: generated::KEYS_COMP_POS,
    keys_comp_len: generated::KEYS_COMP_LEN,
    keys_raw_len: generated::KEYS_RAW_LEN,
    num_fmt_keys: generated::NUM_FMT_KEYS,
    fmt_key_map_pos: generated::FMT_KEY_MAP_POS,
    fmt_entries_pos: generated::FMT_ENTRIES_POS,
    fmt_ops_pos: generated::FMT_OPS_POS,
};

const _: () = {
    assert!(CATALOG_BIN.len() == generated::CATALOG_BIN_LEN);
    assert!(CATALOG_BIN.len() >= 64);
    assert!(CATALOG_BIN[0] == b'O');
    assert!(CATALOG_BIN[1] == b'T');
    assert!(CATALOG_BIN[2] == b'L');
    assert!(CATALOG_BIN[3] == b'4');
    assert!(generated::LOCALE_DIR_POS >= 64);
    assert!(
        generated::LOCALE_DIR_POS + generated::NUM_LANGS * 12 <= generated::DEFAULT_ENTRIES_POS
    );
    assert!(
        generated::DEFAULT_ENTRIES_POS + generated::NUM_KEYS * 4 <= generated::DEFAULT_VALUES_POS
    );
    assert!(
        generated::DEFAULT_VALUES_POS + generated::DEFAULT_VALUES_LEN
            <= generated::LOCALE_BLOBS_POS
    );
    assert!(generated::LOCALE_BLOBS_POS + generated::LOCALE_BLOBS_LEN <= generated::FULL_KEYS_POS);
    assert!(generated::FULL_KEYS_POS + generated::NUM_KEYS * 8 <= generated::LEAF_KEYS_POS);
    assert!(generated::LEAF_KEYS_POS + generated::NUM_KEYS * 8 <= generated::KEYS_COMP_POS);
    assert!(generated::KEYS_COMP_POS + generated::KEYS_COMP_LEN <= generated::FMT_KEY_MAP_POS);
    assert!(generated::KEYS_RAW_LEN <= MAX_KEYS_RAW_LEN);
    assert!(generated::FMT_KEY_MAP_POS + generated::NUM_FMT_KEYS * 2 <= generated::FMT_ENTRIES_POS);
    assert!(
        generated::FMT_ENTRIES_POS + generated::NUM_FMT_KEYS * generated::NUM_LANGS * 4
            <= generated::FMT_OPS_POS
    );
    assert!(generated::FMT_OPS_POS <= generated::CATALOG_BIN_LEN);
};

#[inline]
const fn table_header() -> Option<TableHeader> {
    Some(TABLE_HEADER)
}

fn decode_bounded_deflate(
    compressed: &[u8],
    expected_raw_len: usize,
    max_raw_len: usize,
) -> Option<Box<[u8]>> {
    if expected_raw_len > max_raw_len {
        return None;
    }
    let limit = u64::try_from(expected_raw_len).ok()?.checked_add(1)?;
    let mut decoder = DeflateDecoder::new(compressed).take(limit);
    let mut raw = Vec::with_capacity(expected_raw_len);
    decoder.read_to_end(&mut raw).ok()?;
    if raw.len() != expected_raw_len {
        return None;
    }
    Some(raw.into_boxed_slice())
}

fn parse_locale_entries(raw: &[u8], num_keys: usize) -> Option<Box<[u32]>> {
    if raw.last() != Some(&0) {
        return None;
    }
    let mut entries = Vec::with_capacity(num_keys);
    let mut start = 0usize;
    for (idx, &byte) in raw.iter().enumerate() {
        if byte != 0 {
            continue;
        }
        let len = idx.checked_sub(start)?;
        if len > VALUE_LEN_MASK as usize || start >= (1usize << (32 - VALUE_LEN_BITS)) {
            return None;
        }
        std::str::from_utf8(raw.get(start..idx)?).ok()?;
        entries.push(((start as u32) << VALUE_LEN_BITS) | (len as u32));
        start = idx.checked_add(1)?;
    }
    if entries.len() != num_keys || start != raw.len() {
        return None;
    }
    Some(entries.into_boxed_slice())
}

fn decode_locale(locale_idx: usize) -> Option<LoadedLocale> {
    let dir_pos = generated::LOCALE_DIR_POS.checked_add(locale_idx.checked_mul(12)?)?;
    let comp_off = read_u32_le(CATALOG_BIN, dir_pos)? as usize;
    let comp_len = read_u32_le(CATALOG_BIN, dir_pos.checked_add(4)?)? as usize;
    let raw_len = read_u32_le(CATALOG_BIN, dir_pos.checked_add(8)?)? as usize;
    if comp_len == 0 || !(generated::NUM_KEYS..=MAX_LOCALE_RAW_LEN).contains(&raw_len) {
        return None;
    }
    let rel_end = comp_off.checked_add(comp_len)?;
    if rel_end > generated::LOCALE_BLOBS_LEN {
        return None;
    }
    let abs_start = generated::LOCALE_BLOBS_POS.checked_add(comp_off)?;
    let abs_end = generated::LOCALE_BLOBS_POS.checked_add(rel_end)?;
    let compressed = CATALOG_BIN.get(abs_start..abs_end)?;
    let raw = decode_bounded_deflate(compressed, raw_len, MAX_LOCALE_RAW_LEN)?;
    let entries = parse_locale_entries(&raw, generated::NUM_KEYS)?;
    Some(LoadedLocale { raw, entries })
}

#[inline]
fn keys_blob() -> Option<&'static [u8]> {
    KEYS_BLOB
        .get_or_init(|| {
            let hdr = table_header()?;
            let comp_end = hdr.keys_comp_pos.checked_add(hdr.keys_comp_len)?;
            let compressed = CATALOG_BIN.get(hdr.keys_comp_pos..comp_end)?;
            decode_bounded_deflate(compressed, hdr.keys_raw_len, MAX_KEYS_RAW_LEN)
        })
        .as_deref()
}

/// Returns the borrowed UTF-8 value for `(locale_idx, key_id)`.
///
/// The default locale (`en-US`) reads straight from `.rdata`; non-default
/// locales inflate once lazily into their dedicated `OnceLock` slot.
#[inline]
fn value_at(locale_idx: usize, key_id: usize) -> Option<&'static str> {
    if locale_idx >= generated::NUM_LANGS || key_id >= generated::NUM_KEYS {
        return None;
    }
    if locale_idx == generated::DEFAULT_LOCALE_INDEX {
        let entry_pos = generated::DEFAULT_ENTRIES_POS + key_id * 4;
        let packed = read_u32_le(CATALOG_BIN, entry_pos)?;
        let off = (packed >> VALUE_LEN_BITS) as usize;
        let len = (packed & VALUE_LEN_MASK) as usize;
        let end = off.checked_add(len)?;
        if end > generated::DEFAULT_VALUES_LEN {
            return None;
        }
        let blob_start = generated::DEFAULT_VALUES_POS + off;
        let blob_end = generated::DEFAULT_VALUES_POS + end;
        let slice = CATALOG_BIN.get(blob_start..blob_end)?;
        return std::str::from_utf8(slice).ok();
    }
    let loaded = LOCALE_SLOTS
        .get(locale_idx)?
        .get_or_init(|| decode_locale(locale_idx))
        .as_ref()?;
    let packed = *loaded.entries.get(key_id)?;
    let off = (packed >> VALUE_LEN_BITS) as usize;
    let len = (packed & VALUE_LEN_MASK) as usize;
    let end = off.checked_add(len)?;
    let slice = loaded.raw.get(off..end)?;
    std::str::from_utf8(slice).ok()
}

/// Finds the compiled positional format bytecode slice `(op_start, op_len)`
/// for `(locale_idx, key_id)`, if present in `OTL4`.
#[inline]
fn compiled_fmt_range(locale_idx: usize, key_id: usize) -> Option<(usize, usize, usize)> {
    let hdr = table_header()?;
    if hdr.num_fmt_keys == 0 || locale_idx >= hdr.num_langs || key_id > u16::MAX as usize {
        return None;
    }
    let target = key_id as u16;
    let mut lo = 0usize;
    let mut hi = hdr.num_fmt_keys;
    let mut fmt_slot = None;
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let k_pos = hdr.fmt_key_map_pos.checked_add(mid.checked_mul(2)?)?;
        let k = read_u16_le(CATALOG_BIN, k_pos)?;
        match k.cmp(&target) {
            std::cmp::Ordering::Equal => {
                fmt_slot = Some(mid);
                break;
            }
            std::cmp::Ordering::Less => lo = mid + 1,
            std::cmp::Ordering::Greater => hi = mid,
        }
    }
    let slot = fmt_slot?;
    let idx = slot.checked_mul(hdr.num_langs)?.checked_add(locale_idx)?;
    let entry_pos = hdr.fmt_entries_pos.checked_add(idx.checked_mul(4)?)?;
    let entry = read_u32_le(CATALOG_BIN, entry_pos)?;
    if entry == 0 {
        return None;
    }
    let op_start = (entry >> 8) as usize;
    let op_len = (entry & 0xFF) as usize;
    if op_len == 0 {
        None
    } else {
        Some((hdr.fmt_ops_pos, op_start, op_len))
    }
}

/// Executes compiled `OTL4` positional bytecode directly into `out` (zero parsing).
fn execute_compiled_fmt(
    out: &mut String,
    template: &str,
    fmt_ops_pos: usize,
    op_start: usize,
    op_len: usize,
    args: &[&str],
    isolate: bool,
) -> bool {
    let extra: usize = args
        .iter()
        .map(|a| a.len() + if isolate { 6 } else { 0 })
        .sum();
    out.reserve(template.len() + extra);
    let tpl_bytes = template.as_bytes();
    for i in 0..op_len {
        let Some(op_idx) = op_start.checked_add(i) else {
            return false;
        };
        let Some(op_off) = op_idx.checked_mul(4) else {
            return false;
        };
        let Some(op_pos) = fmt_ops_pos.checked_add(op_off) else {
            return false;
        };
        let Some(op) = read_u32_le(CATALOG_BIN, op_pos) else {
            return false;
        };
        let tag = op & FMT_TAG_MASK;
        if tag == FMT_POS_ARG_TAG {
            let arg_idx = (op & 0xFFFF) as usize;
            if let Some(value) = args.get(arg_idx) {
                push_interp_arg(out, value, isolate);
            } else {
                // Preserve out-of-range placeholder verbatim (`{5}`).
                let mut n = arg_idx;
                let mut buf = [0u8; 20];
                let mut pos = buf.len();
                loop {
                    pos -= 1;
                    buf[pos] = b'0' + (n % 10) as u8;
                    n /= 10;
                    if n == 0 {
                        break;
                    }
                }
                out.push('{');
                if let Ok(digits) = std::str::from_utf8(&buf[pos..]) {
                    out.push_str(digits);
                }
                out.push('}');
            }
        } else if tag == FMT_NAMED_ARG_TAG {
            let name_off = ((op & !FMT_TAG_MASK) >> FMT_NAMED_LEN_BITS) as usize;
            let name_len = (op & FMT_NAMED_LEN_MASK) as usize;
            let Some(name_end) = name_off.checked_add(name_len) else {
                return false;
            };
            let Some(name_slice) = tpl_bytes
                .get(name_off..name_end)
                .and_then(|b| std::str::from_utf8(b).ok())
            else {
                return false;
            };
            out.push('{');
            out.push_str(name_slice);
            out.push('}');
        } else {
            let rel_off = (op >> 16) as usize;
            let len = (op & 0xFFFF) as usize;
            let Some(end) = rel_off.checked_add(len) else {
                return false;
            };
            let Some(slice) = tpl_bytes
                .get(rel_off..end)
                .and_then(|b| std::str::from_utf8(b).ok())
            else {
                return false;
            };
            out.push_str(slice);
        }
    }
    true
}

/// Executes compiled `OTL4` named bytecode directly into `out` (zero parsing, zero HashMap).
fn execute_compiled_named_fmt(
    out: &mut String,
    template: &str,
    fmt_ops_pos: usize,
    op_start: usize,
    op_len: usize,
    args: &[(&str, &str)],
    isolate: bool,
) -> bool {
    let extra: usize = args
        .iter()
        .map(|(_, v)| v.len() + if isolate { 6 } else { 0 })
        .sum();
    out.reserve(template.len() + extra);
    let tpl_bytes = template.as_bytes();
    for i in 0..op_len {
        let Some(op_idx) = op_start.checked_add(i) else {
            return false;
        };
        let Some(op_off) = op_idx.checked_mul(4) else {
            return false;
        };
        let Some(op_pos) = fmt_ops_pos.checked_add(op_off) else {
            return false;
        };
        let Some(op) = read_u32_le(CATALOG_BIN, op_pos) else {
            return false;
        };
        let tag = op & FMT_TAG_MASK;
        if tag == FMT_NAMED_ARG_TAG {
            let name_off = ((op & !FMT_TAG_MASK) >> FMT_NAMED_LEN_BITS) as usize;
            let name_len = (op & FMT_NAMED_LEN_MASK) as usize;
            let Some(name_end) = name_off.checked_add(name_len) else {
                return false;
            };
            let Some(name_bytes) = tpl_bytes.get(name_off..name_end) else {
                return false;
            };
            if let Some((_, value)) = args.iter().find(|(k, _)| k.as_bytes() == name_bytes) {
                push_interp_arg(out, value, isolate);
            } else if let Ok(name_str) = std::str::from_utf8(name_bytes) {
                out.push('{');
                out.push_str(name_str);
                out.push('}');
            } else {
                return false;
            }
        } else if tag == FMT_POS_ARG_TAG {
            let arg_idx = (op & 0xFFFF) as usize;
            let mut n = arg_idx;
            let mut buf = [0u8; 20];
            let mut pos = buf.len();
            loop {
                pos -= 1;
                buf[pos] = b'0' + (n % 10) as u8;
                n /= 10;
                if n == 0 {
                    break;
                }
            }
            out.push('{');
            if let Ok(digits) = std::str::from_utf8(&buf[pos..]) {
                out.push_str(digits);
            }
            out.push('}');
        } else {
            let rel_off = (op >> 16) as usize;
            let len = (op & 0xFFFF) as usize;
            let Some(end) = rel_off.checked_add(len) else {
                return false;
            };
            let Some(slice) = tpl_bytes
                .get(rel_off..end)
                .and_then(|b| std::str::from_utf8(b).ok())
            else {
                return false;
            };
            out.push_str(slice);
        }
    }
    true
}

/// Binary-searches a sorted key-record table (`offset: u32, len: u16, id: u16`).
fn find_key_in_table(
    table_pos: usize,
    count: usize,
    keys_blob: &[u8],
    query: &[u8],
) -> Option<usize> {
    let mut lo = 0usize;
    let mut hi = count;
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let rec = table_pos.checked_add(mid.checked_mul(8)?)?;
        let off = read_u32_le(CATALOG_BIN, rec)? as usize;
        let len = usize::from(read_u16_le(CATALOG_BIN, rec.checked_add(4)?)?);
        let id = usize::from(read_u16_le(CATALOG_BIN, rec.checked_add(6)?)?);
        let name = keys_blob.get(off..off.checked_add(len)?)?;
        match name.cmp(query) {
            std::cmp::Ordering::Equal => return Some(id),
            std::cmp::Ordering::Less => lo = mid + 1,
            std::cmp::Ordering::Greater => hi = mid,
        }
    }
    None
}

/// Lazy-inflated lookup of either `"category.Key"` or legacy flat `"Key"`.
fn resolve_key_id(key: &str) -> Option<usize> {
    let hdr = table_header()?;
    let keys_blob = keys_blob()?;
    let query = key.as_bytes();
    if key.contains('.') {
        find_key_in_table(hdr.full_keys_pos, hdr.num_keys, keys_blob, query)
    } else {
        find_key_in_table(hdr.leaf_keys_pos, hdr.num_keys, keys_blob, query)
    }
}

/// Writing direction of a locale or of a run of text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Direction {
    #[default]
    Ltr,
    Rtl,
}

impl Direction {
    pub const fn is_rtl(self) -> bool {
        matches!(self, Self::Rtl)
    }

    pub const fn is_ltr(self) -> bool {
        matches!(self, Self::Ltr)
    }

    pub const fn start_is_left(self) -> bool {
        self.is_ltr()
    }

    pub fn from_locale(culture: &str) -> Self {
        let trimmed = culture.trim();
        let mut parts = trimmed.split(['-', '_']);
        let language = parts.next().unwrap_or_default();
        if let Some(second) = parts.next()
            && second.len() == 4
            && second.bytes().all(|b| b.is_ascii_alphabetic())
        {
            return if RTL_SCRIPTS.iter().any(|s| s.eq_ignore_ascii_case(second)) {
                Self::Rtl
            } else {
                Self::Ltr
            };
        }
        if RTL_LANGUAGES
            .iter()
            .any(|lang| lang.eq_ignore_ascii_case(language))
        {
            Self::Rtl
        } else {
            Self::Ltr
        }
    }

    /// Paragraph direction following UAX #9 P2/P3.
    pub fn for_text(text: &str) -> Self {
        let mut isolate_depth = 0usize;
        for ch in text.chars() {
            match ch {
                '\u{2066}' | '\u{2067}' | '\u{2068}' => {
                    isolate_depth = isolate_depth.saturating_add(1);
                }
                '\u{2069}' => {
                    isolate_depth = isolate_depth.saturating_sub(1);
                }
                _ if isolate_depth > 0 => {}
                '\u{200E}' => return Self::Ltr,
                '\u{200F}' | '\u{061C}' => return Self::Rtl,
                _ if is_rtl_strong(ch) => return Self::Rtl,
                _ if is_ltr_strong(ch) => return Self::Ltr,
                _ => {}
            }
        }
        Self::Ltr
    }
}

/// True if `text` contains any strong RTL character anywhere inside it.
pub fn contains_rtl_strong(text: &str) -> bool {
    text.chars()
        .any(|ch| ch == '\u{200F}' || ch == '\u{061C}' || is_rtl_strong(ch))
}

/// Compile-time check for embedded catalog RTL tags (matches `RTL_LANGUAGES`).
#[inline]
const fn is_rtl_tag_bytes(tag: &[u8]) -> bool {
    matches!(
        tag,
        b"ar"
            | b"arc"
            | b"ckb"
            | b"dv"
            | b"fa"
            | b"he"
            | b"iw"
            | b"khw"
            | b"ks"
            | b"lrc"
            | b"mzn"
            | b"nqo"
            | b"prs"
            | b"ps"
            | b"sd"
            | b"syr"
            | b"ug"
            | b"ur"
            | b"yi"
    )
}

const RTL_LANGUAGES: &[&str] = &[
    "ar", "arc", "ckb", "dv", "fa", "he", "iw", "khw", "ks", "lrc", "mzn", "nqo", "prs", "ps",
    "sd", "syr", "ug", "ur", "yi",
];

const RTL_SCRIPTS: &[&str] = &[
    "adlm", "arab", "hebr", "mand", "nkoo", "rohg", "samr", "syrc", "thaa", "yezi",
];

#[inline]
fn is_ltr_strong(ch: char) -> bool {
    matches!(unicode_bidi::bidi_class(ch), unicode_bidi::BidiClass::L)
}

#[inline]
fn is_rtl_strong(ch: char) -> bool {
    matches!(
        unicode_bidi::bidi_class(ch),
        unicode_bidi::BidiClass::R | unicode_bidi::BidiClass::AL
    )
}

#[inline]
fn current_state() -> (usize, Direction) {
    let (idx, dir, _) = current_state_full();
    (idx, dir)
}

#[inline]
pub fn current_locale() -> LocaleId {
    LocaleId(current_state().0 as u8)
}

#[inline]
pub fn direction() -> Direction {
    current_state().1
}

pub fn direction_for(culture: &str) -> Direction {
    Direction::from_locale(culture)
}

#[inline]
fn tag_eq_norm(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    ab.iter().zip(bb).all(|(&x, &y)| {
        let nx = if x == b'_' {
            b'-'
        } else {
            x.to_ascii_lowercase()
        };
        let ny = if y == b'_' {
            b'-'
        } else {
            y.to_ascii_lowercase()
        };
        nx == ny
    })
}

fn two_letter(culture: &str) -> &str {
    culture.split(['-', '_']).next().unwrap_or(culture)
}

const LOCALE_ALIASES: &[(&str, &str)] = &[
    ("sr-rs", "sr-Cyrl-RS"),
    ("sr-cyrl", "sr-Cyrl-RS"),
    ("sr-latn", "sr-Latn-RS"),
    ("zh-hans", "zh-CN"),
    ("zh-hant", "zh-TW"),
    ("zh-sg", "zh-CN"),
    ("zh-hk", "yue-Hant-HK"),
    ("zh-mo", "yue-Hant-HK"),
    ("zh-hant-hk", "yue-Hant-HK"),
    ("yue", "yue-Hant-HK"),
    ("ta-in", "ta-LK"),
];

pub const fn locale_aliases() -> &'static [(&'static str, &'static str)] {
    LOCALE_ALIASES
}

fn find_locale_index(tag: &str) -> Option<usize> {
    LANGUAGES
        .iter()
        .position(|(candidate, _)| *candidate == tag)
}

fn resolve_index(culture: &str) -> Option<usize> {
    let trimmed = culture.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(idx) = LANGUAGES
        .iter()
        .position(|(tag, _)| tag_eq_norm(tag, trimmed))
    {
        return Some(idx);
    }
    let mut prefix = trimmed;
    loop {
        if let Some((_, target)) = LOCALE_ALIASES
            .iter()
            .find(|(alias, _)| tag_eq_norm(alias, prefix))
        {
            return find_locale_index(target);
        }
        let Some((head, _)) = prefix.rsplit_once(['-', '_']) else {
            break;
        };
        prefix = head;
    }
    let primary = two_letter(trimmed);
    LANGUAGES
        .iter()
        .position(|(tag, _)| two_letter(tag).eq_ignore_ascii_case(primary))
}

pub fn resolve(culture: &str) -> Option<&'static str> {
    resolve_index(culture).map(|idx| LANGUAGES[idx].0)
}

pub fn resolve_locale(culture: &str) -> Option<LocaleId> {
    resolve_index(culture).map(|idx| LocaleId(idx as u8))
}

pub fn is_supported(culture: &str) -> bool {
    resolve_index(culture).is_some()
}

#[inline]
pub fn language() -> &'static str {
    LANGUAGES[current_state().0].0
}

pub fn set_language(culture: &str) -> bool {
    let Some(idx) = resolve_index(culture) else {
        return false;
    };
    set_language_index(idx);
    true
}

fn set_language_index(idx: usize) {
    let rtl = Direction::from_locale(LANGUAGES[idx].0).is_rtl();
    let target_low = pack_state(idx, rtl, 0) & 0xFFFF;
    let mut current = LOCALE_STATE.load(Ordering::Acquire);
    loop {
        if (current & 0xFFFF) == target_low {
            return;
        }
        let next_gen = next_generation((current >> 16) & GEN_MASK);
        let next = pack_state(idx, rtl, next_gen);
        match LOCALE_STATE.compare_exchange_weak(current, next, Ordering::AcqRel, Ordering::Acquire)
        {
            Ok(_) => return,
            Err(observed) => current = observed,
        }
    }
}

pub fn init(culture: Option<&str>) {
    if let Some(idx) = culture.and_then(resolve_index) {
        set_language_index(idx);
        return;
    }
    let system = system_language();
    let _: bool = set_language(&system);
}

pub fn display_name(culture: &str) -> String {
    resolve_index(culture)
        .map(|idx| LANGUAGES[idx].1)
        .map_or_else(|| culture.to_owned(), str::to_owned)
}

pub fn system_language() -> String {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Globalization::{
            GetUserDefaultLocaleName, GetUserDefaultUILanguage,
        };
        // SAFETY: `GetUserDefaultUILanguage` is a parameterless Win32 query.
        let ui_langid = unsafe { GetUserDefaultUILanguage() };
        let ui_tag = language_for_langid(ui_langid);
        let ui_primary = two_letter(ui_tag);

        let mut buffer = [0u16; 85];
        // SAFETY: `buffer` holds `buffer.len()` UTF-16 code units.
        let length = unsafe { GetUserDefaultLocaleName(buffer.as_mut_ptr(), buffer.len() as i32) };
        if length > 1 {
            let name = String::from_utf16_lossy(&buffer[..length as usize - 1]);
            if let Some(locale_tag) = resolve(&name)
                && two_letter(locale_tag).eq_ignore_ascii_case(ui_primary)
            {
                return locale_tag.to_owned();
            }
        }
        ui_tag.to_owned()
    }
    #[cfg(not(windows))]
    {
        DEFAULT_LANGUAGE.to_owned()
    }
}

fn language_for_langid(id: u16) -> &'static str {
    match id {
        0x0404 => return "zh-TW",
        0x0c04 | 0x1404 => return "yue-Hant-HK",
        0x0804 | 0x1004 => return "zh-CN",
        0x081a | 0x181a | 0x241a | 0x2c1a => return "sr-Latn-RS",
        0x281a => return "sr-Cyrl-RS",
        _ => {}
    }
    let primary = match id & 0x03ff {
        0x01 => "ar",
        0x02 => "bg",
        0x04 => "zh",
        0x07 => "de",
        0x09 => "en",
        0x0a => "es",
        0x0c => "fr",
        0x10 => "it",
        0x11 => "ja",
        0x12 => "ko",
        0x13 => "nl",
        0x15 => "pl",
        0x16 => "pt",
        0x19 => "ru",
        0x1a => "sr",
        0x1d => "sv",
        0x1f => "tr",
        0x21 => "id",
        0x22 => "uk",
        0x39 => "hi",
        0x49 => "ta",
        0x5b => "si",
        _ => "en",
    };
    LANGUAGES
        .iter()
        .find(|(tag, _)| two_letter(tag).eq_ignore_ascii_case(primary))
        .map_or(DEFAULT_LANGUAGE, |(tag, _)| tag)
}

// ---------------------------------------------------------------------------
// Internal lookup helpers (non-public outside `opentaskbar-core` in V3 final)
// ---------------------------------------------------------------------------

#[inline]
pub(crate) fn lookup_by_id(locale: LocaleId, key_id: usize) -> &'static str {
    value_at(locale.index(), key_id)
        .or_else(|| value_at(DEFAULT_LOCALE_INDEX, key_id))
        .unwrap_or("")
}

#[inline]
pub(crate) fn lookup_static_id_in_snapshot(
    snap: LocaleSnapshot,
    key: &str,
) -> Option<(usize, &'static str)> {
    let key_id = resolve_key_id(key)?;
    let text =
        value_at(snap.locale.index(), key_id).or_else(|| value_at(DEFAULT_LOCALE_INDEX, key_id))?;
    Some((key_id, text))
}

#[inline]
fn value_with_locale(locale_idx: usize, key_id: usize) -> Option<(usize, &'static str)> {
    value_at(locale_idx, key_id)
        .map(|text| (locale_idx, text))
        .or_else(|| value_at(DEFAULT_LOCALE_INDEX, key_id).map(|text| (DEFAULT_LOCALE_INDEX, text)))
}

#[inline]
pub(crate) fn format_id_with_template_into(
    out: &mut String,
    snap: LocaleSnapshot,
    key_id: usize,
    template: &str,
    args: &[&str],
    isolate: bool,
) {
    if args.is_empty() {
        out.push_str(template);
        return;
    }
    let effective_locale = if value_at(snap.locale.index(), key_id).is_some() {
        snap.locale.index()
    } else {
        DEFAULT_LOCALE_INDEX
    };
    if let Some((ops_pos, op_start, op_len)) = compiled_fmt_range(effective_locale, key_id) {
        let start_len = out.len();
        if execute_compiled_fmt(out, template, ops_pos, op_start, op_len, args, isolate) {
            return;
        }
        out.truncate(start_len);
    }
    substitute_placeholders_into(out, template, args, isolate);
}

#[inline]
pub(crate) fn lookup_static_id(locale: LocaleId, key: &str) -> Option<&'static str> {
    let key_id = resolve_key_id(key)?;
    value_at(locale.index(), key_id).or_else(|| value_at(DEFAULT_LOCALE_INDEX, key_id))
}

#[inline]
fn lookup_str_snap(snap: LocaleSnapshot, key: &str) -> &str {
    let Some(key_id) = resolve_key_id(key) else {
        return key;
    };
    value_at(snap.locale.index(), key_id)
        .or_else(|| value_at(DEFAULT_LOCALE_INDEX, key_id))
        .unwrap_or(key)
}

#[inline]
fn format_id_into(out: &mut String, snap: LocaleSnapshot, key_id: usize, args: &[&str]) {
    let Some((effective_locale, template)) = value_with_locale(snap.locale.index(), key_id) else {
        return;
    };
    if args.is_empty() {
        out.push_str(template);
        return;
    }
    let isolate = snap.direction.is_rtl() || args.iter().any(|a| contains_rtl_strong(a));
    if let Some((ops_pos, op_start, op_len)) = compiled_fmt_range(effective_locale, key_id) {
        let start_len = out.len();
        if execute_compiled_fmt(out, template, ops_pos, op_start, op_len, args, isolate) {
            return;
        }
        out.truncate(start_len);
    }
    substitute_placeholders_into(out, template, args, isolate);
}

#[inline]
fn format_str_into(out: &mut String, snap: LocaleSnapshot, key: &str, args: &[&str]) {
    if let Some(key_id) = resolve_key_id(key) {
        format_id_into(out, snap, key_id, args);
    } else {
        let isolate = snap.direction.is_rtl() || args.iter().any(|a| contains_rtl_strong(a));
        substitute_placeholders_into(out, key, args, isolate && !args.is_empty());
    }
}

// ---------------------------------------------------------------------------
// Unified V3 public API: single entry point `t(...)`
// ---------------------------------------------------------------------------

mod private {
    pub trait Sealed {}
}

/// Sealed query trait powering the unified [`t`] entry point.
pub trait TranslationQuery: private::Sealed {
    type Output;
    fn resolve(self, snap: LocaleSnapshot) -> Self::Output;
}

/// Single public translation lookup, batch, bundle, formatting, and plural entry point.
///
/// Examples:
/// - `t(Key::Save)` -> `&'static str` (O(1), zero allocation)
/// - `t("Save")` / `t(dyn_key.as_str())` -> `&str` (zero allocation)
/// - `t([Key::SettingsTitle, Key::Save, Key::Cancel])` -> `[&'static str; 3]` (one snapshot)
/// - `t(Key::Save.locale("ar"))` -> `&'static str` (explicit locale, zero allocation)
/// - `t(Key::Welcome.arg("Ali"))` -> `String` (compiled `OTL4` bytecode)
/// - `t(Key::Apps.count(5))` -> `String` (CLDR plural + locale-aware integer)
/// - `t(MyBundle)` -> component bundle resolved from a single snapshot
#[inline]
pub fn t<Q: TranslationQuery>(query: Q) -> Q::Output {
    query.resolve(LocaleSnapshot::current())
}

/// Formats `key` with positional `args` (`{0}`, `{1}`, ...).
///
/// Compatibility wrapper over [`t`] for call sites that carry the key as a
/// runtime string; prefer `t(Key::X.args(&[...]))` in new code.
#[inline]
pub fn t_fmt(key: &str, args: &[&str]) -> String {
    t(key.args(args))
}

// 1. Typed `Key` -> `&'static str` (O(1), zero-alloc).
impl private::Sealed for Key {}
impl TranslationQuery for Key {
    type Output = &'static str;
    #[inline]
    fn resolve(self, snap: LocaleSnapshot) -> &'static str {
        lookup_by_id(snap.locale, self.id())
    }
}

// 2. Dynamic / literal `&'a str` -> `&'a str` (zero-alloc, exact lifetime on miss).
impl private::Sealed for &str {}
impl<'a> TranslationQuery for &'a str {
    type Output = &'a str;
    #[inline]
    fn resolve(self, snap: LocaleSnapshot) -> &'a str {
        lookup_str_snap(snap, self)
    }
}

impl private::Sealed for &&str {}
impl<'a> TranslationQuery for &'a &'a str {
    type Output = &'a str;
    #[inline]
    fn resolve(self, snap: LocaleSnapshot) -> &'a str {
        lookup_str_snap(snap, self)
    }
}

impl private::Sealed for &String {}
impl<'a> TranslationQuery for &'a String {
    type Output = &'a str;
    #[inline]
    fn resolve(self, snap: LocaleSnapshot) -> &'a str {
        lookup_str_snap(snap, self.as_str())
    }
}

// 3. Fixed-size batch of typed keys `[Key; N]` -> `[&'static str; N]` (single snapshot).
impl<const N: usize> private::Sealed for [Key; N] {}
impl<const N: usize> TranslationQuery for [Key; N] {
    type Output = [&'static str; N];
    #[inline]
    fn resolve(self, snap: LocaleSnapshot) -> [&'static str; N] {
        self.map(|key| lookup_by_id(snap.locale, key.id()))
    }
}

// 4. Fixed-size batch of string keys `[&'a str; N]` -> `[&'a str; N]` (single snapshot).
impl<const N: usize> private::Sealed for [&str; N] {}
impl<'a, const N: usize> TranslationQuery for [&'a str; N] {
    type Output = [&'a str; N];
    #[inline]
    fn resolve(self, snap: LocaleSnapshot) -> [&'a str; N] {
        self.map(|key| lookup_str_snap(snap, key))
    }
}

/// Borrowed-first query (`Cow::Borrowed(&'static str)` on hit, `Cow::Owned` on miss).
#[derive(Clone, Copy, Debug)]
pub struct CowQuery<'a>(&'a str);
impl private::Sealed for CowQuery<'_> {}
impl TranslationQuery for CowQuery<'_> {
    type Output = Cow<'static, str>;
    #[inline]
    fn resolve(self, snap: LocaleSnapshot) -> Cow<'static, str> {
        lookup_static_id(snap.locale, self.0)
            .map_or_else(|| Cow::Owned(self.0.to_owned()), Cow::Borrowed)
    }
}

/// Sealed trait accepted by `.locale(...)` overrides (`&str`, `LocaleId`, `LocaleSnapshot`).
///
/// Passing a pre-resolved [`LocaleId`] or [`LocaleSnapshot`] skips culture-string
/// resolution completely while keeping explicit overrides marked `generation == 0`
/// so they never poison [`LocaleCache`].
pub trait LocaleOverride: private::Sealed + Copy {
    fn resolve_override(self) -> LocaleSnapshot;
}

impl LocaleOverride for &str {
    #[inline]
    fn resolve_override(self) -> LocaleSnapshot {
        LocaleSnapshot::for_culture(self)
    }
}

impl LocaleOverride for &&str {
    #[inline]
    fn resolve_override(self) -> LocaleSnapshot {
        LocaleSnapshot::for_culture(self)
    }
}

impl private::Sealed for LocaleId {}
impl LocaleOverride for LocaleId {
    #[inline]
    fn resolve_override(self) -> LocaleSnapshot {
        LocaleSnapshot {
            locale: self,
            direction: self.direction(),
            generation: 0,
        }
    }
}

impl private::Sealed for LocaleSnapshot {}
impl LocaleOverride for LocaleSnapshot {
    #[inline]
    fn resolve_override(self) -> LocaleSnapshot {
        LocaleSnapshot {
            generation: 0,
            ..self
        }
    }
}

/// Typed key with explicit locale override (`&'static str`, zero-alloc).
#[derive(Clone, Copy, Debug)]
pub struct LocaleKey<L = &'static str> {
    key: Key,
    locale: L,
}

impl<'l> LocaleKey<&'l str> {
    #[inline]
    pub const fn arg<'a>(self, value: &'a str) -> SingleArgQuery<'a, 'l> {
        SingleArgQuery {
            key: QueryKey::Typed(self.key),
            locale: Some(self.locale),
            arg: value,
        }
    }

    #[inline]
    pub const fn args<'a>(self, args: &'a [&'a str]) -> ArgsQuery<'a, 'l> {
        ArgsQuery {
            key: QueryKey::Typed(self.key),
            locale: Some(self.locale),
            args,
        }
    }

    #[inline]
    pub const fn arg_named<'a>(self, name: &'a str, value: &'a str) -> NamedQuery<'a, 'l> {
        NamedQuery {
            key: QueryKey::Typed(self.key),
            locale: Some(self.locale),
            pair: (name, value),
        }
    }

    #[inline]
    pub const fn count(self, count: i64) -> PluralQuery<'l> {
        PluralQuery {
            key: QueryKey::Typed(self.key),
            locale: Some(self.locale),
            count,
        }
    }
}

impl<L: LocaleOverride> private::Sealed for LocaleKey<L> {}
impl<L: LocaleOverride> TranslationQuery for LocaleKey<L> {
    type Output = &'static str;
    #[inline]
    fn resolve(self, _snap: LocaleSnapshot) -> &'static str {
        lookup_by_id(self.locale.resolve_override().locale, self.key.id())
    }
}

/// String key with explicit locale override (`&'a str`, zero-alloc).
#[derive(Clone, Copy, Debug)]
pub struct LocaleStr<'a, L = &'static str> {
    key: &'a str,
    locale: L,
}

impl<'a, 'l> LocaleStr<'a, &'l str> {
    #[inline]
    pub const fn arg<'v>(self, value: &'v str) -> SingleArgQuery<'v, 'l>
    where
        'a: 'v,
    {
        SingleArgQuery {
            key: QueryKey::Dynamic(self.key),
            locale: Some(self.locale),
            arg: value,
        }
    }

    #[inline]
    pub const fn args<'v>(self, args: &'v [&'v str]) -> ArgsQuery<'v, 'l>
    where
        'a: 'v,
    {
        ArgsQuery {
            key: QueryKey::Dynamic(self.key),
            locale: Some(self.locale),
            args,
        }
    }

    #[inline]
    pub const fn count(self, count: i64) -> PluralQuery<'l>
    where
        'a: 'l,
    {
        PluralQuery {
            key: QueryKey::Dynamic(self.key),
            locale: Some(self.locale),
            count,
        }
    }
}

impl<L: LocaleOverride> private::Sealed for LocaleStr<'_, L> {}
impl<'a, L: LocaleOverride> TranslationQuery for LocaleStr<'a, L> {
    type Output = &'a str;
    #[inline]
    fn resolve(self, _snap: LocaleSnapshot) -> &'a str {
        lookup_str_snap(self.locale.resolve_override(), self.key)
    }
}

#[derive(Clone, Copy, Debug)]
enum QueryKey<'a> {
    Typed(Key),
    Dynamic(&'a str),
}

/// Single-argument positional format descriptor (stack-only, zero `Vec`).
#[derive(Clone, Copy, Debug)]
pub struct SingleArgQuery<'a, 'l> {
    key: QueryKey<'a>,
    locale: Option<&'l str>,
    arg: &'a str,
}

impl<'a> SingleArgQuery<'a, '_> {
    #[inline]
    pub const fn locale<'l2>(self, locale: &'l2 str) -> SingleArgQuery<'a, 'l2> {
        SingleArgQuery {
            key: self.key,
            locale: Some(locale),
            arg: self.arg,
        }
    }

    /// Formats directly into `out` using compiled `OTL4` bytecode when available.
    #[inline]
    pub fn write_into(self, out: &mut String) {
        let snap = self
            .locale
            .map_or_else(LocaleSnapshot::current, LocaleSnapshot::for_culture);
        let args = [self.arg];
        match self.key {
            QueryKey::Typed(key) => format_id_into(out, snap, key.id(), &args),
            QueryKey::Dynamic(key) => format_str_into(out, snap, key, &args),
        }
    }
}

impl private::Sealed for SingleArgQuery<'_, '_> {}
impl TranslationQuery for SingleArgQuery<'_, '_> {
    type Output = String;
    #[inline]
    fn resolve(self, snap: LocaleSnapshot) -> String {
        let snap = self.locale.map_or(snap, LocaleSnapshot::for_culture);
        let mut out = String::new();
        let args = [self.arg];
        match self.key {
            QueryKey::Typed(key) => format_id_into(&mut out, snap, key.id(), &args),
            QueryKey::Dynamic(key) => format_str_into(&mut out, snap, key, &args),
        }
        out
    }
}

/// Multi-argument positional format descriptor (zero intermediate allocation).
#[derive(Clone, Copy, Debug)]
pub struct ArgsQuery<'a, 'l> {
    key: QueryKey<'a>,
    locale: Option<&'l str>,
    args: &'a [&'a str],
}

impl<'a> ArgsQuery<'a, '_> {
    #[inline]
    pub const fn locale<'l2>(self, locale: &'l2 str) -> ArgsQuery<'a, 'l2> {
        ArgsQuery {
            key: self.key,
            locale: Some(locale),
            args: self.args,
        }
    }

    /// Formats directly into `out` using compiled `OTL4` bytecode when available.
    #[inline]
    pub fn write_into(self, out: &mut String) {
        let snap = self
            .locale
            .map_or_else(LocaleSnapshot::current, LocaleSnapshot::for_culture);
        match self.key {
            QueryKey::Typed(key) => format_id_into(out, snap, key.id(), self.args),
            QueryKey::Dynamic(key) => format_str_into(out, snap, key, self.args),
        }
    }
}

impl private::Sealed for ArgsQuery<'_, '_> {}
impl TranslationQuery for ArgsQuery<'_, '_> {
    type Output = String;
    #[inline]
    fn resolve(self, snap: LocaleSnapshot) -> String {
        let snap = self.locale.map_or(snap, LocaleSnapshot::for_culture);
        let mut out = String::new();
        match self.key {
            QueryKey::Typed(key) => format_id_into(&mut out, snap, key.id(), self.args),
            QueryKey::Dynamic(key) => format_str_into(&mut out, snap, key, self.args),
        }
        out
    }
}

/// Single named-placeholder format descriptor (`{name}`).
#[derive(Clone, Copy, Debug)]
pub struct NamedQuery<'a, 'l> {
    key: QueryKey<'a>,
    locale: Option<&'l str>,
    pair: (&'a str, &'a str),
}

impl<'a> NamedQuery<'a, '_> {
    #[inline]
    pub const fn locale<'l2>(self, locale: &'l2 str) -> NamedQuery<'a, 'l2> {
        NamedQuery {
            key: self.key,
            locale: Some(locale),
            pair: self.pair,
        }
    }

    #[inline]
    fn write_into_snapshot(self, snap: LocaleSnapshot, out: &mut String) {
        let (effective_key, template) = match self.key {
            QueryKey::Typed(key) => {
                let id = key.id();
                value_with_locale(snap.locale.index(), id)
                    .map_or((None, ""), |(loc, text)| (Some((loc, id)), text))
            }
            QueryKey::Dynamic(key) => match resolve_key_id(key) {
                Some(id) => value_with_locale(snap.locale.index(), id)
                    .map_or((None, key), |(loc, text)| (Some((loc, id)), text)),
                None => (None, key),
            },
        };
        let isolate = snap.direction.is_rtl() || contains_rtl_strong(self.pair.1);
        if let Some((loc, id)) = effective_key
            && let Some((ops_pos, op_start, op_len)) = compiled_fmt_range(loc, id)
        {
            let start_len = out.len();
            if execute_compiled_named_fmt(
                out,
                template,
                ops_pos,
                op_start,
                op_len,
                &[self.pair],
                isolate,
            ) {
                return;
            }
            out.truncate(start_len);
        }
        substitute_named_into(out, template, &[self.pair], isolate);
    }

    #[inline]
    pub fn write_into(self, out: &mut String) {
        let snap = self
            .locale
            .map_or_else(LocaleSnapshot::current, LocaleSnapshot::for_culture);
        self.write_into_snapshot(snap, out);
    }
}

impl private::Sealed for NamedQuery<'_, '_> {}
impl TranslationQuery for NamedQuery<'_, '_> {
    type Output = String;
    #[inline]
    fn resolve(self, snap: LocaleSnapshot) -> String {
        let snap = self.locale.map_or(snap, LocaleSnapshot::for_culture);
        let mut out = String::new();
        self.write_into_snapshot(snap, &mut out);
        out
    }
}

/// CLDR plural query descriptor (`<Base><Category>`).
#[derive(Clone, Copy, Debug)]
pub struct PluralQuery<'a> {
    key: QueryKey<'a>,
    locale: Option<&'a str>,
    count: i64,
}

impl<'a> PluralQuery<'a> {
    #[inline]
    pub const fn locale(self, locale: &'a str) -> Self {
        Self {
            locale: Some(locale),
            ..self
        }
    }

    /// Formats the pluralized translation directly into `out` (zero allocation when
    /// `out` already has sufficient capacity).
    #[inline]
    pub fn write_into(self, out: &mut String) {
        let snap = self
            .locale
            .map_or_else(LocaleSnapshot::current, LocaleSnapshot::for_culture);
        let base_name = match self.key {
            QueryKey::Typed(key) => key_name(key.id()).unwrap_or(""),
            QueryKey::Dynamic(name) => name,
        };
        crate::l10n_format::t_plural_culture_in_snapshot_into(out, snap, base_name, self.count);
    }
}

impl private::Sealed for PluralQuery<'_> {}
impl TranslationQuery for PluralQuery<'_> {
    type Output = String;
    #[inline]
    fn resolve(self, snap: LocaleSnapshot) -> String {
        let snap = self.locale.map_or(snap, LocaleSnapshot::for_culture);
        let base_name = match self.key {
            QueryKey::Typed(key) => {
                // Reverse-lookup is only needed for typed plural base keys; callers
                // typically use dynamic base strings (`"TrayAppsRunning".count(n)`).
                key_name(key.id()).unwrap_or("")
            }
            QueryKey::Dynamic(name) => name,
        };
        let mut out = String::new();
        crate::l10n_format::t_plural_culture_in_snapshot_into(
            &mut out, snap, base_name, self.count,
        );
        out
    }
}

/// Returns the `leaf` key name for `key_id` (used only by typed plural base keys).
fn key_name(key_id: usize) -> Option<&'static str> {
    let hdr = table_header()?;
    let keys_blob = keys_blob()?;
    for i in 0..hdr.num_keys {
        let rec = hdr.leaf_keys_pos.checked_add(i.checked_mul(8)?)?;
        if usize::from(read_u16_le(CATALOG_BIN, rec.checked_add(6)?)?) == key_id {
            let off = read_u32_le(CATALOG_BIN, rec)? as usize;
            let len = usize::from(read_u16_le(CATALOG_BIN, rec.checked_add(4)?)?);
            return keys_blob
                .get(off..off.checked_add(len)?)
                .and_then(|b| std::str::from_utf8(b).ok());
        }
    }
    None
}

impl Key {
    #[inline]
    pub fn locale<L: LocaleOverride>(self, locale: L) -> LocaleKey<L> {
        LocaleKey { key: self, locale }
    }

    #[inline]
    pub const fn arg(self, value: &str) -> SingleArgQuery<'_, 'static> {
        SingleArgQuery {
            key: QueryKey::Typed(self),
            locale: None,
            arg: value,
        }
    }

    #[inline]
    pub const fn args<'a>(self, args: &'a [&'a str]) -> ArgsQuery<'a, 'static> {
        ArgsQuery {
            key: QueryKey::Typed(self),
            locale: None,
            args,
        }
    }

    #[inline]
    pub const fn arg_named<'a>(self, name: &'a str, value: &'a str) -> NamedQuery<'a, 'static> {
        NamedQuery {
            key: QueryKey::Typed(self),
            locale: None,
            pair: (name, value),
        }
    }

    #[inline]
    pub const fn count(self, count: i64) -> PluralQuery<'static> {
        PluralQuery {
            key: QueryKey::Typed(self),
            locale: None,
            count,
        }
    }
}

/// Extension trait adding fluent locale/formatting/plural builders to `&str` keys.
pub trait StrTranslationExt<'a>: private::Sealed {
    fn locale<L: LocaleOverride>(self, locale: L) -> LocaleStr<'a, L>;
    fn cow(self) -> CowQuery<'a>;
    fn arg(self, value: &'a str) -> SingleArgQuery<'a, 'static>;
    fn args(self, args: &'a [&'a str]) -> ArgsQuery<'a, 'static>;
    fn arg_named(self, name: &'a str, value: &'a str) -> NamedQuery<'a, 'static>;
    fn count(self, count: i64) -> PluralQuery<'a>;
}

impl<'a> StrTranslationExt<'a> for &'a str {
    #[inline]
    fn locale<L: LocaleOverride>(self, locale: L) -> LocaleStr<'a, L> {
        LocaleStr { key: self, locale }
    }

    #[inline]
    fn cow(self) -> CowQuery<'a> {
        CowQuery(self)
    }

    #[inline]
    fn arg(self, value: &'a str) -> SingleArgQuery<'a, 'static> {
        SingleArgQuery {
            key: QueryKey::Dynamic(self),
            locale: None,
            arg: value,
        }
    }

    #[inline]
    fn args(self, args: &'a [&'a str]) -> ArgsQuery<'a, 'static> {
        ArgsQuery {
            key: QueryKey::Dynamic(self),
            locale: None,
            args,
        }
    }

    #[inline]
    fn arg_named(self, name: &'a str, value: &'a str) -> NamedQuery<'a, 'static> {
        NamedQuery {
            key: QueryKey::Dynamic(self),
            locale: None,
            pair: (name, value),
        }
    }

    #[inline]
    fn count(self, count: i64) -> PluralQuery<'a> {
        PluralQuery {
            key: QueryKey::Dynamic(self),
            locale: None,
            count,
        }
    }
}

/// Marker trait for component-level translation bundles generated via
/// [`translation_bundle!`]. Resolved from a single [`LocaleSnapshot`].
pub trait TranslationBundle: private::Sealed {
    type Output;
    fn resolve_bundle(snap: LocaleSnapshot) -> Self::Output;
}

/// Wrapper passing a [`TranslationBundle`] through the unified [`t`] entry point.
#[derive(Clone, Copy, Debug)]
pub struct BundleQuery<B>(std::marker::PhantomData<B>);

impl<B: TranslationBundle> BundleQuery<B> {
    pub const fn new() -> Self {
        Self(std::marker::PhantomData)
    }
}

impl<B: TranslationBundle> Default for BundleQuery<B> {
    fn default() -> Self {
        Self::new()
    }
}

impl<B: TranslationBundle> private::Sealed for BundleQuery<B> {}
impl<B: TranslationBundle> TranslationQuery for BundleQuery<B> {
    type Output = B::Output;
    #[inline]
    fn resolve(self, snap: LocaleSnapshot) -> B::Output {
        B::resolve_bundle(snap)
    }
}

/// Declares a zero-allocation, single-snapshot component translation bundle.
///
/// Example:
/// ```ignore
/// opentaskbar_core::translation_bundle! {
///     pub struct SaveBarStrings {
///         save: Key::Save,
///         cancel: Key::Cancel,
///     }
/// }
/// let strings = loc::t(SaveBarStrings::BUNDLE);
/// ```
#[macro_export]
macro_rules! translation_bundle {
    (
        $(#[$meta:meta])*
        $vis:vis struct $name:ident {
            $($field:ident : $key:expr),+ $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug)]
        $vis struct $name {
            $($vis $field: &'static str,)+
        }

        impl $name {
            $vis const BUNDLE: $crate::i18n::BundleQuery<Self> =
                $crate::i18n::BundleQuery::new();
        }

        impl $crate::i18n::TranslationBundleSealed for $name {}
        impl $crate::i18n::TranslationBundle for $name {
            type Output = Self;
            #[inline]
            fn resolve_bundle(snap: $crate::i18n::LocaleSnapshot) -> Self {
                Self {
                    $($field: $crate::i18n::resolve_key_in_snapshot(snap, $key),)+
                }
            }
        }
    };
}

/// Re-exported sealing helper for `translation_bundle!` invocations in downstream crates.
#[doc(hidden)]
pub use private::Sealed as TranslationBundleSealed;

/// Resolves a typed [`Key`] within an already-captured [`LocaleSnapshot`] (used by
/// `translation_bundle!`).
#[doc(hidden)]
#[inline]
pub fn resolve_key_in_snapshot(snap: LocaleSnapshot, key: Key) -> &'static str {
    lookup_by_id(snap.locale, key.id())
}

// ---------------------------------------------------------------------------
// Compatibility wrappers kept `pub(crate)` during migration / removed as public
// entry points in V3.
// ---------------------------------------------------------------------------

#[cfg(test)]
pub(crate) fn tr(culture: &str, key: &str) -> String {
    t(key.locale(culture)).to_owned()
}

#[cfg(test)]
pub(crate) fn t_key(key: Key) -> &'static str {
    t(key)
}

#[cfg(test)]
pub(crate) fn t_str(key: &str) -> &str {
    t(key)
}

#[cfg(test)]
pub(crate) fn t_cow(key: &str) -> Cow<'static, str> {
    t(key.cow())
}

#[cfg(test)]
pub(crate) fn t_fmt_culture(culture: &str, key: &str, args: &[&str]) -> String {
    t(key.locale(culture).args(args))
}

#[cfg(test)]
pub(crate) fn t_fmt_into(out: &mut String, key: &str, args: &[&str]) {
    key.args(args).write_into(out);
}

/// Abbreviated weekday in the requested culture (Sunday = 0).
pub fn weekday_short(culture: &str, day_of_week: u32) -> String {
    let key = match day_of_week % 7 {
        0 => Key::WidgetWeekdayShortSun,
        1 => Key::WidgetWeekdayShortMon,
        2 => Key::WidgetWeekdayShortTue,
        3 => Key::WidgetWeekdayShortWed,
        4 => Key::WidgetWeekdayShortThu,
        5 => Key::WidgetWeekdayShortFri,
        _ => Key::WidgetWeekdayShortSat,
    };
    t(key.locale(culture)).to_owned()
}

/// Sorted catalog keys for `culture`; empty when the tag is unsupported.
pub fn keys(culture: &str) -> Vec<String> {
    if resolve_index(culture).is_none() {
        return Vec::new();
    }
    let Some(hdr) = table_header() else {
        return Vec::new();
    };
    let Some(keys_blob) = keys_blob() else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(hdr.num_keys);
    for i in 0..hdr.num_keys {
        let Some(rec) = i
            .checked_mul(8)
            .and_then(|o| hdr.full_keys_pos.checked_add(o))
        else {
            break;
        };
        let Some(len_pos) = rec.checked_add(4) else {
            break;
        };
        let (Some(off), Some(len)) = (
            read_u32_le(CATALOG_BIN, rec),
            read_u16_le(CATALOG_BIN, len_pos),
        ) else {
            break;
        };
        let start = off as usize;
        let Some(end) = start.checked_add(usize::from(len)) else {
            continue;
        };
        if let Some(name) = keys_blob
            .get(start..end)
            .and_then(|b| std::str::from_utf8(b).ok())
        {
            out.push(name.to_owned());
        }
    }
    out
}

pub fn key_count(culture: &str) -> usize {
    if resolve_index(culture).is_none() {
        return 0;
    }
    table_header().map_or(0, |hdr| hdr.num_keys)
}

#[inline]
fn push_interp_arg(out: &mut String, value: &str, isolate: bool) {
    if isolate {
        out.push('\u{2068}');
    }
    if value.is_ascii() {
        out.push_str(value);
    } else if isolate {
        for ch in value.chars() {
            if !crate::text::is_bidi_embedding_or_isolate(ch) {
                out.push(ch);
            }
        }
    } else {
        for ch in value.chars() {
            if !crate::text::is_bidi_embedding_or_override(ch) {
                out.push(ch);
            }
        }
    }
    if isolate {
        out.push('\u{2069}');
    }
}

/// Single-pass `{0}`, `{1}`, ... substitution into `out`.
pub fn substitute_placeholders_into(
    out: &mut String,
    template: &str,
    args: &[&str],
    isolate: bool,
) {
    if args.is_empty() {
        out.push_str(template);
        return;
    }
    let extra: usize = args
        .iter()
        .map(|a| a.len() + if isolate { 6 } else { 0 })
        .sum();
    out.reserve(template.len() + extra);
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('}') else {
            out.push('{');
            rest = after;
            continue;
        };
        let token = &after[..end];
        if let Some(inner) = token.find('{') {
            out.push('{');
            out.push_str(&after[..inner]);
            rest = &after[inner..];
            continue;
        }
        let is_ascii_index = !token.is_empty() && token.bytes().all(|b| b.is_ascii_digit());
        if is_ascii_index
            && let Ok(index) = token.parse::<usize>()
            && let Some(value) = args.get(index)
        {
            push_interp_arg(out, value, isolate);
        } else {
            out.push('{');
            out.push_str(&after[..=end]);
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
}

pub fn substitute_placeholders(template: &str, args: &[&str]) -> String {
    if args.is_empty() {
        return template.to_owned();
    }
    let mut result = String::new();
    substitute_placeholders_into(&mut result, template, args, false);
    result
}

pub fn substitute_placeholders_isolated(template: &str, args: &[&str]) -> String {
    if args.is_empty() {
        return template.to_owned();
    }
    let mut result = String::new();
    substitute_placeholders_into(&mut result, template, args, true);
    result
}

pub fn substitute_named_into(
    out: &mut String,
    template: &str,
    args: &[(&str, &str)],
    isolate: bool,
) {
    if args.is_empty() {
        out.push_str(template);
        return;
    }
    out.reserve(template.len() + args.len() * 8);
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('}') else {
            out.push('{');
            rest = after;
            continue;
        };
        let token = &after[..end];
        if let Some(inner) = token.find('{') {
            out.push('{');
            out.push_str(&after[..inner]);
            rest = &after[inner..];
            continue;
        }
        if let Some((_, value)) = args.iter().find(|(name, _)| *name == token) {
            push_interp_arg(out, value, isolate);
        } else {
            out.push('{');
            out.push_str(&after[..=end]);
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
}

#[cfg(test)]
#[path = "../tests/unit/i18n_tests.rs"]
mod tests;
