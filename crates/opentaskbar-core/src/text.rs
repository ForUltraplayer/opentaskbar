//! Unicode-aware text folding, grapheme segmentation (including UAX #29 GB9c
//! Indic conjunct linking), truncation, secret masking, and input sanitization
//! shared across every OpenTaskbar crate.
//!
//! Display strings are never rewritten by [`fold_search_text`]: callers keep the
//! original label and only compare folded copies.

use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

/// Folds one string for case- and accent-insensitive matching.
pub fn fold_search_text(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars().flat_map(char::to_lowercase).nfkd() {
        if !is_combining_mark(ch) {
            push_folded(&mut out, ch);
        }
    }
    out
}

fn push_folded(out: &mut String, ch: char) {
    match ch {
        'ı' | 'İ' => out.push('i'),
        'ß' => out.push_str("ss"),
        'æ' => out.push_str("ae"),
        'œ' => out.push_str("oe"),
        'ø' => out.push('o'),
        'đ' | 'ð' => out.push('d'),
        'ł' => out.push('l'),
        'þ' => out.push_str("th"),
        'ħ' => out.push('h'),
        'ŋ' => out.push('n'),
        'ŧ' => out.push('t'),
        'ſ' => out.push('s'),
        'ĳ' => out.push_str("ij"),
        'ĸ' => out.push('k'),
        'ς' => out.push('σ'),
        _ => out.push(ch),
    }
}

/// True for Unicode bidi embedding/override controls (`LRE`, `RLE`, `PDF`, `LRO`, `RLO`).
#[inline]
pub const fn is_bidi_embedding_or_override(ch: char) -> bool {
    matches!(ch, '\u{202A}'..='\u{202E}')
}

