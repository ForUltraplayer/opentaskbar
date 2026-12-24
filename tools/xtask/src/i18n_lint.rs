//! i18n lint gate.
//!
//! `loc::t()` falls back to the key itself when a key is missing, so a typo in a
//! literal key silently renders English "KeyName" in every locale. This gate checks
//! every literal key used in Rust source against all 25 catalogs, and forbids bare
//! string literals in the text positions of UI helper calls (symbols/glyphs aside).

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::repo_root;
use crate::sources::{POLICY_CRATES, rust_files};

/// Marker words are learned from each catalog itself: the most frequent tokens that
/// occur in that locale but NOT in en-US. Adding a new language needs no lint change.
const MIN_MARKER_FREQUENCY: usize = 2;

/// Helper name → indices of arguments that are user-visible text.
const TEXT_ARGS: &[(&str, &[usize])] = &[
    ("button", &[2]),
    ("Button::with_id", &[1]),
    ("button_with_state", &[2]),
    ("card_button", &[3]),
    ("compact_card_button", &[2]),
    ("segmented_item", &[2]),
    ("live_slider", &[4]),
    ("stepper", &[3]),
    ("sidebar_nav_item", &[3]),
    ("setting_section", &[0]),
    ("setting_row", &[2]),
    ("setting_row_desc", &[2, 3]),
    ("setting_row_inner", &[3]),
    ("setting_row_stack", &[2, 3]),
    ("setting_row_stack_inner", &[2]),
    ("setting_row_with_id", &[5]),
    ("setting_row_with_id_desc", &[5, 6]),
    ("badge", &[1]),
    ("target_row", &[3]),
    ("target_row_desc", &[3, 4]),
    ("setting_slider", &[4]),
    ("dropdown_labeled", &[3]),
    ("searchable_dropdown", &[6, 7]),
    ("MenuEntry::item", &[2]),
    ("MenuEntry::destructive", &[2]),
    ("MenuEntry::submenu", &[1]),
    ("FlyoutButton::new", &[1]),
    ("FlyoutBlock::Note", &[0]),
    ("show_action_error", &[1]),
    ("open_file", &[0, 1]),
    ("save_file", &[0, 2]),
    ("open_folder", &[0]),
    ("ask_name", &[2, 3]),
    ("show_info_toast", &[1, 2]),
];

/// Detect direct locale-prefix branching in UI code. Passing the active locale
/// to an API or an explicit-culture formatter remains valid.
fn manual_language_branches(source: &str) -> Vec<usize> {
    let mut offsets = Vec::new();
    for name in ["loc::language", "i18n::language"] {
        for (offset, _) in find_calls(source, name) {
            let line_start = source[..offset].rfind('\n').map_or(0, |i| i + 1);
            if source[line_start..offset].trim_start().starts_with("//") {
                continue;
            }
            let tail: String = source[offset..]
                .chars()
                .take(160)
                .filter(|ch| !ch.is_whitespace())
                .collect();
            let Some(after) = tail.strip_prefix(name).and_then(|s| s.strip_prefix("()")) else {
                continue;
            };
            let after = after
                .strip_prefix(".to_ascii_lowercase()")
                .or_else(|| after.strip_prefix(".to_lowercase()"))
                .unwrap_or(after);
            if after.starts_with(".starts_with(\"")
                || after.starts_with(".eq_ignore_ascii_case(\"")
                || after.starts_with("==\"")
            {
                offsets.push(offset);
            }
        }
    }
    offsets
}

/// Start/Search titles are localized display data, never shell identity.
/// Detect legacy title catalogs and title-reading APIs in the detector modules.
fn shell_title_dependencies(source: &str, detector: bool) -> impl Iterator<Item = usize> + '_ {
    source.lines().enumerate().filter_map(move |(index, line)| {
        let trimmed = line.trim_start();
        let forbidden = ["START_TITLES", "SEARCH_TITLES"]
            .iter()
            .any(|name| trimmed.contains(name))
            || (detector && trimmed.contains("GetWindowTextW"));
        (!trimmed.starts_with("//") && forbidden).then_some(index + 1)
    })
}

fn line_of(text: &str, offset: usize) -> usize {
    text[..offset.min(text.len())]
        .bytes()
        .filter(|byte| *byte == b'\n')
        .count()
        + 1
}

/// Finds `name(...)` calls with their top-level argument slices and byte offsets.
fn find_calls(text: &str, name: &str) -> Vec<(usize, Vec<String>)> {
    let mut calls = Vec::new();
    let mut search = 0;
    while let Some(index) = text[search..].find(name) {
        let start = search + index;
        let boundary_before = text[..start]
            .chars()
            .next_back()
            .is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_');
        let after = text.as_bytes().get(start + name.len()).copied();
        let boundary_after = after.is_some_and(|byte| byte.is_ascii_alphanumeric() || byte == b'_');
        if boundary_before || boundary_after || after != Some(b'(') {
            search = start + name.len();
            continue;
        }
        let (args, end) = call_arguments(text, start + name.len() + 1);
        calls.push((start, args));
        search = end.max(start + name.len());
    }
    calls
}

fn call_arguments(text: &str, start: usize) -> (Vec<String>, usize) {
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    let mut arg_start = start;
    let mut args = Vec::new();
    let mut pos = arg_start;
    while pos < text.len() {
        let byte = text.as_bytes()[pos];
        if in_string {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_string = false;
            }
        } else {
            match byte {
                b'"' => in_string = true,
                b'(' | b'[' | b'{' => depth += 1,
                b')' if depth == 0 => {
                    args.push(text[arg_start..pos].trim().to_owned());
                    break;
                }
                b')' | b']' | b'}' => depth = depth.saturating_sub(1),
                b',' if depth == 0 => {
                    args.push(text[arg_start..pos].trim().to_owned());
                    arg_start = pos + 1;
                }
                _ => {}
            }
        }
        pos += 1;
    }
    (args, pos)
}

