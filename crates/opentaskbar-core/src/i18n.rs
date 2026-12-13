//! Embedded UI localization catalogs (15 languages, `LanguageCatalog` parity).
//!
//! The JSON files live in `crates/opentaskbar-core/locales` and are compiled into
//! the binary, so no loose resource files are needed at runtime. Lookup order
//! mirrors `LanguageCatalog.Get`: exact culture, other cultures with the same
//! two-letter language code, then `en-US`, then the key itself. Product names,
//! keyboard shortcuts, URI schemes and OS identifiers stay untranslated.
//!
//! The catalogs only carry keys referenced from Rust code. Keys without a call
//! site are pruned so dead translations do not accumulate; key-set parity across
//! the 15 languages is enforced by `cargo xtask gate locale`.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock, RwLock};

/// BCP 47 tag and native display name, in the order shown by the language picker.
pub const LANGUAGES: &[(&str, &str)] = &[
    ("de-DE", "Deutsch"),
    ("en-US", "English"),
    ("es-ES", "Español"),
    ("fr-FR", "Français"),
    ("it-IT", "Italiano"),
    ("ja-JP", "日本語"),
    ("ko-KR", "한국어"),
    ("nl-NL", "Nederlands"),
    ("pl-PL", "Polski"),
    ("pt-BR", "Português (Brasil)"),
    ("ru-RU", "Русский"),
    ("tr-TR", "Türkçe"),
    ("uk-UA", "Українська"),
    ("zh-CN", "中文(简体)"),
    ("zh-TW", "中文(台灣)"),
];

const CATALOG_SOURCES: &[(&str, &str)] = &[
    ("de-DE", include_str!("../locales/de-DE.json")),
    ("en-US", include_str!("../locales/en-US.json")),
    ("es-ES", include_str!("../locales/es-ES.json")),
    ("fr-FR", include_str!("../locales/fr-FR.json")),
    ("it-IT", include_str!("../locales/it-IT.json")),
    ("ja-JP", include_str!("../locales/ja-JP.json")),
    ("ko-KR", include_str!("../locales/ko-KR.json")),
    ("nl-NL", include_str!("../locales/nl-NL.json")),
    ("pl-PL", include_str!("../locales/pl-PL.json")),
    ("pt-BR", include_str!("../locales/pt-BR.json")),
    ("ru-RU", include_str!("../locales/ru-RU.json")),
    ("tr-TR", include_str!("../locales/tr-TR.json")),
    ("uk-UA", include_str!("../locales/uk-UA.json")),
    ("zh-CN", include_str!("../locales/zh-CN.json")),
    ("zh-TW", include_str!("../locales/zh-TW.json")),
];

pub const DEFAULT_LANGUAGE: &str = "en-US";

/// Nested catalog: `category -> key -> translated value`.
type Catalog = HashMap<String, HashMap<String, String>>;

/// Resolves `"category.Key"` in a nested catalog. Legacy flat keys are also accepted
/// during migration so a partially converted catalog set keeps working.
fn catalog_lookup(catalog: &Catalog, key: &str) -> Option<String> {
    if let Some((category, leaf)) = key.split_once('.')
        && let Some(value) = catalog.get(category).and_then(|group| group.get(leaf))
    {
        return Some(value.clone());
    }
    for group in catalog.values() {
        if let Some(value) = group.get(key) {
            return Some(value.clone());
        }
    }
    None
}

fn flatten(catalog: &Catalog) -> Vec<String> {
    let mut keys: Vec<String> = catalog
        .iter()
        .flat_map(|(category, group)| {
            group
                .keys()
                .map(|key| format!("{category}.{key}"))
                .collect::<Vec<_>>()
        })
        .collect();
    keys.sort();
    keys
}

struct Catalogs {
    /// Parsed on demand. Keeping all 15 catalogs alive costs ~2–3 MiB of heap for a
    /// process that only ever displays one language.
    by_culture: RwLock<HashMap<&'static str, Arc<Catalog>>>,
}

