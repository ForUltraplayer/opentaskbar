//! Compiles canonical translator-facing JSON catalogs into a compact,
//! zero-parse, zero-allocation binary table (`catalogs.bin`, magic `OTL3`) plus
//! typed key identifiers (`catalogs.rs`).
//!
//! Layout of `catalogs.bin` (little-endian, immutable `.rdata`):
//! - Header (52 bytes):
//!   - `[0..4]`   magic `b"OTL3"`
//!   - `[4..6]`   `num_langs: u16`
//!   - `[6..8]`   `num_keys: u16`
//!   - `[8..12]`  `entries_pos: u32` (`num_langs * num_keys` x packed `u32`: `(off << 11) | len`)
//!   - `[12..16]` `values_blob_pos: u32`
//!   - `[16..20]` `values_blob_len: u32` (exact + suffix deduplicated UTF-8 blob)
//!   - `[20..24]` `full_keys_pos: u32` (`num_keys` sorted records: `offset: u32, len: u16, id: u16`)
//!   - `[24..28]` `leaf_keys_pos: u32` (`num_keys` sorted records: `offset: u32, len: u16, id: u16`)
//!   - `[28..32]` `keys_blob_pos: u32`
//!   - `[32..36]` `keys_blob_len: u32`
//!   - `[36..38]` `num_fmt_keys: u16`
//!   - `[38..40]` `default_lang_index: u16`
//!   - `[40..44]` `fmt_key_map_pos: u32` (`num_fmt_keys` sorted `key_id: u16`)
//!   - `[44..48]` `fmt_entries_pos: u32` (`num_fmt_keys * num_langs` x packed `u32`: `(op_start << 8) | op_len`)
//!   - `[48..52]` `fmt_ops_pos: u32`     (deduplicated `u32` bytecode instructions)
//!
//! Each `fmt_op: u32` instruction encodes either:
//! - `0x8000_0000 | arg_index` (positional argument `{arg_index}`, `0..=65535`)
//! - `(rel_off << 16) | len`   (literal slice within the entry's value bytes)
//!
//! The raw JSON files remain the checked-in source of truth for translators and
//! `cargo xtask gate locale`.

// Build-time failures are intentional configuration errors: a missing, duplicate,
// or invalid catalog must abort the build instead of shipping broken text.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use serde::de::{Deserialize, Deserializer, MapAccess, Visitor};
use std::collections::{BTreeMap, HashMap};
use std::fmt::{self, Write as _};
use std::fs;
use std::path::{Path, PathBuf};

const VALUE_LEN_BITS: u32 = 11;
const VALUE_LEN_MASK: u32 = (1 << VALUE_LEN_BITS) - 1;
const VALUE_OFF_MAX: usize = 1 << (32 - VALUE_LEN_BITS);
const FMT_TAG_MASK: u32 = 0xC000_0000;
const FMT_POS_ARG_TAG: u32 = 0x8000_0000;
const FMT_NAMED_ARG_TAG: u32 = 0xC000_0000;
const FMT_NAMED_LEN_BITS: u32 = 11;
const FMT_NAMED_OFF_MAX: usize = 1 << (30 - FMT_NAMED_LEN_BITS);

/// Nested map that rejects duplicate JSON keys at both category and leaf levels.
struct StrictCatalog(BTreeMap<String, BTreeMap<String, String>>);

impl<'de> Deserialize<'de> for StrictCatalog {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct OuterVisitor;
        impl<'de> Visitor<'de> for OuterVisitor {
            type Value = BTreeMap<String, BTreeMap<String, String>>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a nested object of category -> key -> string")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut out = BTreeMap::new();
                while let Some(category) = map.next_key::<String>()? {
                    if out.contains_key(&category) {
                        return Err(serde::de::Error::custom(format!(
                            "duplicate category `{category}`"
                        )));
                    }
                    let inner = map.next_value::<StrictInner>()?.0;
                    out.insert(category, inner);
                }
                Ok(out)
            }
        }
        Ok(Self(deserializer.deserialize_map(OuterVisitor)?))
    }
}

struct StrictInner(BTreeMap<String, String>);

impl<'de> Deserialize<'de> for StrictInner {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct InnerVisitor;
        impl<'de> Visitor<'de> for InnerVisitor {
            type Value = BTreeMap<String, String>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an object mapping key names to strings")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut out = BTreeMap::new();
                while let Some(key) = map.next_key::<String>()? {
                    if out.contains_key(&key) {
                        return Err(serde::de::Error::custom(format!("duplicate key `{key}`")));
                    }
                    let val = map.next_value::<String>()?;
                    out.insert(key, val);
                }
                Ok(out)
            }
        }
        Ok(Self(deserializer.deserialize_map(InnerVisitor)?))
    }
}