fn index_text_calls() -> HashMap<&'static str, Vec<usize>> {
    let mut index: HashMap<&str, Vec<usize>> = HashMap::new();
    for (position, (name, _)) in TEXT_ARGS.iter().enumerate() {
        let identifier = name.rsplit("::").next().unwrap_or(name);
        index.entry(identifier).or_default().push(position);
    }
    index
}

fn find_text_calls(
    text: &str,
    index: &HashMap<&str, Vec<usize>>,
) -> Vec<(usize, usize, Vec<String>)> {
    let mut calls = Vec::new();
    let mut search_after = [0; TEXT_ARGS.len()];
    for (open, _) in text.match_indices('(') {
        let bytes = text.as_bytes();
        let mut identifier_start = open;
        while identifier_start > 0
            && (bytes[identifier_start - 1].is_ascii_alphanumeric()
                || bytes[identifier_start - 1] == b'_')
        {
            identifier_start -= 1;
        }
        if identifier_start == open {
            continue;
        }
        let Some(names) = index.get(&text[identifier_start..open]) else {
            continue;
        };
        for &position in names {
            let name = TEXT_ARGS[position].0;
            let Some(start) = open.checked_sub(name.len()) else {
                continue;
            };
            if start < search_after[position]
                || !text[..open].ends_with(name)
                || text[..start]
                    .chars()
                    .next_back()
                    .is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_')
            {
                continue;
            }
            let (args, end) = call_arguments(text, open + 1);
            search_after[position] = end.max(start + name.len());
            calls.push((position, start, args));
        }
    }
    // Keep diagnostics in the same name order as the individual searches.
    calls.sort_unstable_by_key(|(position, start, _)| (*position, *start));
    calls
}

fn is_bare_literal(arg: &str) -> bool {
    let value = arg.trim();
    value.starts_with('"') && value.ends_with('"') && value.len() >= 2
}

/// Symbols such as `▲`, `▼`, `×` and glyph literals are not translatable text.
fn is_symbol(arg: &str) -> bool {
    let value = arg.trim();
    let inner = &value[1..value.len() - 1];
    inner.is_empty() || inner.starts_with("\\u{") || inner.chars().all(|ch| !ch.is_alphanumeric())
}

/// Byte offsets of bare string literals used as the `label:` field of
/// `StatRow`/`GlyphStatRow` literals. A value such as `"text".to_owned()` is
/// not bare (matching the `TEXT_ARGS` semantics) and patterns without a
/// `label:` field are ignored.
fn stat_row_bare_labels(text: &str) -> Vec<usize> {
    let bytes = text.as_bytes();
    let mut offsets = Vec::new();
    for name in ["StatRow {", "GlyphStatRow {"] {
        let mut search = 0;
        while let Some(index) = text[search..].find(name) {
            let start = search + index + name.len();
            search = start;
            // Only look at this literal: stop at the next StatRow-shaped block.
            let window_end = ["StatRow {", "GlyphStatRow {"]
                .iter()
                .filter_map(|next| text[start..].find(next).map(|found| start + found))
                .chain(std::iter::once(text.len()))
                .min()
                .unwrap_or(text.len())
                .min(start + 512);
            let Some(label_index) = text[start..window_end].find("label:") else {
                continue;
            };
            let mut pos = start + label_index + "label:".len();
            while pos < window_end && bytes[pos].is_ascii_whitespace() {
                pos += 1;
            }
            if pos >= window_end || bytes[pos] != b'"' {
                continue;
            }
            let mut end = pos + 1;
            let mut escaped = false;
            let mut closed = None;
            while end < window_end {
                let byte = bytes[end];
                if escaped {
                    escaped = false;
                } else if byte == b'\\' {
                    escaped = true;
                } else if byte == b'"' {
                    closed = Some(end);
                    break;
                }
                end += 1;
            }
            let Some(end) = closed else {
                continue;
            };
            let mut after = end + 1;
            while after < window_end && bytes[after].is_ascii_whitespace() {
                after += 1;
            }
            if after < window_end
                && matches!(bytes[after], b',' | b'}')
                && !is_symbol(&text[pos..=end])
            {
                offsets.push(pos);
            }
        }
    }
    offsets
}

fn literal_keys(text: &str) -> Vec<String> {
    let mut keys = Vec::new();
    for prefix in [
        "loc::t(",
        "i18n::t(",
        "opentaskbar_core::i18n::t(",
        "t_or(",
        "localized_or(",
        "localized(",
    ] {
        let mut search = 0;
        while let Some(index) = text[search..].find(prefix) {
            let mut pos = search + index + prefix.len();
            // Tolerate whitespace/newlines between `(` and opening quote.
            while let Some(ch) = text[pos..].chars().next() {
                if ch.is_whitespace() {
                    pos += ch.len_utf8();
                } else {
                    break;
                }
            }
            if text[pos..].starts_with('"') {
                let start = pos + 1;
                if let Some(end) = text[start..].find('"') {
                    let candidate = &text[start..start + end];
                    let after_quote = text[start + end + 1..].trim_start();
                    // Skip unit-test placeholder keys that intentionally verify missing-key fallbacks.
                    if candidate != "MissingSettingsLabelForTest" {
                        // Plural base keys (`"Base".count(n)`) expand to `<Base><Category>`.
                        if after_quote.starts_with(".count(")
                            || (after_quote.starts_with(".locale(")
                                && after_quote
                                    .split(')')
                                    .nth(1)
                                    .is_some_and(|rest| rest.trim_start().starts_with(".count(")))
                        {
                            keys.push(format!("{candidate}One"));
                        } else {
                            keys.push(candidate.to_owned());
                        }
                    }
                    search = start + end + 1;
                    continue;
                }
                break;
            }
            search = pos;
        }
    }
    // Validate string-key builder calls: `"KeyName".locale(`, `.arg(`, `.args(`, `.arg_named(`, `.count(`, `.cow(`.
    for method in [
        ".locale(",
        ".arg(",
        ".args(",
        ".arg_named(",
        ".count(",
        ".cow(",
    ] {
        let mut search = 0;
        while let Some(index) = text[search..].find(method) {
            let before = &text[..search + index];
            let line_start = before.rfind('\n').map_or(0, |i| i + 1);
            if before[line_start..].trim_start().starts_with("//") {
                search += index + method.len();
                continue;
            }
            if let Some(trimmed) = before.strip_suffix('"')
                && let Some(open) = trimmed.rfind('"')
            {
                let candidate = &trimmed[open + 1..];
                if !candidate.is_empty()
                    && candidate
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.')
                    && candidate.as_bytes()[0].is_ascii_alphabetic()
                    && candidate != "MissingSettingsLabelForTest"
                    && method != ".locale("
                {
                    if method == ".count(" {
                        keys.push(format!("{candidate}One"));
                    } else {
                        keys.push(candidate.to_owned());
                    }
                }
            }
            search += index + method.len();
        }
    }
    // Also validate typed `Key::Variant` usages (unified V3 API, including batches and bundles).
    for prefix in ["loc::Key::", "i18n::Key::", "opentaskbar_core::i18n::Key::"] {
        let mut search = 0;
        while let Some(index) = text[search..].find(prefix) {
            let start = search + index + prefix.len();
            let rest = &text[start..];
            let end = rest
                .find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
                .unwrap_or(rest.len());
            if end > 0 {
                keys.push(rest[..end].to_owned());
            }
            search = start + end;
        }
    }
    keys
}

