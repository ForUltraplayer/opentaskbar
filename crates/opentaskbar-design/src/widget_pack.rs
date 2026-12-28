//! reference parity for `Services/App/WidgetPack.cs`: typed design-token overrides from
//! `widgets/pack.json`. `Tokens` apply to both themes; `Dark` / `Light` layer on top.
#![allow(clippy::unnested_or_patterns)]

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use opentaskbar_core::json::object_get_ci;
use opentaskbar_core::settings::AppTheme;
use serde_json::{Map, Value};

use super::tokens::{
    CornerRadius, Gradient, GradientStop, MAX_GRADIENT_STOPS, RadialGradient, Rgba, Thickness,
    TokenKind, TokenMap, TokenValue, editor_token_kind, gradient_endpoints,
};

pub const MANIFEST_FILE_NAME: &str = "pack.json";
const MAX_MANIFEST_BYTES: u64 = 128 * 1024;
pub(crate) const MAX_TOKENS: usize = 256;
pub const MAX_DIMENSION: f64 = 2048.0;
const MAX_FONT_FAMILY: usize = 128;

/// Manifest schema version understood by this build. A manifest without a
/// `Version` field is version 1, so every pack written before the field
/// existed keeps loading unchanged.
pub const MANIFEST_VERSION: u32 = 1;
/// Newest manifest `Version` this build applies. A newer pack is rejected as
/// a whole instead of being partially applied with the fields we happen to
/// understand.
pub const MAX_SUPPORTED_MANIFEST_VERSION: u32 = MANIFEST_VERSION;

/// Top-level keys modeled in `widgets/pack.json`.
pub(crate) const WIDGET_PACK_FIELDS: &[&str] = &["name", "tokens", "dark", "light", "version"];

/// Logs a diagnostic at most once per distinct message per process. The
/// remembered set is capped so a stream of changing messages stays bounded.
pub(crate) fn warn_once(message: &str) {
    use std::collections::BTreeSet;
    use std::hash::{DefaultHasher, Hash, Hasher};
    use std::sync::Mutex;

    const MAX_REMEMBERED: usize = 128;

    static SEEN: Mutex<BTreeSet<u64>> = Mutex::new(BTreeSet::new());

    let mut hasher = DefaultHasher::new();
    message.hash(&mut hasher);
    let fingerprint = hasher.finish();
    {
        let mut seen = SEEN
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if seen.len() >= MAX_REMEMBERED || !seen.insert(fingerprint) {
            return;
        }
    }
    opentaskbar_core::log::warn(message);
}

/// Applies the shared manifest compatibility policy to a parsed theme or
/// widget manifest and returns its schema version.
///
/// - A missing `Version` means version 1, so existing packs keep working.
/// - `Version` is normalized to its major integer: `2`, `2.0` and `"2.0"` are
///   all major 2. A major newer than [`MAX_SUPPORTED_MANIFEST_VERSION`] is
///   rejected instead of being partially applied.
/// - Values without a numeric major, and version 0, are reported once and
///   treated as version 1 rather than rejecting a previously working pack.
/// - Unknown top-level fields are kept (forward compatibility) but reported
///   once to the diagnostic log.
pub(crate) fn check_manifest_compatibility(
    value: &Value,
    label: &str,
    known_fields: &[&str],
) -> Result<u32, String> {
    let object = value
        .as_object()
        .ok_or_else(|| format!("{label} must contain a JSON object."))?;
    let version = match object_get_ci(object, "version") {
        None => u64::from(MANIFEST_VERSION),
        Some(raw) => {
            if let Some(version) = major_version(raw) {
                version
            } else {
                warn_once(&format!(
                    "{label}: Version {raw} has no numeric major; treating it as {MANIFEST_VERSION}."
                ));
                u64::from(MANIFEST_VERSION)
            }
        }
    };
    let version = if version == 0 {
        warn_once(&format!(
            "{label}: Version 0 is not meaningful; treating it as {MANIFEST_VERSION}."
        ));
        u64::from(MANIFEST_VERSION)
    } else {
        version
    };
    if version > u64::from(MAX_SUPPORTED_MANIFEST_VERSION) {
        let error = format!(
            "{label}: Version {version} is newer than this build supports (up to \
             {MAX_SUPPORTED_MANIFEST_VERSION}); update OpenTaskbar or use an older pack."
        );
        warn_once(&error);
        return Err(error);
    }
    for key in object.keys() {
        if !known_fields
            .iter()
            .any(|known| known.eq_ignore_ascii_case(key))
        {
            warn_once(&format!(
                "{label}: ignoring unrecognized field '{key}' (kept on save)."
            ));
        }
    }
    // The gate above proves the value fits in `u32`.
    Ok(u32::try_from(version).unwrap_or(MAX_SUPPORTED_MANIFEST_VERSION))
}