/// Parses a positional (`{N}`) or named (`{name}`) template into compact `u32` ops.
///
/// Top 2 bits select the opcode:
/// - `00`: literal `(rel_off << 16) | len`
/// - `10`: positional arg `0x8000_0000 | arg_idx`
/// - `11`: named arg `0xC000_0000 | (name_off << 11) | name_len`
///
/// Returns `None` if the template has no encodable placeholders or exceeds limits.
fn compile_template(template: &str) -> Option<Vec<u32>> {
    if !template.contains('{') || template.len() > 0x3FFF {
        return None;
    }
    let mut ops: Vec<u32> = Vec::new();
    let mut saw_arg = false;
    let push_lit = |ops: &mut Vec<u32>, start: usize, end: usize| {
        if end <= start {
            return;
        }
        let len = end - start;
        if let Some(last) = ops.last_mut()
            && (*last & FMT_TAG_MASK) == 0
        {
            let prev_off = (*last >> 16) as usize;
            let prev_len = (*last & 0xFFFF) as usize;
            if prev_off + prev_len == start {
                *last = ((prev_off as u32) << 16) | ((prev_len + len) as u32);
                return;
            }
        }
        ops.push(((start as u32) << 16) | (len as u32));
    };

    let mut pos = 0usize;
    let bytes = template.as_bytes();
    while let Some(rel_start) = template[pos..].find('{') {
        let start = pos + rel_start;
        push_lit(&mut ops, pos, start);
        let after = start + 1;
        let Some(rel_end) = template[after..].find('}') else {
            push_lit(&mut ops, start, bytes.len());
            pos = bytes.len();
            break;
        };
        let end = after + rel_end;
        let token = &template[after..end];
        if let Some(inner) = token.find('{') {
            push_lit(&mut ops, start, after + inner);
            pos = after + inner;
            continue;
        }
        let is_ascii_index = !token.is_empty() && token.bytes().all(|b| b.is_ascii_digit());
        let is_ascii_ident = !token.is_empty()
            && (token.as_bytes()[0].is_ascii_alphabetic() || token.as_bytes()[0] == b'_')
            && token
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_');
        if is_ascii_index && let Ok(index) = token.parse::<u16>() {
            ops.push(FMT_POS_ARG_TAG | u32::from(index));
            saw_arg = true;
        } else if is_ascii_ident
            && after < FMT_NAMED_OFF_MAX
            && token.len() <= ((1 << FMT_NAMED_LEN_BITS) - 1)
        {
            ops.push(
                FMT_NAMED_ARG_TAG | ((after as u32) << FMT_NAMED_LEN_BITS) | token.len() as u32,
            );
            saw_arg = true;
        } else {
            push_lit(&mut ops, start, end + 1);
        }
        pos = end + 1;
    }
    push_lit(&mut ops, pos, bytes.len());
    if saw_arg && ops.len() <= 255 {
        Some(ops)
    } else {
        None
    }
}

fn write_if_changed(path: &Path, bytes: &[u8]) {
    if let Ok(existing) = fs::read(path)
        && existing == bytes
    {
        return;
    }
    fs::write(path, bytes).expect("write generated localization artifact");
}