/// Scripts that must never appear in a given locale's values.
fn foreign_script(locale: &str, value: &str) -> Option<&'static str> {
    for ch in value.chars() {
        let code = ch as u32;
        if matches!(ch, 'ı' | 'İ' | 'ş' | 'Ş' | 'ğ' | 'Ğ') && locale != "tr-TR" {
            return Some("Turkish-specific letter");
        }
        if (0x0400..=0x04FF).contains(&code)
            && !matches!(locale, "ru-RU" | "uk-UA" | "bg-BG" | "sr-Cyrl-RS")
        {
            return Some("Cyrillic");
        }
        if (0x3040..=0x30FF).contains(&code) && locale != "ja-JP" {
            return Some("Japanese kana");
        }
        if (0xAC00..=0xD7AF).contains(&code) && locale != "ko-KR" {
            return Some("Hangul");
        }
        if (0x4E00..=0x9FFF).contains(&code)
            && !matches!(
                locale,
                "ja-JP" | "ko-KR" | "zh-CN" | "zh-TW" | "yue-Hant-HK"
            )
        {
            return Some("CJK ideograph");
        }
        if (0x0370..=0x03FF).contains(&code) {
            return Some("Greek script");
        }
        if (0x0600..=0x06FF).contains(&code) && locale != "ar" {
            return Some("Arabic script");
        }
        if (0x0590..=0x05FF).contains(&code) {
            return Some("Hebrew script");
        }
        if (0x0900..=0x097F).contains(&code) && locale != "hi-IN" {
            return Some("Devanagari script");
        }
        if (0x0B80..=0x0BFF).contains(&code) && locale != "ta-LK" {
            return Some("Tamil script");
        }
        if (0x0D80..=0x0DFF).contains(&code) && locale != "si-LK" {
            return Some("Sinhala script");
        }
        if (0x0E00..=0x0E7F).contains(&code) {
            return Some("Thai script");
        }
    }
    None
}

/// Reads the one authoritative language list (`opentaskbar_core::i18n::LANGUAGES`)
/// so adding a locale never requires editing this gate.
fn locales_from_source(root: &Path, errors: &mut Vec<String>) -> Vec<String> {
    let path = root.join("crates/opentaskbar-core/src/i18n.rs");
    let Ok(source) = fs::read_to_string(path) else {
        errors.push("Cannot read i18n.rs for the language list".to_owned());
        return Vec::new();
    };
    // The list lives in the `languages!` macro invocation (which generates
    // both `LANGUAGES` and `CATALOG_SOURCES`); fall back to a literal
    // `pub const LANGUAGES` array if one is ever restored.
    let Some(list) = source
        .split("languages! {")
        .nth(1)
        .or_else(|| source.split("pub const LANGUAGES").nth(1))
    else {
        errors.push("LANGUAGES not found in i18n.rs".to_owned());
        return Vec::new();
    };
    let Some(block) = list.split("\n}").next().or_else(|| list.split("];").next()) else {
        return Vec::new();
    };
    // One entry per line: `("tag", "Native name"),`. Taking the text between the
    // first two quotes avoids being confused by parentheses inside native names
    // such as `Português (Brasil)` or `粵語 (香港)`.
    block
        .lines()
        .filter_map(|line| {
            let rest = line.trim().strip_prefix("(\"")?;
            rest.split('"').next().map(str::to_owned)
        })
        .collect()
}