/// Major component of a manifest `Version`. JSON numbers (`2`, `2.0`) and
/// strings (`"2"`, `"2.0"`, `"2.1.3"`) are normalized to the integer before
/// the first `.`; anything else has no numeric major.
fn major_version(value: &Value) -> Option<u64> {
    match value {
        Value::Number(number) => {
            if let Some(version) = number.as_u64() {
                return Some(version);
            }
            let version = number.as_f64()?;
            (version.is_finite() && version >= 0.0).then(|| version.trunc() as u64)
        }
        Value::String(text) => text.trim().split('.').next()?.trim().parse().ok(),
        _ => None,
    }
}

#[derive(Clone, Debug, Default)]
pub struct WidgetPackManifest {
    pub name: Option<String>,
    pub tokens: BTreeMap<String, Value>,
    pub dark: BTreeMap<String, Value>,
    pub light: BTreeMap<String, Value>,
}

impl PartialEq for WidgetPackManifest {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
            && self.tokens == other.tokens
            && self.dark == other.dark
            && self.light == other.light
    }
}

impl WidgetPackManifest {
    /// Manual (de)serialization avoids a direct `serde` dependency in this crate; the
    /// workspace only exposes `serde_json`, which is enough for manifest parsing.
    pub(crate) fn from_str(text: &str) -> Result<Self, String> {
        let value = parse_json_lenient(text)?;
        Self::from_value(&value)
    }