/// True for Unicode bidi controls that can break out of or spoof directional isolates.
#[inline]
pub const fn is_bidi_embedding_or_isolate(ch: char) -> bool {
    matches!(ch, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

/// True for all Unicode bidi format controls (embedding, override, isolate, LRM, RLM, ALM).
#[inline]
pub const fn is_bidi_control(ch: char) -> bool {
    matches!(
        ch,
        '\u{061C}'
            | '\u{200E}'
            | '\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}'
    )
}

/// Strips control characters and bidi spoofing format controls from user input.
///
/// Use [`strip_unsafe_bidi_controls`] instead when legitimate `LRM`/`RLM`/`ALM`
/// marks in multilingual display text should be preserved.
pub fn sanitize_input_text(text: &str) -> String {
    text.chars()
        .filter(|&ch| !ch.is_control() && !is_bidi_control(ch))
        .collect()
}

/// Strips embedding/override controls (`U+202A..=U+202E`) while preserving
/// legitimate directional marks (`LRM`/`RLM`/`ALM`) and balanced content.
pub fn strip_unsafe_bidi_controls(text: &str) -> String {
    text.chars()
        .filter(|&ch| !is_bidi_embedding_or_override(ch))
        .collect()
}

/// Normalizes ASCII or Unicode decimal digits (fullwidth, Arabic-Indic,
/// Devanagari, Tamil, etc.) to ASCII `'0'..='9'`.
pub fn normalize_decimal_digit(ch: char) -> Option<char> {
    if ch.is_ascii_digit() {
        return Some(ch);
    }
    let code = ch as u32;
    let digit = match code {
        0x0660..=0x0669 => code - 0x0660, // Arabic-Indic
        0x06F0..=0x06F9 => code - 0x06F0, // Extended Arabic-Indic
        0x0966..=0x096F => code - 0x0966, // Devanagari
        0x0BE6..=0x0BEF => code - 0x0BE6, // Tamil
        0x0DE6..=0x0DEF => code - 0x0DE6, // Sinhala Lith
        0xFF10..=0xFF19 => code - 0xFF10, // Fullwidth
        _ => return None,
    };
    char::from_u32(u32::from(b'0') + digit)
}

/// Editing-only conjunct linkers outside Unicode 18.0.0 `InCB=Linker`
/// (`094D`, `09CD`, `0ACD`, `0B4D`, `0C4D`, `0D4D`). Kept separate from
/// [`grapheme_boundaries_standard`] so UAX #29 conformance and interactive
/// Indic/Sinhala editing tailoring (`hi-IN`, `ta-LK`, `si-LK`) never mix.
#[inline]
const fn is_editing_tailoring_linker(ch: char) -> bool {
    matches!(
        ch,
        '\u{0A4D}' // Gurmukhi Virama
            | '\u{0BCD}' // Tamil Virama
            | '\u{0CCD}' // Kannada Virama
            | '\u{0DCA}' // Sinhala Al-Lakuna
    )
}

/// Consonants paired with [`is_editing_tailoring_linker`] for interactive editing.
#[inline]
const fn is_editing_tailoring_consonant(ch: char) -> bool {
    matches!(
        ch as u32,
        0x0A15..=0x0A39 | 0x0A59..=0x0A5E // Gurmukhi
            | 0x0B95..=0x0BB9 // Tamil
            | 0x0C95..=0x0CB9 // Kannada
            | 0x0D9A..=0x0DC6 // Sinhala
    )
}

/// Strict Unicode UAX #29 extended grapheme cluster boundaries backed by
/// `unicode-segmentation` 1.14.0 (Unicode 18.0.0 tables).
///
/// Includes `0` and `text.len()`. Use [`grapheme_boundaries`] when applying
/// OpenTaskbar's interactive Gurmukhi/Tamil/Kannada/Sinhala editing tailoring.
pub fn grapheme_boundaries_standard(text: &str) -> Vec<usize> {
    let mut boundaries = Vec::with_capacity(text.len().min(64) + 1);
    for (idx, _) in unicode_segmentation::UnicodeSegmentation::grapheme_indices(text, true) {
        boundaries.push(idx);
    }
    if boundaries.is_empty() {
        boundaries.push(0);
    }
    if boundaries.last() != Some(&text.len()) {
        boundaries.push(text.len());
    }
    boundaries
}

/// Byte offsets where an interactive grapheme cluster may start, including `0`
/// and `text.len()`.
///
/// Delegates to [`grapheme_boundaries_standard`] (Unicode 18.0.0 UAX #29) and
/// then applies OpenTaskbar's separate editing tailoring for Gurmukhi, Tamil,
/// Kannada, and Sinhala virama/al-lakuna conjuncts (`Consonant + Linker [+ ZWJ]
/// + Consonant`) so cursor movement and deletion keep visible ligatures intact.
pub fn grapheme_boundaries(text: &str) -> Vec<usize> {
    let mut boundaries = grapheme_boundaries_standard(text);
    if text.is_ascii() || boundaries.len() <= 2 {
        return boundaries;
    }
    // Remove a standard boundary only when the preceding cluster ends with
    // `Consonant + tailoring linker [+ ZWJ]` and the next starts with a
    // matching script consonant.
    let mut i = 1usize;
    while i + 1 < boundaries.len() {
        let prev_start = boundaries[i - 1];
        let cut = boundaries[i];
        let Some(next_ch) = text[cut..].chars().next() else {
            break;
        };
        if is_editing_tailoring_consonant(next_ch) {
            let mut rev = text[prev_start..cut].chars().rev();
            let last = rev.next();
            let linker_candidate = if last == Some('\u{200D}') {
                rev.next()
            } else {
                last
            };
            if let Some(linker) = linker_candidate
                && is_editing_tailoring_linker(linker)
                && rev.next().is_some_and(is_editing_tailoring_consonant)
            {
                boundaries.remove(i);
                continue;
            }
        }
        i += 1;
    }
    boundaries
}

/// Previous grapheme-cluster boundary before `byte` (clamped to 0).
#[must_use]
pub fn prev_grapheme_boundary(text: &str, byte: usize) -> usize {
    let byte = byte.min(text.len());
    grapheme_boundaries(text)
        .into_iter()
        .rev()
        .find(|&boundary| boundary < byte)
        .unwrap_or(0)
}

/// Next grapheme-cluster boundary after `byte` (clamped to the text length).
#[must_use]
pub fn next_grapheme_boundary(text: &str, byte: usize) -> usize {
    let byte = byte.min(text.len());
    grapheme_boundaries(text)
        .into_iter()
        .find(|&boundary| boundary > byte)
        .unwrap_or(text.len())
}

/// Number of extended grapheme clusters in `text`.
#[must_use]
pub fn grapheme_count(text: &str) -> usize {
    if text.is_empty() {
        return 0;
    }
    grapheme_boundaries(text).len().saturating_sub(1)
}

/// Returns the prefix of `text` containing at most `max_graphemes` clusters,
/// never splitting a combining mark, Indic conjunct, ZWJ sequence, or surrogate.
#[must_use]
pub fn truncate_graphemes(text: &str, max_graphemes: usize) -> &str {
    if max_graphemes == 0 || text.is_empty() {
        return "";
    }
    let bounds = grapheme_boundaries(text);
    let end = bounds.get(max_graphemes).copied().unwrap_or(text.len());
    &text[..end]
}

/// Masks secret text with one `bullet` per grapheme cluster (consistent across
/// paint, accessibility, and input surfaces).
#[must_use]
pub fn mask_secret_graphemes(text: &str, bullet: char) -> String {
    let count = grapheme_count(text);
    let mut out = String::with_capacity(count * bullet.len_utf8());
    for _ in 0..count {
        out.push(bullet);
    }
    out
}

#[cfg(test)]
#[path = "../tests/unit/text_tests.rs"]
mod tests;