fn main() {
    let locales_dir = PathBuf::from("locales");
    println!("cargo:rerun-if-changed=locales");
    let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR"));

    let mut catalog_paths: Vec<(String, PathBuf)> = fs::read_dir(&locales_dir)
        .expect("read the locales directory")
        .map(|entry| entry.expect("read a locale entry").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .map(|path| {
            let tag = path
                .file_stem()
                .expect("catalog file stem")
                .to_string_lossy()
                .into_owned();
            (tag, path)
        })
        .collect();
    catalog_paths.sort_by(|a, b| a.0.cmp(&b.0));

    assert!(
        !catalog_paths.is_empty(),
        "locales directory contains no JSON catalogs"
    );

    // Flatten each catalog into `category.key -> value`, rejecting duplicate keys.
    let mut catalogs: Vec<(String, BTreeMap<String, String>)> =
        Vec::with_capacity(catalog_paths.len());
    let mut key_to_cat: BTreeMap<String, String> = BTreeMap::new();
    for (tag, path) in &catalog_paths {
        println!("cargo:rerun-if-changed={}", path.display());
        let raw = fs::read_to_string(path).expect("read locale catalog");
        let parsed: StrictCatalog = serde_json::from_str(&raw)
            .unwrap_or_else(|err| panic!("invalid catalog {}: {err}", path.display()));
        let mut flat = BTreeMap::new();
        for (cat, entries) in parsed.0 {
            for (leaf, val) in entries {
                let full = format!("{cat}.{leaf}");
                if let Some(prev) = flat.insert(full.clone(), val) {
                    panic!("{tag}: duplicate flattened key {full} (prev={prev:?})");
                }
                if tag == "en-US" {
                    assert!(
                        key_to_cat.insert(leaf.clone(), cat.clone()).is_none(),
                        "en-US has duplicate leaf key `{leaf}` across categories"
                    );
                }
            }
        }
        catalogs.push((tag.clone(), flat));
    }

    // Reject `.` inside categories or leaf names so `resolve_key_id`'s
    // dot-routing invariant (`category.leaf` vs `leaf`) can never be violated.
    for (tag, flat) in &catalogs {
        for full in flat.keys() {
            assert_eq!(
                full.matches('.').count(),
                1,
                "{tag}: key `{full}` must contain exactly one dot separating category and leaf"
            );
        }
    }

    // Verify `src/i18n.rs`'s `languages!` macro matches the sorted JSON catalog
    // tags so `LocaleId` indices never silently drift from `catalogs.bin`.
    let i18n_src = fs::read_to_string("src/i18n.rs").expect("read src/i18n.rs");
    println!("cargo:rerun-if-changed=src/i18n.rs");
    let list = i18n_src
        .split("languages! {")
        .nth(1)
        .expect("src/i18n.rs must contain `languages! {` macro invocation");
    let block = list
        .split("\n}")
        .next()
        .expect("src/i18n.rs `languages! {` block must terminate with `\\n}`");
    let declared_tags: Vec<&str> = block
        .lines()
        .filter_map(|line| line.trim().strip_prefix("(\"")?.split('"').next())
        .collect();
    let disk_tags: Vec<&str> = catalogs.iter().map(|(tag, _)| tag.as_str()).collect();
    assert_eq!(
        declared_tags, disk_tags,
        "src/i18n.rs LANGUAGES order/set must match sorted locales/*.json files"
    );

    let default_lang_index = catalogs
        .iter()
        .position(|(tag, _)| tag == "en-US")
        .expect("en-US catalog must exist");

    // Canonical key order: sorted by `category.leaf`.
    let canonical_keys: Vec<(String, String)> = catalogs[default_lang_index]
        .1
        .keys()
        .map(|full| {
            let (_, leaf) = full.split_once('.').expect("category.key format");
            (full.clone(), leaf.to_owned())
        })
        .collect();

    let num_langs = u16::try_from(catalogs.len()).expect("language count fits u16");
    let num_keys = u16::try_from(canonical_keys.len()).expect("key count fits u16");
    assert!(
        catalogs.len() <= 255,
        "LocaleId encodes index in u8 (max 255 catalogs)"
    );

    // Hybrid script-group locale-contiguous emission with global exact deduplication.
    // Emitting `en-US` first and grouping locales by script family preserves
    // cache/page locality (~12x fewer en-US pages, ~6x fewer all-locale pages)
    // and DEFLATE compressibility (~98 KB smaller zip-9 vs global suffix dedup)
    // while keeping OTL3's zero-parse, zero-allocation packed u32 entries unchanged.
    const SCRIPT_GROUP_ORDER: &[&str] = &[
        "en-US",
        "de-DE",
        "nl-NL",
        "sv-SE",
        "fr-FR",
        "es-ES",
        "it-IT",
        "pt-BR",
        "pl-PL",
        "sr-Latn-RS",
        "tr-TR",
        "id-ID",
        "ru-RU",
        "uk-UA",
        "bg-BG",
        "sr-Cyrl-RS",
        "zh-CN",
        "zh-TW",
        "yue-Hant-HK",
        "ja-JP",
        "ko-KR",
        "hi-IN",
        "si-LK",
        "ta-LK",
        "ar",
    ];
    for (tag, flat) in &catalogs {
        assert_eq!(
            flat.len(),
            canonical_keys.len(),
            "{tag}: key count {} != en-US {}",
            flat.len(),
            canonical_keys.len()
        );
        for (full, _) in &canonical_keys {
            assert!(flat.contains_key(full), "{tag}: missing key {full}");
        }
    }
    let mut emit_order: Vec<usize> = Vec::with_capacity(catalogs.len());
    for wanted in SCRIPT_GROUP_ORDER {
        if let Some(idx) = catalogs.iter().position(|(tag, _)| tag == wanted) {
            emit_order.push(idx);
        }
    }
    for idx in 0..catalogs.len() {
        if !emit_order.contains(&idx) {
            emit_order.push(idx);
        }
    }

    let mut values_blob: Vec<u8> = Vec::with_capacity(1_700_000);
    let mut span_map: HashMap<&str, u32> =
        HashMap::with_capacity(catalogs.len() * canonical_keys.len());
    for li in emit_order {
        let flat = &catalogs[li].1;
        for (full, _) in &canonical_keys {
            let s = flat.get(full).expect("checked above").as_str();
            if span_map.contains_key(s) {
                continue;
            }
            let s_len = s.len();
            assert!(
                s_len <= VALUE_LEN_MASK as usize,
                "value length {s_len} exceeds 11-bit packed limit ({VALUE_LEN_MASK})"
            );
            let off = values_blob.len();
            assert!(
                off < VALUE_OFF_MAX,
                "values_blob offset {off} exceeds 21-bit packed limit ({VALUE_OFF_MAX})"
            );
            values_blob.extend_from_slice(s.as_bytes());
            let packed = ((off as u32) << VALUE_LEN_BITS) | (s_len as u32);
            span_map.insert(s, packed);
        }
    }

    let total_entries = catalogs.len() * canonical_keys.len();
    let mut packed_entries: Vec<u32> = Vec::with_capacity(total_entries);
    for (_, flat) in &catalogs {
        for (full, _) in &canonical_keys {
            let value = flat.get(full).expect("checked above").as_str();
            let packed = *span_map.get(value).expect("value interned");
            let off = (packed >> VALUE_LEN_BITS) as usize;
            let len = (packed & VALUE_LEN_MASK) as usize;
            debug_assert_eq!(&values_blob[off..off + len], value.as_bytes());
            packed_entries.push(packed);
        }
    }

    // Compile positional and named format templates into deduplicated bytecode.
    let mut fmt_key_ids: Vec<u16> = Vec::new();
    for (key_id, (full, _)) in canonical_keys.iter().enumerate() {
        let has_compiled = catalogs.iter().any(|(_, flat)| {
            flat.get(full)
                .is_some_and(|v| compile_template(v).is_some())
        });
        if has_compiled {
            fmt_key_ids.push(u16::try_from(key_id).expect("key_id fits u16"));
        }
    }
    let num_fmt_keys = u16::try_from(fmt_key_ids.len()).expect("fmt key count fits u16");
    let mut fmt_ops: Vec<u32> = Vec::new();
    let mut fmt_dedup: HashMap<Vec<u32>, u32> = HashMap::new();
    let mut fmt_entries: Vec<u32> = Vec::with_capacity(fmt_key_ids.len() * catalogs.len());
    for &key_id in &fmt_key_ids {
        let full = &canonical_keys[usize::from(key_id)].0;
        for (_, flat) in &catalogs {
            let val = flat.get(full).expect("checked above");
            if let Some(ops) = compile_template(val) {
                let op_len = ops.len();
                let op_start = if let Some(&existing) = fmt_dedup.get(&ops) {
                    existing
                } else {
                    let start = u32::try_from(fmt_ops.len()).expect("fmt_ops fits u32");
                    assert!(start < (1 << 24), "fmt_ops exceeds 24-bit start index");
                    fmt_ops.extend_from_slice(&ops);
                    fmt_dedup.insert(ops, start);
                    start
                };
                fmt_entries.push((op_start << 8) | (op_len as u32));
            } else {
                fmt_entries.push(0);
            }
        }
    }

    // Build shared keys blob (`category.leaf` once) + sorted full and leaf lookup records.
    let mut keys_blob: Vec<u8> = Vec::with_capacity(60_000);
    let mut full_records: Vec<(u32, u16, u16)> = Vec::with_capacity(canonical_keys.len());
    let mut leaf_records: Vec<(u32, u16, u16)> = Vec::with_capacity(canonical_keys.len());
    for (id, (full, leaf)) in canonical_keys.iter().enumerate() {
        let id = u16::try_from(id).expect("key id fits u16");
        let full_off = u32::try_from(keys_blob.len()).expect("keys blob fits u32");
        let full_len = u16::try_from(full.len()).expect("key name fits u16");
        keys_blob.extend_from_slice(full.as_bytes());
        let leaf_offset = full_off + u32::try_from(full.len() - leaf.len()).expect("fits u32");
        let leaf_len = u16::try_from(leaf.len()).expect("leaf name fits u16");
        full_records.push((full_off, full_len, id));
        leaf_records.push((leaf_offset, leaf_len, id));
    }
    full_records.sort_by(|a, b| {
        let sa = &keys_blob[a.0 as usize..(a.0 + u32::from(a.1)) as usize];
        let sb = &keys_blob[b.0 as usize..(b.0 + u32::from(b.1)) as usize];
        sa.cmp(sb)
    });
    leaf_records.sort_by(|a, b| {
        let sa = &keys_blob[a.0 as usize..(a.0 + u32::from(a.1)) as usize];
        let sb = &keys_blob[b.0 as usize..(b.0 + u32::from(b.1)) as usize];
        sa.cmp(sb)
    });

    // Pack binary file with 4-byte aligned sections using checked arithmetic.
    let header_len: usize = 52;
    let entries_pos = header_len;
    let entries_bytes = packed_entries
        .len()
        .checked_mul(4)
        .expect("entries size overflow");
    let values_blob_pos = entries_pos
        .checked_add(entries_bytes)
        .expect("values_blob_pos overflow");
    let values_blob_len = values_blob.len();
    let full_keys_pos = values_blob_pos
        .checked_add(values_blob_len)
        .and_then(|v| v.checked_add(3))
        .expect("full_keys_pos overflow")
        & !3;
    let full_keys_bytes = full_records
        .len()
        .checked_mul(8)
        .expect("full_keys size overflow");
    let leaf_keys_pos = full_keys_pos
        .checked_add(full_keys_bytes)
        .expect("leaf_keys_pos overflow");
    let leaf_keys_bytes = leaf_records
        .len()
        .checked_mul(8)
        .expect("leaf_keys size overflow");
    let keys_blob_pos = leaf_keys_pos
        .checked_add(leaf_keys_bytes)
        .expect("keys_blob_pos overflow");
    let keys_blob_len = keys_blob.len();
    let fmt_key_map_pos = keys_blob_pos
        .checked_add(keys_blob_len)
        .and_then(|v| v.checked_add(3))
        .expect("fmt_key_map_pos overflow")
        & !3;
    let fmt_key_map_bytes = fmt_key_ids
        .len()
        .checked_mul(2)
        .expect("fmt_key_map size overflow");
    let fmt_entries_pos = fmt_key_map_pos
        .checked_add(fmt_key_map_bytes)
        .and_then(|v| v.checked_add(3))
        .expect("fmt_entries_pos overflow")
        & !3;
    let fmt_entries_bytes = fmt_entries
        .len()
        .checked_mul(4)
        .expect("fmt_entries size overflow");
    let fmt_ops_pos = fmt_entries_pos
        .checked_add(fmt_entries_bytes)
        .expect("fmt_ops_pos overflow");
    let fmt_ops_bytes = fmt_ops.len().checked_mul(4).expect("fmt_ops size overflow");
    let total_size = fmt_ops_pos
        .checked_add(fmt_ops_bytes)
        .expect("total_size overflow");

    let mut bin = Vec::with_capacity(total_size);
    bin.extend_from_slice(b"OTL3");
    bin.extend_from_slice(&num_langs.to_le_bytes());
    bin.extend_from_slice(&num_keys.to_le_bytes());
    for field in [
        entries_pos,
        values_blob_pos,
        values_blob_len,
        full_keys_pos,
        leaf_keys_pos,
        keys_blob_pos,
        keys_blob_len,
    ] {
        bin.extend_from_slice(
            &u32::try_from(field)
                .expect("section fits u32")
                .to_le_bytes(),
        );
    }
    bin.extend_from_slice(&num_fmt_keys.to_le_bytes());
    bin.extend_from_slice(
        &u16::try_from(default_lang_index)
            .expect("default lang fits u16")
            .to_le_bytes(),
    );
    for field in [fmt_key_map_pos, fmt_entries_pos, fmt_ops_pos] {
        bin.extend_from_slice(
            &u32::try_from(field)
                .expect("section fits u32")
                .to_le_bytes(),
        );
    }
    debug_assert_eq!(bin.len(), entries_pos);
    for entry in packed_entries {
        bin.extend_from_slice(&entry.to_le_bytes());
    }
    debug_assert_eq!(bin.len(), values_blob_pos);
    bin.extend_from_slice(&values_blob);
    bin.resize(full_keys_pos, 0);
    for (off, len, id) in full_records {
        bin.extend_from_slice(&off.to_le_bytes());
        bin.extend_from_slice(&len.to_le_bytes());
        bin.extend_from_slice(&id.to_le_bytes());
    }
    debug_assert_eq!(bin.len(), leaf_keys_pos);
    for (off, len, id) in leaf_records {
        bin.extend_from_slice(&off.to_le_bytes());
        bin.extend_from_slice(&len.to_le_bytes());
        bin.extend_from_slice(&id.to_le_bytes());
    }
    debug_assert_eq!(bin.len(), keys_blob_pos);
    bin.extend_from_slice(&keys_blob);
    bin.resize(fmt_key_map_pos, 0);
    for key_id in fmt_key_ids {
        bin.extend_from_slice(&key_id.to_le_bytes());
    }
    bin.resize(fmt_entries_pos, 0);
    for entry in fmt_entries {
        bin.extend_from_slice(&entry.to_le_bytes());
    }
    debug_assert_eq!(bin.len(), fmt_ops_pos);
    for op in fmt_ops {
        bin.extend_from_slice(&op.to_le_bytes());
    }
    debug_assert_eq!(bin.len(), total_size);

    write_if_changed(&out_dir.join("catalogs.bin"), &bin);

    // Emit compact metadata + typed `Key` enum.
    let mut rs = String::with_capacity(64_000);
    rs.push_str("// Generated by crates/opentaskbar-core/build.rs — do not edit.\n");
    writeln!(rs, "pub const NUM_LANGS: usize = {num_langs};").expect("write");
    writeln!(rs, "pub const NUM_KEYS: usize = {num_keys};").expect("write");
    writeln!(
        rs,
        "pub const DEFAULT_LOCALE_INDEX: usize = {default_lang_index};"
    )
    .expect("write");
    writeln!(rs, "pub const ENTRIES_POS: usize = {entries_pos};").expect("write");
    writeln!(rs, "pub const VALUES_BLOB_POS: usize = {values_blob_pos};").expect("write");
    writeln!(rs, "pub const VALUES_BLOB_LEN: usize = {values_blob_len};").expect("write");
    writeln!(rs, "pub const FULL_KEYS_POS: usize = {full_keys_pos};").expect("write");
    writeln!(rs, "pub const LEAF_KEYS_POS: usize = {leaf_keys_pos};").expect("write");
    writeln!(rs, "pub const KEYS_BLOB_POS: usize = {keys_blob_pos};").expect("write");
    writeln!(rs, "pub const KEYS_BLOB_LEN: usize = {keys_blob_len};").expect("write");
    writeln!(rs, "pub const NUM_FMT_KEYS: usize = {num_fmt_keys};").expect("write");
    writeln!(rs, "pub const FMT_KEY_MAP_POS: usize = {fmt_key_map_pos};").expect("write");
    writeln!(rs, "pub const FMT_ENTRIES_POS: usize = {fmt_entries_pos};").expect("write");
    writeln!(rs, "pub const FMT_OPS_POS: usize = {fmt_ops_pos};").expect("write");
    writeln!(rs, "pub const CATALOG_BIN_LEN: usize = {total_size};").expect("write");
    rs.push_str("pub const LANG_TAGS: &[&str] = &[\n");
    for (tag, _) in &catalogs {
        writeln!(rs, "    \"{tag}\",").expect("write");
    }
    rs.push_str("];\n\n");
    rs.push_str("/// Compile-time verified translation key identifier.\n");
    rs.push_str("#[repr(u16)]\n");
    rs.push_str("#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]\n");
    rs.push_str("#[allow(non_camel_case_types)]\n");
    rs.push_str("pub enum Key {\n");
    for (id, (_, leaf)) in canonical_keys.iter().enumerate() {
        writeln!(rs, "    {leaf} = {id},").expect("write");
    }
    rs.push_str("}\n\n");
    rs.push_str("impl Key {\n");
    rs.push_str("    #[inline]\n");
    rs.push_str("    pub const fn id(self) -> usize {\n");
    rs.push_str("        self as usize\n");
    rs.push_str("    }\n");
    rs.push_str("}\n");

    write_if_changed(&out_dir.join("catalogs.rs"), rs.as_bytes());
}