fn tokens(value: &str) -> Vec<String> {
    value
        .to_lowercase()
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|token| !token.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Learns one distinctive token per locale from its own catalog: a token appearing in
/// at least MIN_MARKER_FREQUENCY values of that locale but never in en-US.
fn learn_markers(
    catalogs: &[(String, Vec<(String, String)>)],
    english: &[(String, String)],
) -> Vec<(String, Vec<String>)> {
    // Cyrillic locales share most vocabulary; marker-based cross-language detection
    // would produce false positives between Russian, Ukrainian, Bulgarian and Serbian.
    let cyrillic = |locale: &str| matches!(locale, "ru-RU" | "uk-UA" | "bg-BG" | "sr-Cyrl-RS");
    let english_words: std::collections::HashSet<String> = english
        .iter()
        .flat_map(|(_, value)| tokens(value))
        .chain(
            crate::locale_groups::CATEGORIES
                .iter()
                .map(|c| (*c).to_owned()),
        )
        .collect();
    catalogs
        .iter()
        .filter(|(locale, _)| locale != "en-US" && !cyrillic(locale))
        .map(|(locale, entries)| {
            let mut counts: std::collections::HashMap<String, usize> =
                std::collections::HashMap::new();
            for (_, value) in entries {
                for word in tokens(value) {
                    if !english_words.contains(&word)
                        && !crate::locale_groups::CATEGORIES.contains(&word.as_str())
                        && word.chars().count() >= 3
                    {
                        *counts.entry(word).or_default() += 1;
                    }
                }
            }
            let mut learned: Vec<(usize, String)> = counts
                .into_iter()
                .filter(|(_, count)| *count >= MIN_MARKER_FREQUENCY)
                .map(|(word, count)| (count, word))
                .collect();
            learned.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
            (
                locale.clone(),
                learned.into_iter().take(16).map(|(_, word)| word).collect(),
            )
        })
        .collect()
}

fn index_markers(markers: &[(String, Vec<String>)]) -> HashMap<&str, Vec<usize>> {
    let mut index: HashMap<&str, Vec<usize>> = HashMap::new();
    for (locale, (_, words)) in markers.iter().enumerate() {
        for word in words {
            index.entry(word).or_default().push(locale);
        }
    }
    index
}

fn marker_counts<'a>(
    value: &str,
    markers: &'a [(String, Vec<String>)],
    index: &HashMap<&str, Vec<usize>>,
) -> Vec<(&'a str, usize)> {
    let value_tokens = tokens(value);
    let mut counts = vec![0; markers.len()];
    for (position, token) in value_tokens.iter().enumerate() {
        if let Some(locales) = index.get(token.as_str())
            && !value_tokens[..position].contains(token)
        {
            for &locale in locales {
                counts[locale] += 1;
            }
        }
    }
    markers
        .iter()
        .zip(counts)
        .filter_map(|((locale, _), count)| (count > 0).then_some((locale.as_str(), count)))
        .collect()
}

/// Values that are legitimately identical across locales: format-only strings,
/// product names and conventional technical terms.
const SHARED_VALUE_KEYS: &[&str] = &[
    "WiFi",
    "Bluetooth",
    "WirelessBatteryConnBtFull",
    "Windows",
    "OpenTerminal",
    "GitHub",
    "SearchLabelGitHub",
    "WidgetDevResend",
    "WidgetDevLinear",
    "WidgetDevSupabase",
    "WidgetDevGitHub",
    "Dock",
    "SurfaceDock",
    "DynamicIslandTitle",
    "DynamicIslandDock",
    "DynamicIslandEmpty",
    "OpenTaskbar",
    "Ok",
    "Cancel",
    "Percent",
    "BatteryPercent",
    "OpacityPercent",
    "GpuCelsius",
    "GpuFahrenheit",
    "StatsGpuTooltip",
    "StatsGpuTooltipWithTemp",
    "FisheyeNormal",
    "FisheyeAuto",
    "AnimationFpsAuto",
    "AnimationFpsAutoWithCap",
    "AnimationFpsValue",
    "PixelsValue",
    "BackupErrorWithPath",
    "SettingsSaveErrorWithReason",
    "SettingsSearchResultLocation",
    "AiUsageStatusWithSource",
    "AiUsageEnvActiveWithVariable",
    "RestoreIgnoredCount",
    "BorderStyleRowLabel",
    "StatsCpuRamSummary",
    "HotkeyConflictPair",
    "HotkeyConflictWithDetail",
    "MillisecondsSuffix",
    "MinutesSuffix",
    "DateFormatDdMmYyyy",
    "DateFormatYyyyMmDd",
    "SpeedTestServerLine",
    "SystemInfoGpuDriver",
    "WidgetSocialYouTube",
    "WidgetTwitch",
    // Legitimate single-word cognates across Germanic/Romance/Slavic locales.
    "DeveloperDomains",
    "DeveloperRegion",
    "DeveloperContributions",
    "DeveloperWeekShort",
    "StickyNoteCountOne",
    "StickyNoteCount",
    "WidgetKick",
    "KickChannelsPlaceholder",
    "KickOfflineSection",
];

fn is_format_or_term(key: &str, value: &str) -> bool {
    let key = key.rsplit('.').next().unwrap_or(key);
    if SHARED_VALUE_KEYS.contains(&key) {
        return true;
    }
    let stripped = value
        .replace("{0}", "")
        .replace("{1}", "")
        .replace("{2}", "")
        .replace("%LOCALAPPDATA%", "")
        .trim()
        .to_owned();
    // URL, hotkey, unit/format pattern or symbol-only value.
    stripped.is_empty()
        || value.starts_with("https://")
        || value.starts_with("Win+")
        || value.starts_with("CTRL+")
        || stripped.chars().all(|ch| !ch.is_alphabetic())
}

/// Set-based allowlist of reviewed en-US-identical `(locale, key)` entries,
/// each pinned to its reviewed value by an FNV-1a fingerprint.
/// Replaces the old global count baseline (`642`) so a new untranslated string
/// can never hide behind fixing an older one (VAL-008).
#[path = "i18n_debt_allowlist.rs"]
mod debt_allowlist;

/// Checks an allowlisted catalog value against the reviewed fingerprint.
/// A changed translation, or a changed en-US source, fails instead of silently
/// staying covered by an old approval.
fn check_allowlisted_value(
    allowlist: &HashMap<(&str, &str), u64>,
    english: Option<&str>,
    locale: &str,
    key: &str,
    value: &str,
    errors: &mut Vec<String>,
) {
    let Some(&fingerprint) = allowlist.get(&(locale, key)) else {
        return;
    };
    let identical = english.is_some_and(|english| english == value);
    if !identical {
        errors.push(format!(
            "{locale}/{key}: stale allowlist entry; the value is no longer en-US-identical: {value}"
        ));
    } else if debt_allowlist::fnv1a(value) != fingerprint {
        errors.push(format!(
            "{locale}/{key}: allowlist entry was reviewed for a different value; re-review it: {value}"
        ));
    }
}