static CATALOGS: OnceLock<Catalogs> = OnceLock::new();
static CURRENT: OnceLock<RwLock<&'static str>> = OnceLock::new();

fn catalogs() -> &'static Catalogs {
    CATALOGS.get_or_init(|| Catalogs {
        by_culture: RwLock::new(HashMap::with_capacity(2)),
    })
}

fn catalog_for(culture: &str) -> Option<Arc<Catalog>> {
    let tag = canonical(culture)?;
    let by_culture = &catalogs().by_culture;
    if let Some(catalog) = by_culture
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(tag)
    {
        return Some(Arc::clone(catalog));
    }
    let (_, source) = CATALOG_SOURCES
        .iter()
        .find(|(candidate, _)| *candidate == tag)?;
    let parsed: Catalog = match serde_json::from_str(source) {
        Ok(catalog) => catalog,
        Err(error) => {
            // A broken catalog must never take down the dock; callers fall back to en-US.
            if tag == DEFAULT_LANGUAGE {
                eprintln!("localization: invalid en-US catalog: {error}");
            }
            return None;
        }
    };
    let catalog = {
        let mut guard = by_culture
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Arc::clone(guard.entry(tag).or_insert_with(|| Arc::new(parsed)))
    };
    Some(catalog)
}

fn current_slot() -> &'static RwLock<&'static str> {
    CURRENT.get_or_init(|| RwLock::new(DEFAULT_LANGUAGE))
}

fn two_letter(culture: &str) -> &str {
    culture.split(['-', '_']).next().unwrap_or(culture)
}

fn canonical(culture: &str) -> Option<&'static str> {
    let needle = culture.trim();
    LANGUAGES
        .iter()
        .find(|(tag, _)| tag.eq_ignore_ascii_case(needle))
        .map(|(tag, _)| *tag)
}

/// True when a catalog exists for this BCP 47 tag (case insensitive).
pub fn is_supported(culture: &str) -> bool {
    canonical(culture).is_some()
}

/// The currently active BCP 47 tag, e.g. `"tr-TR"`.
pub fn language() -> &'static str {
    *current_slot()
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Switch the UI language. Returns false for unsupported tags.
pub fn set_language(culture: &str) -> bool {
    let Some(tag) = canonical(culture) else {
        return false;
    };
    *current_slot()
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = tag;
    true
}

/// Initialize from a persisted settings value, falling back to the Windows UI language.
pub fn init(culture: Option<&str>) {
    if let Some(tag) = culture.and_then(canonical) {
        set_language(tag);
        return;
    }
    set_language(&system_language());
}

pub fn display_name(culture: &str) -> String {
    canonical(culture)
        .and_then(|tag| {
            LANGUAGES
                .iter()
                .find(|(t, _)| *t == tag)
                .map(|(_, name)| *name)
        })
        .map_or_else(|| culture.to_owned(), str::to_owned)
}

/// Windows UI language mapped to the closest bundled catalog.
pub fn system_language() -> String {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Globalization::GetUserDefaultUILanguage;
        // Keep the full LANGID: the primary language ID alone collapses both Chinese
        // scripts to `zh`, which previously selected the Simplified Chinese catalog.
        // SAFETY: `GetUserDefaultUILanguage` is a parameterless Win32 query with no
        // preconditions; it only reads the thread/UI language from the OS.
        language_for_langid(unsafe { GetUserDefaultUILanguage() }).to_owned()
    }
    #[cfg(not(windows))]
    {
        DEFAULT_LANGUAGE.to_owned()
    }
}

fn language_for_langid(id: u16) -> &'static str {
    match id {
        // Chinese (Taiwan, Hong Kong, and Macau) use Traditional Chinese.
        0x0404 | 0x0c04 | 0x1404 => return "zh-TW",
        // Chinese (PRC and Singapore) use Simplified Chinese.
        0x0804 | 0x1004 => return "zh-CN",
        _ => {}
    }
    let primary = match id & 0xff {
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
        0x1f => "tr",
        0x22 => "uk",
        0x04 => "zh",
        _ => "en",
    };
    LANGUAGES
        .iter()
        .find(|(tag, _)| two_letter(tag).eq_ignore_ascii_case(primary))
        .map_or(DEFAULT_LANGUAGE, |(tag, _)| tag)
}

