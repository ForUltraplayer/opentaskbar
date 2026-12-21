//! i18n lint gate.
//!
//! `loc::t()` falls back to the key itself when a key is missing, so a typo in a
//! literal key silently renders English "KeyName" in every locale. This gate checks
//! every literal key used in Rust source against all 15 catalogs, and forbids bare
//! string literals in the text positions of UI helper calls (symbols/glyphs aside).

use std::fs;
use std::path::{Path, PathBuf};

use crate::repo_root;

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

fn is_unit_test_file(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name == "tests.rs" || name.ends_with("_tests.rs"))
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") && !is_unit_test_file(&path) {
            out.push(path);
        }
    }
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
        let mut depth = 0usize;
        let mut in_string = false;
        let mut escaped = false;
        let mut arg_start = start + name.len() + 1;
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
        calls.push((start, args));
        search = pos.max(start + name.len());
    }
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
        "loc::t(\"",
        "loc::t_fmt(\"",
        "t_or(\"",
        "localized_or(\"",
        "localized(\"",
    ] {
        let mut search = 0;
        while let Some(index) = text[search..].find(prefix) {
            let start = search + index + prefix.len();
            if let Some(end) = text[start..].find('"') {
                let candidate = &text[start..start + end];
                // Skip unit-test placeholder keys that intentionally verify missing-key fallbacks.
                if candidate != "MissingSettingsLabelForTest" {
                    keys.push(candidate.to_owned());
                }
                search = start + end + 1;
            } else {
                break;
            }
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
        if (0x0400..=0x04FF).contains(&code) && !matches!(locale, "ru-RU" | "uk-UA") {
            return Some("Cyrillic");
        }
        if (0x3040..=0x30FF).contains(&code) && locale != "ja-JP" {
            return Some("Japanese kana");
        }
        if (0xAC00..=0xD7AF).contains(&code) && locale != "ko-KR" {
            return Some("Hangul");
        }
        if (0x4E00..=0x9FFF).contains(&code)
            && !matches!(locale, "ja-JP" | "ko-KR" | "zh-CN" | "zh-TW")
        {
            return Some("CJK ideograph");
        }
        if (0x0370..=0x03FF).contains(&code) || (0x0600..=0x06FF).contains(&code) {
            return Some("Greek/Arabic script");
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
    block
        .split('(')
        .filter_map(|piece| piece.split('"').nth(1).map(str::to_owned))
        .filter(|tag| tag.contains('-'))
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
    // would produce false positives between Russian and Ukrainian.
    let cyrillic = |locale: &str| matches!(locale, "ru-RU" | "uk-UA");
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

fn marker_counts<'a>(value: &str, markers: &'a [(String, Vec<String>)]) -> Vec<(&'a str, usize)> {
    let value_tokens = tokens(value);
    markers
        .iter()
        .filter_map(|(locale, words)| {
            let count = words
                .iter()
                .filter(|word| value_tokens.iter().any(|token| token == *word))
                .count();
            (count > 0).then_some((locale.as_str(), count))
        })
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

/// Flags values that still look like another language (typically untranslated English).
/// Existing catalogs still contain a large legacy debt of values identical to en-US.
/// New ones must not be added, but the debt is reported as a warning with a baseline count.
const UNTRANSLATED_BASELINE: usize = 346;

fn check_language_mix(
    catalogs: &[(String, Vec<(String, String)>)],
    english: &[(String, String)],
    markers: &[(String, Vec<String>)],
    errors: &mut Vec<String>,
) -> usize {
    let mut unchanged = 0usize;
    for (locale, entries) in catalogs {
        if locale == "en-US" {
            continue;
        }
        for (key, value) in entries {
            if value.chars().count() < 4 {
                continue;
            }
            // Untranslated values are byte-identical to en-US and contain none of this
            // locale's distinctive markers. Format strings and product names are allowed.
            if let Some((_, en_value)) = english.iter().find(|(name, _)| name == key)
                && value == en_value
                && !is_format_or_term(key, value)
                && !marker_counts(value, markers)
                    .iter()
                    .any(|(name, count)| name == locale && *count > 0)
            {
                unchanged += 1;
                if unchanged > UNTRANSLATED_BASELINE {
                    errors.push(format!(
                        "{locale}/{key}: NEW untranslated value (baseline {UNTRANSLATED_BASELINE} exceeded): {value}"
                    ));
                }
                continue;
            }
            if value.chars().count() < 8 {
                continue;
            }
            if let Some(script) = foreign_script(locale, value) {
                errors.push(format!(
                    "{locale}/{key}: value contains {script} outside its locale: {value}"
                ));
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
                        "dock.StartPlacementDescription",
                        "Ubicación del botón de inicio en la barra."
                    )
                    | (
                        "pt-BR",
                        "settings.SettingDescUriProtocolRegistration",
                        "Registra o esquema opentaskbar:// para o usuário atual para que inicializadores e o Executar do Windows acionem diretamente ações do OpenTaskBar."
                    )
            ) {
                continue;
            }
            let counts = marker_counts(value, markers);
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
    unchanged
}

pub fn run() -> Result<String, Vec<String>> {
    let root = repo_root();
    let mut errors = Vec::new();

    let mut catalogs: Vec<(String, Vec<(String, String)>)> = Vec::new();
    let locales = locales_from_source(&root, &mut errors);
    for locale in &locales {
        let path = root
            .join("crates/opentaskbar-core/locales")
            .join(format!("{locale}.json"));
        let Ok(raw) = fs::read_to_string(&path) else {
            errors.push(format!("Missing locale catalog: {}", path.display()));
            continue;
        };
        match serde_json::from_str::<serde_json::Value>(&raw) {
            Ok(value) => {
                let entries: Vec<(String, String)> = value
                    .as_object()
                    .map(|object| {
                        object
                            .iter()
                            .flat_map(|(category, group)| {
                                let mut out = Vec::new();
                                if let Some(group) = group.as_object() {
                                    for (key, entry) in group {
                                        out.push((
                                            format!("{category}.{key}"),
                                            entry.as_str().unwrap_or_default().to_owned(),
                                        ));
                                    }
                                }
                                out
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                catalogs.push((locale.clone(), entries));
            }
            Err(error) => errors.push(format!("Invalid locale catalog {locale}: {error}")),
        }
    }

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
    ] {
        rust_files(
            &root.join("crates").join(crate_name).join("src"),
            &mut files,
        );
    }

    let mut checked_keys = 0usize;
    let mut checked_calls = 0usize;
    for file in files {
        let Ok(text) = fs::read_to_string(&file) else {
            continue;
        };
        let display = file.display();

        for offset in manual_language_branches(&text) {
            errors.push(format!(
                "{display}:{}: manual locale branch; use a translation key or an explicit-culture formatter",
                line_of(&text, offset)
            ));
        }

        for key in literal_keys(&text) {
            checked_keys += 1;
            let path = crate::locale_groups::path_for(&key);
            for (locale, entries) in &catalogs {
                if !entries.iter().any(|(name, _)| name == &path) {
                    errors.push(format!("{display}: missing i18n key `{key}` in {locale}"));
                }
            }
        }

        for (name, indices) in TEXT_ARGS {
            for (offset, args) in find_calls(&text, name) {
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
        }

        for offset in stat_row_bare_labels(&text) {
            errors.push(format!(
                "{display}:{}: hardcoded text in StatRow `label` field; use a localization key",
                line_of(&text, offset)
            ));
            checked_calls += 1;
        }
    }

    let mut shell_sources = Vec::new();
    for crate_name in [
        "opentaskbar-app",
        "opentaskbar-design",
        "opentaskbar-platform",
        "opentaskbar-settings",
        "opentaskbar-shell",
        "opentaskbar-ui",
        "opentaskbar-widgets",
        "opentaskbar-widgets-ui",
    ] {
        rust_files(
            &root.join("crates").join(crate_name).join("src"),
            &mut shell_sources,
        );
    }
    for path in shell_sources {
        let detector = path.ends_with("flyout_reposition/discovery.rs")
            || path.ends_with("opentaskbar-platform/src/start_menu_state.rs");
        if let Ok(source) = fs::read_to_string(&path) {
            for line in shell_title_dependencies(&source, detector) {
                errors.push(format!(
                    "{}:{line}: localized shell title dependency; use process identity",
                    path.display()
                ));
            }
        }
    }

    let english = catalogs
        .iter()
        .find(|(locale, _)| locale == "en-US")
        .map(|(_, entries)| entries.clone())
        .unwrap_or_default();
    let markers = learn_markers(&catalogs, &english);
    let unchanged = check_language_mix(&catalogs, &english, &markers, &mut errors);

    if errors.is_empty() {
        Ok(format!(
            "i18n gate OK: {checked_keys} literal keys, {checked_calls} UI text arguments, 15 locale catalogs; untranslated legacy debt: {unchanged}/{UNTRANSLATED_BASELINE}"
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
            marker_counts("Ayarlar ve hava durumu", &markers)
                .iter()
                .any(|(locale, _)| *locale == "tr-TR")
        );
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
        assert_eq!(locales.len(), 15);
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