fn check_language_mix(
    catalogs: &[(String, Vec<(String, String)>)],
    english: &[(String, String)],
    markers: &[(String, Vec<String>)],
    errors: &mut Vec<String>,
) -> usize {
    let marker_index = index_markers(markers);
    let allowlist: HashMap<(&str, &str), u64> = debt_allowlist::ALLOWED_IDENTICAL
        .iter()
        .map(|&(locale, key, fingerprint)| ((locale, key), fingerprint))
        .collect();
    let english: HashMap<&str, &str> = english
        .iter()
        .map(|(key, value)| (key.as_str(), value.as_str()))
        .collect();
    let mut allowed_hits = 0usize;
    for (locale, entries) in catalogs {
        if locale == "en-US" {
            continue;
        }
        for (key, value) in entries {
            check_allowlisted_value(
                &allowlist,
                english.get(key.as_str()).copied(),
                locale,
                key,
                value,
                errors,
            );
            // Deterministic script check: independent of the statistical length
            // gates below, so even a short foreign-script value is reported.
            if let Some(script) = foreign_script(locale, value) {
                errors.push(format!(
                    "{locale}/{key}: value contains {script} outside its locale: {value}"
                ));
            }
            if value.chars().count() < 4 {
                continue;
            }
            // Untranslated values are byte-identical to en-US and contain none of this
            // locale's distinctive markers. Format strings and product names are allowed.
            if english.get(key.as_str()).is_some_and(|en| value == en)
                && !is_format_or_term(key, value)
                && !marker_counts(value, markers, &marker_index)
                    .iter()
                    .any(|(name, count)| name == locale && *count > 0)
            {
                if allowlist.contains_key(&(locale.as_str(), key.as_str())) {
                    allowed_hits += 1;
                } else {
                    errors.push(format!(
                        "{locale}/{key}: NEW en-US-identical value (not in set-based allowlist): {value}"
                    ));
                }
                continue;
            }
            if value.chars().count() < 8 {
                continue;
            }
            // These reviewed translations contain shared Romance-language vocabulary.
            // Keep the exception tied to the exact text so edits are checked again.
            if matches!(
                (locale.as_str(), key.as_str(), value.as_str()),
                (
                    "es-ES",
                    "settings.SettingDescAiUsageCursorAccount",
                    "Conecta o desconecta tu cuenta de Cursor para ver el uso."
                ) | (
                    "it-IT",
                    "other.ContentAlignmentDescription",
                    "Posiziona app e widget all'interno di una barra del dock a larghezza intera."
                ) | (
                    "es-ES",
                    "other.BurnInShiftHelp",
                    "Mueve la barra uno o dos píxeles de vez en cuando para reducir la retención de imágenes estáticas."
                ) | (
                    "es-ES",
                    "widgets.DynamicIslandUseTheme",
                    "Usar color del tema"
                ) | (
                    "es-ES",
                    "common.SearchSectionThemeSurfaces",
                    "Superficies del tema"
                ) | ("es-ES", "themes.ThemeInformation", "Información del tema")
                    | (
                        "es-ES",
                        "themes.ThemeNameInvalid",
                        "El nombre del tema debe tener entre 1 y 120 caracteres."
                    )
                    | ("es-ES", "themes.ThemeSystem", "Tema del sistema")
                    | (
                        "pt-BR",
                        "widgets.WidgetGroupsHint",
                        "Adicione aplicativos a grupos para vê-los aqui"
                    )
                    | (
                        "pt-BR",
                        "widgets.WidgetStacksHint",
                        "Adicione aplicativos a pilhas para vê-los aqui"
                    )
                    | (
                        "es-ES",
                        "dock.LauncherHotkeyDescription",
                        "Atajo de teclado para abrir la búsqueda y el lanzador de aplicaciones."
                    )
                    | (
                        "es-ES",
                        "settings.SettingDescWindowsTaskbar",
                        "Restaura la barra de tareas nativa de Windows si está oculta."
                    )
                    | (
                        "pt-BR",
                        "widgets.CryptoAssetUnavailable",
                        "Este par Spot está indisponível"
                    )
                    | (
                        "pt-BR",
                        "widgets.StockMarketExchangeDescription",
                        "Bolsa exibida para este código."
                    )
                    | (
                        "es-ES",
                        "settings.SettingsFileUnreadableReason",
                        "No se pudo leer tu archivo de configuración ({0}). El guardado está en pausa para protegerlo."
                    )
                    | (
                        "pt-BR",
                        "common.OpenCodeShowResetDesc",
                        "Mostra o tempo restante até a renovação da cota na barra de tarefas."
                    )
                    | (
                        "es-ES",
                        "dock.StartPlacementDescription",
                        "Ubicación del botón de inicio en la barra."
                    )
                    | (
                        "pt-BR",
                        "settings.SettingDescUriProtocolRegistration",
                        "Registra o esquema opentaskbar:// para o usuário atual para que inicializadores e o Executar do Windows acionem diretamente ações do OpenTaskBar."
                    )
                    // Correct Spanish; the shared Romance vocabulary trips the
                    // pt-BR marker heuristic. Pinned text, so any edit is rechecked.
                    | (
                        "es-ES",
                        "other.QuickBluetoothOff",
                        "El Bluetooth está desactivado. Actívalo para ver dispositivos."
                    )
                    // Correct Portuguese; `este` and `que` exist in both languages.
                    | (
                        "pt-BR",
                        "settings.SettingDescChipParts",
                        "Escolha o que este widget mostra no dock e em que ordem."
                    )
            ) {
                continue;
            }
            let counts = marker_counts(value, markers, &marker_index);
            let own = counts
                .iter()
                .find(|(name, _)| name == locale)
                .map_or(0, |(_, count)| *count);
            if let Some((foreign, count)) = counts
                .iter()
                .filter(|(name, _)| name != locale)
                .max_by_key(|(_, count)| *count)
                && *count >= 2
                && *count > own
            {
                errors.push(format!(
                    "{locale}/{key}: value looks like {foreign}, not {locale}: {value}"
                ));
            }
        }
    }
    allowed_hits
}

pub fn run() -> Result<String, Vec<String>> {
    run_with_policy_sources(None)
}