fn lookup(culture: &str, key: &str) -> Option<String> {
    if let Some(catalog) = canonical(culture).and_then(catalog_for)
        && let Some(value) = catalog_lookup(&catalog, key)
    {
        return Some(value.clone());
    }
    let prefix = two_letter(culture);
    for (tag, _) in CATALOG_SOURCES {
        if tag.eq_ignore_ascii_case(culture) || !two_letter(tag).eq_ignore_ascii_case(prefix) {
            continue;
        }
        if let Some(catalog) = catalog_for(tag)
            && let Some(value) = catalog_lookup(&catalog, key)
        {
            return Some(value.clone());
        }
    }
    if let Some(catalog) = catalog_for(DEFAULT_LANGUAGE)
        && let Some(value) = catalog_lookup(&catalog, key)
    {
        return Some(value.clone());
    }
    None
}

/// Translate `key` using the active language.
pub fn t(key: &str) -> String {
    lookup(language(), key).unwrap_or_else(|| key.to_owned())
}

/// Translate `key` using an explicit culture (useful for previews/list boxes).
pub fn tr(culture: &str, key: &str) -> String {
    lookup(culture, key).unwrap_or_else(|| key.to_owned())
}

/// Abbreviated weekday in the requested culture (Sunday = 0).
pub fn weekday_short(culture: &str, day_of_week: u32) -> String {
    tr(
        culture,
        match day_of_week % 7 {
            0 => "WidgetWeekdayShortSun",
            1 => "WidgetWeekdayShortMon",
            2 => "WidgetWeekdayShortTue",
            3 => "WidgetWeekdayShortWed",
            4 => "WidgetWeekdayShortThu",
            5 => "WidgetWeekdayShortFri",
            _ => "WidgetWeekdayShortSat",
        },
    )
}

/// Sorted catalog keys for `culture`; empty when the tag is unsupported.
///
/// Exposed so the integration key-parity tests can assert that all 15 embedded
/// catalogs share one identical key set (§C3 / DoD #3).
pub fn keys(culture: &str) -> Vec<String> {
    catalog_for(culture)
        .map(|catalog| flatten(&catalog))
        .unwrap_or_default()
}

/// Number of entries in a catalog (0 for an unsupported culture).
pub fn key_count(culture: &str) -> usize {
    catalog_for(culture).map_or(0, |catalog| catalog.values().map(HashMap::len).sum())
}

/// Single-pass `{0}`, `{1}`, ... substitution shared with `log::resolve_message`.
///
/// Inserted argument text is never rescanned, so an argument containing `"{1}"` (or a template
/// with `{10}` and more) keeps its literal value.
pub fn substitute_placeholders(template: &str, args: &[&str]) -> String {
    let mut result = String::with_capacity(template.len() + args.len() * 8);
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        result.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('}') else {
            result.push('{');
            rest = after;
            continue;
        };
        if let Ok(index) = after[..end].parse::<usize>() {
            if let Some(value) = args.get(index) {
                result.push_str(value);
            } else {
                result.push_str(&after[..=end]);
            }
        } else {
            result.push('{');
            result.push_str(&after[..=end]);
        }
        rest = &after[end + 1..];
    }
    result.push_str(rest);
    result
}

/// Translate `key` with an explicit culture and fill its placeholders.
pub fn t_fmt_culture(culture: &str, key: &str, args: &[&str]) -> String {
    substitute_placeholders(&tr(culture, key), args)
}

/// Translate and replace `{0}`, `{1}`, ... placeholders with `args` using the active language.
pub fn t_fmt(key: &str, args: &[&str]) -> String {
    t_fmt_culture(language(), key, args)
}

#[cfg(test)]
#[path = "../tests/unit/i18n_tests.rs"]
mod tests;