    pub fn from_value(value: &Value) -> Result<Self, String> {
        let Some(object) = value.as_object() else {
            return Err("widget pack manifest must be an object".into());
        };
        check_manifest_compatibility(value, "widgets/pack.json", WIDGET_PACK_FIELDS)?;
        let map = |key: &str| -> BTreeMap<String, Value> {
            object_get_ci(object, key)
                .and_then(Value::as_object)
                .map(|map| map.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
                .unwrap_or_default()
        };
        Ok(Self {
            name: object_get_ci(object, "name")
                .and_then(Value::as_str)
                .map(str::to_owned),
            tokens: map("tokens"),
            dark: map("dark"),
            light: map("light"),
        })
    }

    pub fn to_value(&self) -> Value {
        let mut object = Map::new();
        if let Some(name) = &self.name {
            object.insert("name".into(), Value::String(name.clone()));
        }
        for (key, values) in [
            ("tokens", &self.tokens),
            ("dark", &self.dark),
            ("light", &self.light),
        ] {
            object.insert(
                key.to_owned(),
                Value::Object(values.iter().map(|(k, v)| (k.clone(), v.clone())).collect()),
            );
        }
        Value::Object(object)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct WidgetTokenResolution {
    pub tokens: TokenMap,
    pub problems: Vec<String>,
}

impl WidgetTokenResolution {
    /// Maximum number of problem lines written per resolution; the rest are
    /// summarized so a pack with hundreds of bad keys stays bounded.
    const MAX_REPORTED: usize = 8;

    /// Publishes the problems to the diagnostic log. Unknown keys are still
    /// rejected (never applied); this only makes the rejection visible instead
    /// of silently dropping it at the runtime bridge.
    pub fn report_problems(&self, context: &str) {
        for problem in self.problems.iter().take(Self::MAX_REPORTED) {
            warn_once(&format!("{context}: {problem}"));
        }
        if self.problems.len() > Self::MAX_REPORTED {
            warn_once(&format!(
                "{context}: {} more token problem(s) not shown.",
                self.problems.len() - Self::MAX_REPORTED
            ));
        }
    }
}

impl WidgetPackManifest {
    /// Loads a widget pack from a directory. Errors mention the offending path.
    pub fn load(directory: &Path) -> Result<Self, String> {
        use std::io::Read;
        let path = directory.join(MANIFEST_FILE_NAME);
        let file = fs::File::open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut bytes = Vec::new();
        file.take(MAX_MANIFEST_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        if bytes.len() as u64 > MAX_MANIFEST_BYTES {
            return Err(format!(
                "{} exceeds the {MAX_MANIFEST_BYTES}-byte limit.",
                path.display()
            ));
        }
        let text = String::from_utf8(bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        Self::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// Merged raw layers for a concrete theme (system resolved by the caller).
    pub fn raw_for(&self, theme: AppTheme) -> BTreeMap<&str, &Value> {
        let mut raw: BTreeMap<&str, &Value> = BTreeMap::new();
        for (key, value) in &self.tokens {
            raw.insert(key, value);
        }
        let layer = if theme == AppTheme::Dark {
            &self.dark
        } else {
            &self.light
        };
        for (key, value) in layer {
            raw.insert(key, value);
        }
        raw
    }
}

pub use opentaskbar_core::json::parse_json_lenient;

/// C5 API: resolves typed tokens for a theme. `current` reports a token's existing type so
/// replacements are interpreted like the reference parser does; unknown tokens and bad values go to `problems`.
pub fn resolve_widget_tokens<F>(
    manifest: &WidgetPackManifest,
    theme: AppTheme,
    current: F,
) -> WidgetTokenResolution
where
    F: Fn(&str) -> Option<TokenKind>,
{
    let mut result = WidgetTokenResolution::default();
    let raw = manifest.raw_for(theme);
    if raw.len() > MAX_TOKENS {
        result
            .problems
            .push("Widget theme contains too many token overrides.".into());
        return result;
    }
    for (key, value) in raw {
        // `WidgetPack.Resolve` rejects keys the current resource tree does not know.
        // Rust's registry replaces `Application.Current.Resources[key]`; a heuristic
        // guess must never turn an unknown key into a live override.
        let Some(kind) = current(key).or_else(|| editor_token_kind(key)) else {
            result.problems.push(format!("Unknown token '{key}'."));
            continue;
        };
        match convert(value, kind) {
            Some(token) => {
                // Store the canonical spelling. When a pack authors several case
                // variants of one token, the canonical key always wins; among
                // non-canonical variants the first authored one wins.
                let canonical = super::tokens::canonical_editor_key(key).unwrap_or(key);
                match result.tokens.entry(canonical.to_owned()) {
                    std::collections::btree_map::Entry::Occupied(mut entry) => {
                        if key == canonical {
                            entry.insert(token);
                        }
                    }
                    std::collections::btree_map::Entry::Vacant(entry) => {
                        entry.insert(token);
                    }
                }
            }
            None => result.problems.push(format!(
                "Token '{key}' expects a {} value.",
                kind_name(kind)
            )),
        }
    }
    result
}

/// Alias matching `ThemePacks.ApplyWidgets` naming.
pub fn resolve(
    manifest: &WidgetPackManifest,
    theme: AppTheme,
    current: impl Fn(&str) -> Option<TokenKind>,
) -> WidgetTokenResolution {
    resolve_widget_tokens(manifest, theme, current)
}

pub fn kind_name(kind: TokenKind) -> &'static str {
    match kind {
        TokenKind::Brush => "Brush",
        TokenKind::Color => "Color",
        TokenKind::CornerRadius => "CornerRadius",
        TokenKind::Thickness => "Thickness",
        TokenKind::Double => "double",
        TokenKind::FontFamily => "FontFamily",
        TokenKind::Mode => "string",
    }
}

/// Converts a raw JSON value into the requested typed token.
pub fn convert(value: &Value, kind: TokenKind) -> Option<TokenValue> {
    match kind {
        TokenKind::Brush => parse_brush(value),
        TokenKind::Color => match value {
            Value::String(text) => Rgba::from_hex(text).map(TokenValue::Color),
            _ => None,
        },
        TokenKind::CornerRadius => parse_numbers(value).map(|n| {
            TokenValue::CornerRadius(CornerRadius {
                top_left: n[0] as i32,
                top_right: n[1] as i32,
                bottom_right: n[2] as i32,
                bottom_left: n[3] as i32,
            })
        }),
        TokenKind::Thickness => parse_numbers(value).map(|n| {
            TokenValue::Thickness(Thickness {
                left: n[0] as i32,
                top: n[1] as i32,
                right: n[2] as i32,
                bottom: n[3] as i32,
            })
        }),
        TokenKind::Double => match value {
            Value::Number(n) => {
                let n = n.as_f64()?;
                (n.is_finite() && (0.0..=MAX_DIMENSION).contains(&n))
                    .then_some(TokenValue::Double(n))
            }
            _ => None,
        },
        TokenKind::FontFamily => match value {
            Value::String(text) if !text.trim().is_empty() && text.len() <= MAX_FONT_FAMILY => {
                Some(TokenValue::FontFamily(text.clone()))
            }
            _ => None,
        },
        TokenKind::Mode => match value {
            Value::String(mode) if matches!(mode.as_str(), "Glass" | "Solid" | "None") => {
                Some(TokenValue::Mode(mode.clone()))
            }
            _ => None,
        },
    }
}

/// Brushes accept a named/`#RGB`… colour, a linear gradient object, or a
/// `{"type":"radial",…}` object (`RadialGradientBrush` such as `IconHoverGlow`).
pub fn parse_brush(value: &Value) -> Option<TokenValue> {
    if let Value::String(text) = value {
        return Rgba::from_hex(text).map(TokenValue::Solid);
    }
    let Value::Object(object) = value else {
        return None;
    };
    let Value::Array(raw_stops) = object.get("stops")? else {
        return None;
    };
    if raw_stops.len() < 2 || raw_stops.len() > MAX_GRADIENT_STOPS {
        return None;
    }
    let mut colors = Vec::with_capacity(raw_stops.len());
    for stop in raw_stops {
        let Value::String(text) = stop else {
            return None;
        };
        colors.push(Rgba::from_hex(text)?);
    }

    let positions = if let Some(Value::Array(positions)) = object.get("positions") {
        if positions.len() != colors.len() {
            return None;
        }
        let mut result = Vec::with_capacity(positions.len());
        for position in positions {
            let number = position.as_f64()?;
            if !number.is_finite() || !(0.0..=100.0).contains(&number) {
                return None;
            }
            result.push(number / 100.0);
        }
        result
    } else {
        (0..colors.len())
            .map(|i| i as f64 / (colors.len() - 1) as f64)
            .collect()
    };
    let stops: Vec<GradientStop> = colors
        .into_iter()
        .zip(positions)
        .map(|(color, position)| GradientStop { color, position })
        .collect();

    let kind = object
        .get("type")
        .or_else(|| object.get("kind"))
        .and_then(Value::as_str)
        .unwrap_or("linear")
        .to_ascii_lowercase();
    if kind == "radial" {
        let point = |key: &str, fallback: (f64, f64)| -> Option<(f64, f64)> {
            let Some(Value::Array(values)) = object.get(key) else {
                return Some(fallback);
            };
            let x = values.first()?.as_f64()?;
            let y = values.get(1)?.as_f64()?;
            if !x.is_finite() || !y.is_finite() {
                return None;
            }
            Some((x, y))
        };
        let center = point("center", (0.5, 0.5))?;
        let origin = point("origin", center)?;
        let radius = point("radius", (0.5, 0.5))?;
        if [center.0, center.1, origin.0, origin.1, radius.0, radius.1]
            .iter()
            .any(|v| !(0.0..=2.0).contains(v))
        {
            return None;
        }
        return Some(TokenValue::RadialGradient(RadialGradient::new(
            stops, center, origin, radius,
        )));
    }
    if kind != "linear" {
        return None;
    }

    let direction = object
        .get("direction")
        .and_then(Value::as_str)
        .unwrap_or("vertical")
        .to_ascii_lowercase();
    let (start, end) = if let Some(angle) = object.get("angle").and_then(Value::as_f64) {
        if !angle.is_finite() || !(0.0..=360.0).contains(&angle) {
            return None;
        }
        gradient_endpoints(angle)
    } else {
        match direction.as_str() {
            "horizontal" => ((0.0, 0.5), (1.0, 0.5)),
            "diagonal" => ((0.0, 0.0), (1.0, 1.0)),
            _ => ((0.5, 0.0), (0.5, 1.0)),
        }
    };
    Some(TokenValue::Gradient(Gradient { stops, start, end }))
}

/// One number for all four sides, two (`v,h`), or four (`left,top,right,bottom`).
pub fn parse_numbers(value: &Value) -> Option<[f64; 4]> {
    let parts: Vec<f64> = match value {
        Value::Number(n) => {
            let n = n.as_f64()?;
            vec![n, n, n, n]
        }
        Value::String(text) => text
            .split(',')
            .map(|part| part.trim().parse::<f64>().ok())
            .collect::<Option<Vec<_>>>()?,
        _ => return None,
    };
    if !matches!(parts.len(), 1 | 2 | 4)
        || parts
            .iter()
            .any(|n| !n.is_finite() || !(0.0..=MAX_DIMENSION).contains(n))
    {
        return None;
    }
    Some(match parts.as_slice() {
        [a] => [*a, *a, *a, *a],
        [a, b] => [*a, *b, *a, *b],
        [a, b, c, d] => [*a, *b, *c, *d],
        _ => unreachable!(),
    })
}

#[cfg(test)]
mod tests;