/// The batch gate supplies the complete policy source snapshot and reports its read errors.
pub(crate) fn run_with_policy_sources(
    policy_sources: Option<&[(PathBuf, String)]>,
) -> Result<String, Vec<String>> {
    let root = repo_root();
    let mut errors = Vec::new();

    let mut catalogs: Vec<(String, Vec<(String, String)>)> = Vec::new();
    let locales = locales_from_source(&root, &mut errors);
    if locales.is_empty() {
        errors.push("No locales parsed from opentaskbar-core/src/i18n.rs (VAL-015)".to_owned());
        return Err(errors);
    }
    for locale in &locales {
        let path = root
            .join("crates/opentaskbar-core/locales")
            .join(format!("{locale}.json"));
        // Reuse the strict catalog reader from `locale.rs`: duplicate categories or
        // keys and non-string values are rejected here too instead of last-wins.
        match crate::locale::read_catalog(&path) {
            Ok(catalog) => {
                let entries: Vec<(String, String)> = catalog
                    .into_iter()
                    .flat_map(|(category, group)| {
                        group
                            .into_iter()
                            .map(move |(key, value)| (format!("{category}.{key}"), value))
                    })
                    .collect();
                catalogs.push((locale.clone(), entries));
            }
            Err(error) => errors.push(format!("Invalid locale catalog {locale}: {error}")),
        }
    }

    let catalog_keys: Vec<_> = catalogs
        .iter()
        .map(|(locale, entries)| {
            let keys: HashSet<&str> = entries.iter().map(|(key, _)| key.as_str()).collect();
            (locale, keys)
        })
        .collect();
    let mut files = Vec::new();
    for crate_name in [
        "opentaskbar-core",
        "opentaskbar-design",
        "opentaskbar-platform",
        "opentaskbar-settings",
        "opentaskbar-ui",
        "opentaskbar-widgets",
        "opentaskbar-widgets-ui",
        "opentaskbar-app",
        "opentaskbar-shell",
    ] {
        let directory = root.join("crates").join(crate_name).join("src");
        if let Some(sources) = policy_sources.filter(|_| POLICY_CRATES.contains(&crate_name)) {
            files.extend(
                sources
                    .iter()
                    .filter(|(path, _)| path.starts_with(&directory))
                    .map(|(path, text)| (path.clone(), Some(text.as_str()))),
            );
            continue;
        }
        let mut paths = Vec::new();
        rust_files(&directory, &mut paths, &mut errors);
        files.extend(paths.into_iter().map(|path| (path, None)));
    }

    let core_sources = root.join("crates/opentaskbar-core/src");
    let shell_sources = root.join("crates/opentaskbar-shell/src");

    let mut checked_keys = 0usize;
    let mut checked_calls = 0usize;
    let text_call_index = index_text_calls();
    for (file, shared_text) in files {
        let text = match shared_text {
            Some(text) => Cow::Borrowed(text),
            None => match fs::read_to_string(&file) {
                Ok(text) => Cow::Owned(text),
                Err(error) => {
                    errors.push(format!("cannot read {}: {error}", file.display()));
                    continue;
                }
            },
        };
        let display = file.display();

        // Shell sources participate in title checks, while core sources do not.
        // Read each source once even when both checks apply.
        if !file.starts_with(&core_sources) {
            let detector = file.ends_with("flyout_reposition/discovery.rs")
                || file.ends_with("opentaskbar-platform/src/start_menu_state.rs");
            for line in shell_title_dependencies(&text, detector) {
                errors.push(format!(
                    "{display}:{line}: localized shell title dependency; use process identity"
                ));
            }
        }
        if file.starts_with(&shell_sources) {
            continue;
        }

        for offset in manual_language_branches(&text) {
            errors.push(format!(
                "{display}:{}: manual locale branch; use a translation key or an explicit-culture formatter",
                line_of(&text, offset)
            ));
        }

        for key in literal_keys(&text) {
            checked_keys += 1;
            let path = crate::locale_groups::path_for(&key);
            for (locale, keys) in &catalog_keys {
                if !keys.contains(path.as_str()) {
                    errors.push(format!("{display}: missing i18n key `{key}` in {locale}"));
                }
            }
        }

        for (position, offset, args) in find_text_calls(&text, &text_call_index) {
            let (name, indices) = TEXT_ARGS[position];
            for index in indices.iter().copied() {
                if let Some(arg) = args.get(index)
                    && is_bare_literal(arg)
                    && !is_symbol(arg)
                {
                    errors.push(format!(
                        "{display}:{}: hardcoded text passed to `{name}` argument #{index}: {arg}",
                        line_of(&text, offset)
                    ));
                }
                checked_calls += 1;
            }
        }

        for offset in stat_row_bare_labels(&text) {
            errors.push(format!(
                "{display}:{}: hardcoded text in StatRow `label` field; use a localization key",
                line_of(&text, offset)
            ));
            checked_calls += 1;
        }
    }
    let english = catalogs
        .iter()
        .find(|(locale, _)| locale == "en-US")
        .map_or(&[][..], |(_, entries)| entries.as_slice());
    let markers = learn_markers(&catalogs, english);
    let allowed_hits = check_language_mix(&catalogs, english, &markers, &mut errors);

    if errors.is_empty() {
        Ok(format!(
            "i18n gate OK: {checked_keys} literal keys, {checked_calls} UI text arguments, {} locale catalogs; set-based identical allowlist hits: {allowed_hits}/{}",
            catalogs.len(),
            debt_allowlist::ALLOWED_IDENTICAL.len()
        ))
    } else {
        Err(errors)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_foreign_scripts_and_turkish_letters() {
        assert_eq!(foreign_script("tr-TR", "Merhaba dünya"), None);
        assert_eq!(foreign_script("de-DE", "Einstellungen"), None);
        assert_eq!(
            foreign_script("de-DE", "İçin"),
            Some("Turkish-specific letter")
        );
        assert_eq!(foreign_script("tr-TR", "Настройки"), Some("Cyrillic"));
        assert_eq!(foreign_script("en-US", "設定"), Some("CJK ideograph"));
        assert_eq!(foreign_script("zh-CN", "設定"), None);
        assert_eq!(foreign_script("zh-TW", "设置"), None);
        // Every supported script is native somewhere.
        assert_eq!(foreign_script("ar", "الإعدادات"), None);
        assert_eq!(foreign_script("sr-Cyrl-RS", "Подешавања"), None);
        assert_eq!(foreign_script("bg-BG", "Настройки"), None);
        assert_eq!(foreign_script("yue-Hant-HK", "設定"), None);
        assert_eq!(foreign_script("de-DE", "الإعدادات"), Some("Arabic script"));
    }

    #[test]
    fn learns_markers_from_catalogs() {
        let english = vec![
            ("Settings".to_owned(), "Settings".to_owned()),
            ("Cancel".to_owned(), "Cancel".to_owned()),
        ];
        let turkish = vec![
            ("Settings".to_owned(), "Ayarlar".to_owned()),
            ("Cancel".to_owned(), "İptal".to_owned()),
            ("Save".to_owned(), "Ayarlar".to_owned()),
        ];
        let markers = learn_markers(&[("tr-TR".to_owned(), turkish)], &english);
        assert!(markers[0].1.contains(&"ayarlar".to_owned()));
        assert!(
            marker_counts("Ayarlar ve hava durumu", &markers, &index_markers(&markers))
                .iter()
                .any(|(locale, _)| *locale == "tr-TR")
        );
    }

    #[test]
    fn marker_counts_preserve_locale_order_and_ignore_repeated_tokens() {
        let markers = vec![
            (
                "tr-TR".to_owned(),
                vec![
                    "ayarlar".to_owned(),
                    "ayarlar".to_owned(),
                    "hava".to_owned(),
                ],
            ),
            ("other".to_owned(), vec!["hava".to_owned()]),
        ];
        let index = index_markers(&markers);
        assert_eq!(
            marker_counts("Ayarlar ayarlar hava", &markers, &index),
            [("tr-TR", 3), ("other", 1)]
        );
        assert_eq!(marker_counts("unmatched", &markers, &index), []);
    }

    #[test]
    fn combined_text_call_search_matches_individual_searches() {
        let index = index_text_calls();
        for text in [
            r#"button(a, b, "text"); badge(a, "label"); button(a, b, nested("x, y"))"#,
            r#"Button::with_id(id, "label"); MenuEntry::item(id, "name"); other::button(a, b, "x")"#,
            r#"button(button(a, b, "inner"), b, "outer"); my_button(a); button_with_state(a)"#,
            r#"ébutton(a, b, "unicode"); xButton::with_id(a); button (a); button("unterminated"#,
            r#"button(a, b, "escaped \" quote"); button(a, b, "next")"#,
        ] {
            let expected: Vec<_> = TEXT_ARGS
                .iter()
                .enumerate()
                .flat_map(|(position, (name, _))| {
                    find_calls(text, name)
                        .into_iter()
                        .map(move |(offset, args)| (position, offset, args))
                })
                .collect();
            assert_eq!(find_text_calls(text, &index), expected, "{text}");
        }
    }

    #[test]
    fn counts_only_matching_english_values_for_the_same_key() {
        let english = vec![
            ("settings.OpenPanel".to_owned(), "Open settings".to_owned()),
            (
                "settings.ClosePanel".to_owned(),
                "Close settings".to_owned(),
            ),
        ];
        let catalogs = vec![(
            "de-DE".to_owned(),
            vec![
                ("settings.OpenPanel".to_owned(), "Open settings".to_owned()),
                (
                    "settings.ClosePanel".to_owned(),
                    "Einstellungen schließen".to_owned(),
                ),
                ("settings.OtherPanel".to_owned(), "Open settings".to_owned()),
            ],
        )];
        let mut errors = Vec::new();
        // Set-based allowlist rejects any un-allowlisted en-US-identical value
        // matching the same key (`settings.OpenPanel`), without flagging
        // unrelated keys (`settings.OtherPanel`).
        assert_eq!(check_language_mix(&catalogs, &english, &[], &mut errors), 0);
        assert_eq!(errors.len(), 1);
        assert!(errors[0].contains("de-DE/settings.OpenPanel"), "{errors:?}");
    }

    #[test]
    fn allowlist_only_accepts_the_reviewed_value() {
        let allowlist =
            HashMap::from([(("xx-XX", "common.Title"), debt_allowlist::fnv1a("Start"))]);
        let mut errors = Vec::new();
        check_allowlisted_value(
            &allowlist,
            Some("Start"),
            "xx-XX",
            "common.Title",
            "Start",
            &mut errors,
        );
        assert!(errors.is_empty(), "{errors:?}");
        // The en-US source changed: the approval no longer covers the value.
        check_allowlisted_value(
            &allowlist,
            Some("Launch"),
            "xx-XX",
            "common.Title",
            "Launch",
            &mut errors,
        );
        assert_eq!(errors.len(), 1);
        assert!(
            errors[0].contains("reviewed for a different value"),
            "{errors:?}"
        );
        // The translation changed: the entry is stale.
        errors.clear();
        check_allowlisted_value(
            &allowlist,
            Some("Start"),
            "xx-XX",
            "common.Title",
            "Starte",
            &mut errors,
        );
        assert_eq!(errors.len(), 1);
        assert!(
            errors[0].contains("no longer en-US-identical"),
            "{errors:?}"
        );
        // Keys outside the allowlist are not judged here.
        errors.clear();
        check_allowlisted_value(
            &allowlist,
            Some("Start"),
            "yy-YY",
            "common.Title",
            "Start",
            &mut errors,
        );
        assert!(errors.is_empty(), "{errors:?}");
    }

    #[test]
    fn allowlist_entries_are_unique() {
        let mut seen = HashSet::new();
        for &(locale, key, _) in debt_allowlist::ALLOWED_IDENTICAL {
            assert!(
                seen.insert((locale, key)),
                "duplicate allowlist entry {locale}/{key}"
            );
        }
    }

    #[test]
    fn short_foreign_script_values_are_reported() {
        let english = vec![("common.Title".to_owned(), "Settings".to_owned())];
        let catalogs = vec![(
            "de-DE".to_owned(),
            vec![("common.Title".to_owned(), "設定".to_owned())],
        )];
        let mut errors = Vec::new();
        check_language_mix(&catalogs, &english, &[], &mut errors);
        assert!(
            errors.iter().any(|error| error.contains("CJK ideograph")),
            "{errors:?}"
        );
    }

    #[test]
    fn fnv1a_matches_known_answers() {
        assert_eq!(debt_allowlist::fnv1a(""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(debt_allowlist::fnv1a("a"), 0xaf63_dc4c_8601_ec8c);
    }

    #[test]
    fn shared_terms_accept_grouped_catalog_keys() {
        assert!(is_format_or_term("other.WiFi", "Wi-Fi"));
        assert!(is_format_or_term(
            "other.DateFormatDdMmYyyy",
            "DD/MM/YYYY (31/12/2026)"
        ));
        assert!(!is_format_or_term(
            "settings.UntranslatedDescription",
            "Save changes"
        ));
    }

    #[test]
    fn stat_row_bare_labels_are_detected() {
        let bare = "FlyoutBlock::StatRow {\n    label: \"Volume\",\n    value: v,\n}";
        assert_eq!(stat_row_bare_labels(bare).len(), 1);
        let localized =
            "FlyoutBlock::GlyphStatRow {\n    label: loc::t(\"Volume\"),\n    value: v,\n}";
        assert_eq!(stat_row_bare_labels(localized), [] as [usize; 0]);
        let owned = "FlyoutBlock::StatRow {\n    label: \"label\".to_owned(),\n    value: v,\n}";
        assert_eq!(stat_row_bare_labels(owned), [] as [usize; 0]);
        let pattern = "matches!(block, FlyoutBlock::StatRow { label, .. })";
        assert_eq!(stat_row_bare_labels(pattern), [] as [usize; 0]);
    }

    #[test]
    fn language_list_comes_from_core_source() {
        let root = repo_root();
        let mut errors = Vec::new();
        let locales = locales_from_source(&root, &mut errors);
        assert_eq!(errors, [] as [std::string::String; 0]);
        assert!(locales.contains(&"tr-TR".to_owned()));
        assert!(locales.contains(&"zh-TW".to_owned()));
        assert!(locales.contains(&"ar".to_owned()));
        assert!(locales.contains(&"yue-Hant-HK".to_owned()));
        assert_eq!(locales.len(), 25);
    }

    #[test]
    fn detects_direct_manual_language_branches_without_blocking_locale_forwarding() {
        let source = r#"let a = loc::language().starts_with("tr");
let b = loc::language()
    .to_ascii_lowercase()
    .starts_with("de");
let c = i18n::language() == "en-US";
let d = formatter(loc::language());
// loc::language().starts_with("tr")
let e = loc::language().to_ascii_lowercase();"#;
        assert_eq!(manual_language_branches(source).len(), 3);
    }

    #[test]
    fn rejects_shell_title_dependencies_without_blocking_other_window_titles() {
        let source = "// START_TITLES ignored\nconst START_TITLES: &[&str] = &[];\nconst SEARCH_TITLES: &[&str] = &[];\nGetWindowTextW(hwnd, ptr, len);";
        assert_eq!(
            shell_title_dependencies(source, true).collect::<Vec<_>>(),
            vec![2, 3, 4]
        );
        assert_eq!(
            shell_title_dependencies(source, false).collect::<Vec<_>>(),
            vec![2, 3]
        );
    }

    #[test]
    fn finds_literal_keys_and_hardcoded_helper_text() {
        let source = "let a = loc::t(\"SettingsTitle\");\nbutton(\"btn-x\", t, \"Save\", ButtonVariant::Primary, cx.listener(|_,_,_,_| {}));";
        assert_eq!(literal_keys(source), vec!["SettingsTitle"]);
        let calls = find_calls(source, "button");
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].1.get(2).map(String::as_str), Some("\"Save\""));
        assert!(is_bare_literal("\"Save\""));
        assert!(is_symbol("\"▲\""));
        assert!(!is_symbol("\"Save\""));
    }

    #[test]
    fn catches_action_error_literals_and_fallback_wrapper_keys() {
        let source = r#"
            tray::show_action_error(hwnd, "Could not pin the app.");
            setting_section("SectionDockPosition", rows);
            setting_row_stack(t, None, "Title", "Description", el);
            MenuEntry::item(1, MenuIcon::None, "Open");
            MenuEntry::destructive(2, MenuIcon::None, "Terminate");
            MenuEntry::submenu(MenuIcon::None, "More", vec![]);
            FlyoutBlock::Note("Empty");
            let x = t_or("TrayUseCustomMenu", "Use OpenTaskBar tray menu");
            let y = localized_or("Loading", "Loading...");
            let z = localized("HudNumLockOn", "Num Lock ON");
            let t = t_or("MissingSettingsLabelForTest", "ignored");
        "#;
        let calls = find_calls(source, "show_action_error");
        assert_eq!(calls.len(), 1);
        assert!(is_bare_literal(calls[0].1[1].as_str()));
        for (name, idx) in [
            ("setting_section", 0usize),
            ("setting_row_stack", 2usize),
            ("setting_row_stack", 3),
            ("MenuEntry::item", 2),
            ("MenuEntry::destructive", 2),
            ("MenuEntry::submenu", 1),
            ("FlyoutBlock::Note", 0),
        ] {
            let found = find_calls(source, name);
            assert_eq!(found.len(), 1, "expected call for {name}");
            assert!(is_bare_literal(found[0].1[idx].as_str()));
        }
        assert_eq!(
            literal_keys(source),
            vec!["TrayUseCustomMenu", "Loading", "HudNumLockOn"]
        );
    }
}
