//! Folder-based theme packs: discovery, portable `.ottheme` export/import and deletion.
//!
//! Windows-independent Rust implementation of `ThemePacks`, `ThemePackTransfer` and `WidgetPack`.
//! Themes are plain directories under a caller-supplied root; a shared file is a zip
//! whose entries are relative to the theme folder (usually under a folder named after it).
//! All archive and identifier handling is validated before anything is written to disk.
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(
    clippy::cast_lossless,
    clippy::map_unwrap_or,
    clippy::unnecessary_debug_formatting
)]

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value};
use zip::write::SimpleFileOptions;

use opentaskbar_core::json::{json_get_ci, parse_json_lenient, relaxed_json, string_ci};
use opentaskbar_core::settings::AppTheme;

use crate::fonts::{BUNDLED_THEME_IDS, embedded_asset_bytes, embedded_asset_paths};
use crate::tokens::{Gradient, RadialGradient, Rgba as TokenRgba, TokenMap, TokenValue};
use crate::widget_pack::{WidgetPackManifest, WidgetTokenResolution};
use zip::{CompressionMethod, ZipArchive, ZipWriter};

/// File at the root of a theme folder that describes it.
pub const MANIFEST_FILE_NAME: &str = "theme.json";
/// Optional design-token overrides inside a theme.
pub const WIDGET_FOLDER: &str = "widgets";
pub const MAX_AUTHOR_LEN: usize = 200;
pub const MAX_DESCRIPTION_LEN: usize = 1000;

/// Top-level keys modeled in `theme.json`.
const THEME_MANIFEST_FIELDS: &[&str] = &["name", "author", "description", "version"];

const MAX_FILE_COUNT: usize = 512;
const MAX_UNCOMPRESSED_BYTES: u64 = 64 * 1024 * 1024;
const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;
pub(crate) const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;
const MAX_WIDGET_BYTES: u64 = 128 * 1024;
const MAX_ID_LEN: usize = 120;

/// Generation of the embedded built-in theme packs.
///
/// Bump whenever anything under `resources/themes` changes. The installed
/// generation is recorded in [`BUNDLED_GENERATION_FILE`]: an older, missing or
/// corrupt marker triggers a refresh, while a newer marker is never refreshed
/// and never lowered, so a downgraded build cannot overwrite newer packs.
const BUNDLED_THEME_GENERATION: u64 = 1;

/// Records the bundled generation installed in the user themes folder.
const BUNDLED_GENERATION_FILE: &str = ".bundled-generation";
/// Guards concurrent refreshes (the dock and settings processes start together).
const BUNDLED_LOCK_FILE: &str = ".bundled-install.lock";
/// Staging folder for a refresh; fixed because the lock serializes refreshes.
const BUNDLED_STAGING_FOLDER: &str = ".bundled-stage";
/// Holds the previous built-in folders until a refresh commits.
const BUNDLED_BACKUP_FOLDER: &str = ".bundled-backup";
/// The generation marker is a short decimal number; anything bigger is corrupt.
const MAX_GENERATION_BYTES: u64 = 32;
/// Lock tokens are a pid plus a nonce.
const MAX_LOCK_BYTES: u64 = 128;
/// A lock older than this was left behind by a crashed process.
const BUNDLED_LOCK_STALE: Duration = Duration::from_secs(300);
/// How long a second process waits for the refresh lock before giving up.
const BUNDLED_LOCK_WAIT_STEP: Duration = Duration::from_millis(25);
const BUNDLED_LOCK_WAIT_STEPS: u32 = 20;

const ALLOWED_EXTENSIONS: &[&str] = &[
    ".json", ".png", ".ico", ".jpg", ".jpeg", ".bmp", ".md", ".txt",
];

/// Description read from `theme.json`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ThemeManifest {
    pub name: String,
    pub author: String,
    pub description: String,
}

/// A discovered theme folder. `id` is the folder name.
///
/// The optional `widgets`/`problems` fields carry The richer reference parity view of a
/// pack; the WIP discovery/export/import APIs keep using `id`, `directory` and `manifest`.
#[derive(Clone, Debug, Default)]
pub struct ThemePack {
    pub id: String,
    pub directory: PathBuf,
    pub manifest: ThemeManifest,
    pub widgets: Option<WidgetPackManifest>,
    pub problems: Vec<String>,
}

/// Themes bundled with the application.
pub fn built_in_ids() -> &'static [&'static str] {
    &BUNDLED_THEME_IDS
}

/// Whether `id` names a built-in theme (case-insensitive).
pub fn is_built_in(id: &str) -> bool {
    built_in_ids()
        .iter()
        .any(|candidate| candidate.eq_ignore_ascii_case(id))
}

/// Folder names are used as settings values, so only plain alphanumeric names with
/// `-`/`_` separators are accepted. No separators, no `..`, no rooted paths.
pub fn is_safe_id(id: &str) -> bool {
    !id.is_empty()
        && id.chars().count() <= MAX_ID_LEN
        && id
            .chars()
            .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
        && !id.contains("..")
}

/// Turns a display name into a safe, non-empty folder name, or `None` when nothing
/// usable remains. Mirrors `ThemePackTransfer.Sanitize`.
pub fn sanitize_id(name: &str) -> Option<String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut cleaned: String = trimmed
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    if cleaned.chars().count() > MAX_ID_LEN {
        cleaned = cleaned.chars().take(MAX_ID_LEN).collect();
    }
    let cleaned = cleaned.trim_matches('-').to_string();
    if is_safe_id(&cleaned) {
        Some(cleaned)
    } else {
        None
    }
}

fn unique_id(root: &Path, name: Option<&str>) -> String {
    let base = name
        .and_then(sanitize_id)
        .unwrap_or_else(|| "theme".to_string());
    let mut id = base.clone();
    let mut suffix = 2u32;
    while root.join(&id).exists() {
        let tail = format!("-{suffix}");
        let keep = MAX_ID_LEN.saturating_sub(tail.chars().count());
        let shortened: String = base.chars().take(keep).collect();
        let shortened = shortened.trim_end_matches('-');
        let stem = if shortened.is_empty() {
            "theme"
        } else {
            shortened
        };
        id = format!("{stem}{tail}");
        suffix += 1;
    }
    id
}

/// Resolves an id inside `root`, rejecting unsafe ids and anything that escapes via
/// symlinks.
fn theme_path(root: &Path, id: &str) -> Option<PathBuf> {
    if !is_safe_id(id) {
        return None;
    }
    let base = std::path::absolute(root).ok()?;
    let candidate = std::path::absolute(base.join(id)).ok()?;
    if !candidate.starts_with(&base) || candidate == base {
        return None;
    }
    if let (Ok(resolved_root), Ok(resolved)) =
        (fs::canonicalize(root), fs::canonicalize(&candidate))
        && !resolved.starts_with(&resolved_root)
    {
        return None;
    }
    Some(candidate)
}

fn path_within(root: &Path, child: &Path) -> bool {
    let (Ok(base), Ok(full)) = (std::path::absolute(root), std::path::absolute(child)) else {
        return false;
    };
    full.starts_with(&base) && full != base
}

fn same_path(a: &Path, b: &Path) -> bool {
    if let (Ok(x), Ok(y)) = (fs::canonicalize(a), fs::canonicalize(b)) {
        return x == y;
    }
    match (std::path::absolute(a), std::path::absolute(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

fn unique_suffix() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!(
        "{}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed),
        nanos
    )
}

fn temp_path(parent: &Path, tag: &str) -> PathBuf {
    parent.join(format!(".{tag}-{}", unique_suffix()))
}

fn read_json_object(path: &Path, max_bytes: u64) -> Option<Value> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > max_bytes {
        return None;
    }
    let text = fs::read_to_string(path).ok()?;
    let value: Value =
        serde_json::from_str(&relaxed_json(text.trim_start_matches('\u{feff}'))).ok()?;
    value.as_object()?;
    Some(value)
}

/// Reads the existing manifest a save merges into. A missing file is absent,
/// but a present one that cannot be read as a JSON object is an error: treating
/// it as absent would silently drop its unmodelled keys on save.
fn read_merge_base(
    base: Option<&Path>,
    relative: &Path,
    max_bytes: u64,
) -> Result<Option<Value>, String> {
    let Some(directory) = base else {
        return Ok(None);
    };
    let path = directory.join(relative);
    let meta = match fs::metadata(&path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("ErrorThemeInstall: {}: {error}", path.display())),
    };
    if !meta.is_file() {
        return Err(format!(
            "ErrorThemeInvalid: {} is not a file",
            path.display()
        ));
    }
    if meta.len() > max_bytes {
        return Err(format!(
            "ErrorThemeInvalid: {} exceeds the {max_bytes}-byte limit",
            path.display()
        ));
    }
    let text = fs::read_to_string(&path)
        .map_err(|error| format!("ErrorThemeInstall: {}: {error}", path.display()))?;
    let value: Value = serde_json::from_str(&relaxed_json(text.trim_start_matches('\u{feff}')))
        .map_err(|error| format!("ErrorThemeInvalid: {}: {error}", path.display()))?;
    if !value.is_object() {
        return Err(format!(
            "ErrorThemeInvalid: {} is not a JSON object",
            path.display()
        ));
    }
    Ok(Some(value))
}

fn load_manifest(directory: &Path) -> Option<ThemeManifest> {
    let value = read_json_object(&directory.join(MANIFEST_FILE_NAME), MAX_MANIFEST_BYTES)?;
    Some(ThemeManifest {
        name: string_ci(&value, "name"),
        author: string_ci(&value, "author"),
        description: string_ci(&value, "description"),
    })
}

fn load_pack(directory: &Path, id: String) -> Option<ThemePack> {
    let mut pack = ThemePack::load(directory).ok()?;
    pack.id = id;
    Some(pack)
}

/// Lists valid theme folders under `root`, sorted by display name.
pub fn discover(root: &Path) -> Vec<ThemePack> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut packs = Vec::new();
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if !kind.is_dir() || kind.is_symlink() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if !is_safe_id(&name) {
            continue;
        }
        if let Some(pack) = load_pack(&entry.path(), name) {
            packs.push(pack);
        }
    }
    packs.sort_by(|a, b| {
        let a = if a.manifest.name.is_empty() {
            &a.id
        } else {
            &a.manifest.name
        };
        let b = if b.manifest.name.is_empty() {
            &b.id
        } else {
            &b.manifest.name
        };
        a.to_lowercase().cmp(&b.to_lowercase())
    });
    packs
}

#[cfg(test)]
/// Contents of `widgets/pack.json` (design-token overrides), or an empty object when
/// the theme has no readable widget pack.
pub fn read_widget_tokens(theme: &ThemePack) -> Value {
    read_json_object(
        &theme.directory.join(WIDGET_FOLDER).join("pack.json"),
        MAX_WIDGET_BYTES,
    )
    .unwrap_or_else(|| Value::Object(Map::new()))
}

fn allowed_extension(path: &Path) -> bool {
    let Some(extension) = path.extension().and_then(|extension| extension.to_str()) else {
        return false;
    };
    let extension = format!(".{}", extension.to_ascii_lowercase());
    ALLOWED_EXTENSIONS.contains(&extension.as_str())
}

fn collect_files(dir: &Path, files: &mut Vec<PathBuf>, total: &mut u64) -> Result<(), String> {
    let entries = fs::read_dir(dir).map_err(|e| format!("ErrorThemeInstall: {e}"))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("ErrorThemeInstall: {e}"))?;
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            collect_files(&entry.path(), files, total)?;
        } else if kind.is_file() {
            if files.len() >= MAX_FILE_COUNT {
                return Err("ErrorThemeInvalid: too many files".to_string());
            }
            if !allowed_extension(&entry.path()) {
                return Err("ErrorThemeInvalid: file type not allowed".to_string());
            }
            let len = entry
                .metadata()
                .map_err(|e| format!("ErrorThemeInstall: {e}"))?
                .len();
            if len > MAX_FILE_BYTES {
                return Err("ErrorThemeInvalid: file too large".to_string());
            }
            *total = (*total)
                .checked_add(len)
                .ok_or_else(|| "ErrorThemeInvalid: theme too large".to_string())?;
            if *total > MAX_UNCOMPRESSED_BYTES {
                return Err("ErrorThemeInvalid: theme too large".to_string());
            }
            files.push(entry.path());
        }
    }
    Ok(())
}

/// Zip entry name for a file relative to the theme folder (always `/`-separated).
fn zip_relative(relative: &Path) -> String {
    relative
        .components()
        .filter_map(|component| match component {
            Component::Normal(part) => Some(part.to_string_lossy().replace('\\', "/")),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// Writes theme `id` as a zip at `destination` via a temporary file + rename.
pub fn export_theme(root: &Path, id: &str, destination: &Path) -> Result<(), String> {
    let Some(source) = theme_path(root, id) else {
        return Err("ErrorThemeInvalid".to_string());
    };
    if !source.is_dir() {
        return Err("ErrorThemeMissing".to_string());
    }

    let mut files = Vec::new();
    let mut total = 0u64;
    collect_files(&source, &mut files, &mut total)?;
    if files.is_empty() {
        return Err("ErrorThemeInvalid: empty theme".to_string());
    }

    let parent = destination
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|e| format!("ErrorThemeInstall: {e}"))?;
    let temporary = temp_path(parent, "ottheme");

    let written = (|| -> Result<(), String> {
        let output = File::create(&temporary).map_err(|e| format!("ErrorThemeInstall: {e}"))?;
        let mut writer = ZipWriter::new(output);
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for path in &files {
            let relative = path
                .strip_prefix(&source)
                .map_err(|e| format!("ErrorThemeInstall: {e}"))?;
            let name = format!("{}/{}", id, zip_relative(relative));
            writer
                .start_file(name, options)
                .map_err(|e| format!("ErrorThemeInstall: {e}"))?;
            let mut input = File::open(path).map_err(|e| format!("ErrorThemeInstall: {e}"))?;
            io::copy(&mut input, &mut writer).map_err(|e| format!("ErrorThemeInstall: {e}"))?;
        }
        writer
            .finish()
            .map_err(|e| format!("ErrorThemeInstall: {e}"))?;
        Ok(())
    })();

    if let Err(error) = written {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    // The previous archive stays until the new one is in place: a failed
    // rename (AV lock, permissions, volume) must never lose the old export.
    replace_file(&temporary, destination)
}

fn is_valid_theme_component(part: &str) -> bool {
    if part.is_empty()
        || part == "."
        || part == ".."
        || part.ends_with('.')
        || part.ends_with(' ')
        || part.encode_utf16().count() > 255
        || part
            .chars()
            .any(|c| c.is_control() || matches!(c, ':' | '<' | '>' | '"' | '|' | '?' | '*'))
    {
        return false;
    }
    let stem = part.split('.').next().unwrap_or(part).to_ascii_uppercase();
    !matches!(
        stem.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

fn extract_safe(archive: &mut ZipArchive<File>, destination: &Path) -> Result<(), String> {
    let mut count = 0usize;
    let mut total = 0u64;
    let mut seen_paths = std::collections::HashSet::<String>::new();
    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|e| format!("ErrorThemeInvalid: {e}"))?;
        if entry.is_dir() {
            continue;
        }
        count += 1;
        if count > MAX_FILE_COUNT {
            return Err("ErrorThemeInvalid: too many files".to_string());
        }
        if entry.size() > MAX_FILE_BYTES {
            return Err("ErrorThemeInvalid: file too large".to_string());
        }
        let declared = total
            .checked_add(entry.size())
            .ok_or_else(|| "ErrorThemeInvalid: theme too large".to_string())?;
        if declared > MAX_UNCOMPRESSED_BYTES {
            return Err("ErrorThemeInvalid: theme too large".to_string());
        }

        // Backslashes are a path separator on Windows, so normalise before checking.
        let raw = entry
            .name()
            .map_err(|e| format!("ErrorThemeInvalid: {e}"))?
            .replace('\\', "/");
        let parts: Vec<&str> = raw.split('/').collect();
        if raw.is_empty()
            || raw.starts_with('/')
            || !parts.iter().all(|part| is_valid_theme_component(part))
            || entry.enclosed_name().is_none()
        {
            return Err("ErrorThemeInvalid: unsafe path in archive".to_string());
        }
        if !seen_paths.insert(raw.to_lowercase()) {
            return Err("ErrorThemeInvalid: duplicate path in archive".to_string());
        }

        let full = destination.join(&raw);
        if !path_within(destination, &full) {
            return Err("ErrorThemeInvalid: unsafe path in archive".to_string());
        }
        if !allowed_extension(&full) {
            return Err("ErrorThemeInvalid: file type not allowed".to_string());
        }
        if let Some(parent) = full.parent() {
            if fs::symlink_metadata(parent).is_ok_and(|m| m.file_type().is_symlink()) {
                return Err("ErrorThemeInvalid: unsafe path in archive".to_string());
            }
            fs::create_dir_all(parent).map_err(|e| format!("ErrorThemeInstall: {e}"))?;
        }

        let mut output = File::create(&full).map_err(|e| format!("ErrorThemeInstall: {e}"))?;
        let mut written = 0u64;
        let mut buffer = [0u8; 8192];
        let result = (|| -> Result<(), String> {
            loop {
                let read = entry
                    .read(&mut buffer)
                    .map_err(|e| format!("ErrorThemeInvalid: {e}"))?;
                if read == 0 {
                    break;
                }
                written = written
                    .checked_add(read as u64)
                    .ok_or_else(|| "ErrorThemeInvalid: theme too large".to_string())?;
                if written > MAX_FILE_BYTES
                    || total
                        .checked_add(written)
                        .is_none_or(|size| size > MAX_UNCOMPRESSED_BYTES)
                {
                    return Err("ErrorThemeInvalid: theme too large".to_string());
                }
                output
                    .write_all(&buffer[..read])
                    .map_err(|e| format!("ErrorThemeInstall: {e}"))?;
            }
            Ok(())
        })();
        drop(output);
        if result.is_err() {
            let _ = fs::remove_file(&full);
            result?;
        }
        total += written;
    }
    Ok(())
}

fn find_theme_dir(staging: &Path) -> Option<PathBuf> {
    // The archive may hold a single theme folder, or the theme laid out at its root.
    if staging.join(MANIFEST_FILE_NAME).is_file() {
        return Some(staging.to_path_buf());
    }
    for entry in fs::read_dir(staging).ok()? {
        let entry = entry.ok()?;
        let path = entry.path();
        if path.join(MANIFEST_FILE_NAME).is_file() {
            return Some(path);
        }
    }
    None
}

/// Validates the manifests the same way `ThemePackTransfer.Validate` does.
fn validate_theme(directory: &Path) -> Result<(), String> {
    let manifest_value = read_json_object(&directory.join(MANIFEST_FILE_NAME), MAX_MANIFEST_BYTES)
        .ok_or("ErrorThemeInvalid")?;
    crate::widget_pack::check_manifest_compatibility(
        &manifest_value,
        "theme.json",
        THEME_MANIFEST_FIELDS,
    )
    .map_err(|error| format!("ErrorThemeInvalid: {error}"))?;
    let manifest = load_manifest(directory).ok_or("ErrorThemeInvalid")?;
    if manifest.author.chars().count() > MAX_AUTHOR_LEN
        || manifest.description.chars().count() > MAX_DESCRIPTION_LEN
    {
        return Err("ErrorThemeInvalid: manifest fields too long".to_string());
    }

    let widgets = directory.join(WIDGET_FOLDER).join("pack.json");
    if widgets.is_file() {
        let value = read_json_object(&widgets, MAX_WIDGET_BYTES)
            .ok_or_else(|| "ErrorThemeInvalid: widgets/pack.json".to_string())?;
        crate::widget_pack::check_manifest_compatibility(
            &value,
            "widgets/pack.json",
            crate::widget_pack::WIDGET_PACK_FIELDS,
        )
        .map_err(|error| format!("ErrorThemeInvalid: {error}"))?;
        for key in ["tokens", "dark", "light"] {
            if json_get_ci(&value, key)
                .and_then(Value::as_object)
                .is_some_and(|map| map.len() > MAX_FILE_COUNT)
            {
                return Err("ErrorThemeInvalid: too many widget tokens".to_string());
            }
        }
        // The runtime drops the whole pack when tokens + the active variant exceed
        // MAX_TOKENS, so reject it at import instead of importing a pack that
        // silently applies nothing. Count unique case-insensitive keys: that is
        // exactly what the runtime resolves after canonicalization, so no pack
        // that works today is rejected.
        let merged_len = |layer: &str| -> usize {
            let mut keys = std::collections::BTreeSet::new();
            for key in ["tokens", layer] {
                if let Some(map) = json_get_ci(&value, key).and_then(Value::as_object) {
                    keys.extend(map.keys().map(|key| key.to_ascii_lowercase()));
                }
            }
            keys.len()
        };
        if merged_len("dark") > crate::widget_pack::MAX_TOKENS
            || merged_len("light") > crate::widget_pack::MAX_TOKENS
        {
            return Err("ErrorThemeInvalid: merged widget tokens exceed the 256 limit".to_string());
        }
    }
    Ok(())
}

/// Imports a `.ottheme` file into `root` and returns the new theme id.
pub fn import_theme(root: &Path, archive: &Path) -> Result<String, String> {
    if !archive.is_file() {
        return Err("ErrorThemeMissing".to_string());
    }
    if fs::metadata(archive)
        .map_err(|e| format!("ErrorThemeInstall: {e}"))?
        .len()
        > MAX_UNCOMPRESSED_BYTES
    {
        return Err("ErrorThemeInvalid".to_string());
    }
    fs::create_dir_all(root).map_err(|e| format!("ErrorThemeInstall: {e}"))?;
    let staging = temp_path(root, "import");
    fs::create_dir_all(&staging).map_err(|e| format!("ErrorThemeInstall: {e}"))?;

    let imported = (|| -> Result<String, String> {
        let file = File::open(archive).map_err(|e| format!("ErrorThemeInstall: {e}"))?;
        let mut zip = ZipArchive::new(file).map_err(|e| format!("ErrorThemeInvalid: {e}"))?;
        extract_safe(&mut zip, &staging)?;

        let theme_dir = find_theme_dir(&staging).ok_or("ErrorThemeInvalid")?;
        validate_theme(&theme_dir)?;
        let manifest = load_manifest(&theme_dir).ok_or("ErrorThemeInvalid")?;

        let id = unique_id(root, Some(&manifest.name));
        let target = root.join(&id);
        if same_path(&theme_dir, &target) || target.exists() {
            return Err("ErrorThemeInvalid".to_string());
        }
        fs::rename(&theme_dir, &target).map_err(|e| format!("ErrorThemeInstall: {e}"))?;
        Ok(id)
    })();

    let _ = fs::remove_dir_all(&staging);
    imported
}

/// Deletes a theme folder after an id safety check.
pub fn delete_theme(root: &Path, id: &str) -> Result<(), String> {
    let Some(path) = theme_path(root, id) else {
        return Err("ErrorThemeInvalid".to_string());
    };
    if !path.is_dir() {
        return Err("ErrorThemeMissing".to_string());
    }
    fs::remove_dir_all(&path).map_err(|e| format!("ErrorThemeInstall: {e}"))
}

#[cfg(test)]
mod tests;

// ---- reference theme-pack parity ----

/// Converts The optional-string manifest view into the WIP String-based view.
fn to_theme_manifest(value: &ThemePackManifest) -> ThemeManifest {
    ThemeManifest {
        name: value.name.clone().unwrap_or_default(),
        author: value.author.clone().unwrap_or_default(),
        description: value.description.clone().unwrap_or_default(),
    }
}

/// alias for [`is_built_in`].
pub fn is_built_in_theme(id: &str) -> bool {
    is_built_in(id)
}

/// alias for [`sanitize_id`].
pub fn sanitize(name: &str) -> Option<String> {
    sanitize_id(name)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ThemePackManifest {
    pub name: Option<String>,
    pub author: Option<String>,
    pub description: Option<String>,
}

impl ThemePackManifest {
    pub(crate) fn from_str(text: &str) -> Result<Self, String> {
        let value = crate::widget_pack::parse_json_lenient(text)?;
        if value.as_object().is_none() {
            return Err("theme.json must be an object".into());
        }
        let string = |key: &str| {
            json_get_ci(&value, key)
                .and_then(Value::as_str)
                .map(str::to_owned)
        };
        Ok(Self {
            name: string("name"),
            author: string("author"),
            description: string("description"),
        })
    }

    pub fn to_string_pretty(&self) -> Result<String, String> {
        let mut object = Map::new();
        for (key, value) in [
            ("name", self.name.as_deref()),
            ("author", self.author.as_deref()),
            ("description", self.description.as_deref()),
        ] {
            if let Some(value) = value {
                object.insert(key.to_owned(), Value::String(value.to_owned()));
            }
        }
        serde_json::to_string_pretty(&Value::Object(object)).map_err(|e| e.to_string())
    }
}

impl ThemePack {
    pub fn load(directory: &Path) -> Result<Self, String> {
        let id = directory
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let manifest_path = directory.join(MANIFEST_FILE_NAME);
        let text = {
            use std::io::Read;
            let file = fs::File::open(&manifest_path)
                .map_err(|e| format!("{}: {e}", manifest_path.display()))?;
            let mut bytes = Vec::new();
            file.take(MAX_MANIFEST_BYTES + 1)
                .read_to_end(&mut bytes)
                .map_err(|e| format!("{}: {e}", manifest_path.display()))?;
            if bytes.len() as u64 > MAX_MANIFEST_BYTES {
                return Err(format!(
                    "{} exceeds the {MAX_MANIFEST_BYTES}-byte limit.",
                    manifest_path.display()
                ));
            }
            String::from_utf8(bytes).map_err(|e| format!("{}: {e}", manifest_path.display()))?
        };
        // Version gate: a manifest authored for a newer schema is rejected as
        // a whole instead of applying only the fields this build understands.
        if let Ok(value) = parse_json_lenient(text.trim_start_matches('\u{feff}')) {
            crate::widget_pack::check_manifest_compatibility(
                &value,
                "theme.json",
                THEME_MANIFEST_FIELDS,
            )
            .map_err(|error| format!("{}: {error}", manifest_path.display()))?;
        }
        // The strict parser is tried first. WIP manifests allow block comments and
        // case-insensitive keys, so fall back to the lenient reader when needed.
        let manifest = ThemePackManifest::from_str(&text)
            .ok()
            .filter(|parsed| {
                parsed
                    .name
                    .as_ref()
                    .is_some_and(|name| !name.trim().is_empty())
            })
            .or_else(|| {
                load_manifest(directory).map(|legacy| ThemePackManifest {
                    name: Some(legacy.name).filter(|name| !name.is_empty()),
                    author: Some(legacy.author).filter(|author| !author.is_empty()),
                    description: Some(legacy.description).filter(|text| !text.is_empty()),
                })
            })
            .ok_or_else(|| format!("{}: invalid theme.json", manifest_path.display()))?;
        if let Some(error) = validate_manifest(&manifest) {
            return Err(format!("{}: {error}", manifest_path.display()));
        }

        let mut problems = Vec::new();
        let widget_dir = directory.join(WIDGET_FOLDER);
        let widget_path = widget_dir.join(crate::widget_pack::MANIFEST_FILE_NAME);
        let mut widgets = None;
        if widget_path.exists() {
            match WidgetPackManifest::load(&widget_dir) {
                Ok(pack) => widgets = Some(pack),
                Err(error) => problems.push(error),
            }
        }
        Ok(Self {
            id,
            directory: directory.to_path_buf(),
            manifest: to_theme_manifest(&manifest),
            widgets,
            problems,
        })
    }

    pub fn display_name(&self) -> &str {
        let name = self.manifest.name.as_str();
        if name.trim().is_empty() {
            &self.id
        } else {
            name
        }
    }

    /// Resolves this pack's widget tokens for a theme, using key-based type inference.
    pub fn resolve_widgets(
        &self,
        theme: opentaskbar_core::settings::AppTheme,
    ) -> WidgetTokenResolution {
        let Some(pack) = self.widgets.as_ref() else {
            return WidgetTokenResolution::default();
        };
        resolve_widget_tokens(pack, theme, |_key| None)
    }
}

/// User theme folder (`%LOCALAPPDATA%\OpenTaskbar\Themes`, uppercase T).
pub fn root() -> PathBuf {
    opentaskbar_core::paths::theme_root()
}

/// Reads a small text file without ever reading more than `max_bytes`.
fn read_bounded_text(path: &Path, max_bytes: u64) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > max_bytes {
        return None;
    }
    // Bounded even if the file is replaced between the metadata check and the read.
    let mut limited = File::open(path).ok()?.take(max_bytes + 1);
    let mut text = String::new();
    limited.read_to_string(&mut text).ok()?;
    (text.len() as u64 <= max_bytes).then_some(text)
}

/// Generation recorded in the themes folder, or `None` when the marker is
/// missing, unreadable or corrupt. Every `None` case is treated as "refresh".
fn installed_bundled_generation(root: &Path) -> Option<u64> {
    read_bounded_text(&root.join(BUNDLED_GENERATION_FILE), MAX_GENERATION_BYTES)?
        .trim()
        .parse()
        .ok()
}

/// Whether the bundled packs on disk must be installed again.
///
/// A newer marker belongs to a newer build and is never refreshed, so a
/// downgrade cannot overwrite it. An equal marker only repairs a missing
/// built-in folder; anything else is refreshed.
fn bundled_refresh_needed(root: &Path, installed: Option<u64>) -> bool {
    match installed {
        Some(generation) if generation > BUNDLED_THEME_GENERATION => false,
        Some(generation) if generation == BUNDLED_THEME_GENERATION => {
            BUNDLED_THEME_IDS.iter().any(|id| !root.join(*id).is_dir())
        }
        _ => true,
    }
}

/// Refresh lock; releases its file when dropped, but only if it still owns it.
struct BundledLock {
    path: PathBuf,
    token: String,
}

impl BundledLock {
    /// Creates the lock file when it is free; never waits.
    fn try_acquire(root: &Path) -> Result<Option<Self>, String> {
        let path = root.join(BUNDLED_LOCK_FILE);
        let token = format!("{} {}", std::process::id(), unique_suffix());
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                if let Err(error) = file.write_all(token.as_bytes()) {
                    drop(file);
                    let _ = fs::remove_file(&path);
                    return Err(format!("ErrorThemeInstall: {error}"));
                }
                Ok(Some(Self { path, token }))
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(None),
            Err(error) => Err(format!("ErrorThemeInstall: {error}")),
        }
    }

    /// Acquires the refresh lock, taking over one abandoned by a crashed
    /// process and waiting briefly for a live owner to finish.
    ///
    /// `Ok(None)` means the lock stayed busy; the caller keeps its current pack.
    fn acquire(root: &Path) -> Result<Option<Self>, String> {
        let path = root.join(BUNDLED_LOCK_FILE);
        let mut waited = false;
        for _ in 0..4 {
            if let Some(lock) = Self::try_acquire(root)? {
                return Ok(Some(lock));
            }
            if lock_is_stale(&path) {
                take_over_stale_lock(root, &path)?;
                continue;
            }
            if waited {
                break;
            }
            wait_for_lock_release(&path);
            waited = true;
        }
        Ok(None)
    }
}

/// Atomically moves a stale lock aside before it is deleted.
fn take_over_stale_lock(root: &Path, path: &Path) -> Result<(), String> {
    let stale = temp_path(root, "stale-lock");
    match fs::rename(path, &stale) {
        Ok(()) => {
            // The owner may have replaced the stale file just before the rename;
            // only discard it when it is still stale, otherwise put it back.
            if lock_is_stale(&stale) {
                let _ = fs::remove_file(&stale);
            } else {
                let _ = fs::rename(&stale, path);
            }
            Ok(())
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("ErrorThemeInstall: {error}")),
    }
}

fn lock_is_stale(path: &Path) -> bool {
    fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|modified| SystemTime::now().duration_since(modified).ok())
        .is_some_and(|age| age > BUNDLED_LOCK_STALE)
}

/// Bounded wait for the owning process to remove its lock.
fn wait_for_lock_release(path: &Path) {
    for _ in 0..BUNDLED_LOCK_WAIT_STEPS {
        if !path.exists() {
            return;
        }
        std::thread::sleep(BUNDLED_LOCK_WAIT_STEP);
    }
}

impl Drop for BundledLock {
    fn drop(&mut self) {
        // A takeover may have replaced the lock in the meantime; never remove
        // a lock this process no longer owns.
        if read_bounded_text(&self.path, MAX_LOCK_BYTES).as_deref() == Some(self.token.as_str()) {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// Writes every embedded theme file into `staging` under its built-in id.
///
/// Paths are validated like the old direct installer, and one that is not under
/// a built-in id is rejected, so a bad asset table can never touch a custom
/// theme folder.
fn stage_bundled(staging: &Path) -> Result<usize, String> {
    let paths = embedded_asset_paths("themes");
    if paths.is_empty() {
        return Err("No built-in theme resources were found.".into());
    }
    let mut written = 0usize;
    for path in paths {
        let relative: &str = path
            .strip_prefix("themes/")
            .ok_or_else(|| format!("Unexpected asset path: {path}"))?;
        let relative = Path::new(relative);
        if !is_safe_relative(relative) {
            return Err(format!(
                "Built-in theme resource path was rejected: {relative:?}"
            ));
        }
        let Some(Component::Normal(id)) = relative.components().next() else {
            return Err(format!("Unexpected asset path: {path}"));
        };
        let id = id.to_string_lossy();
        if !is_built_in(&id) {
            return Err(format!(
                "Built-in theme resource path was rejected: {relative:?}"
            ));
        }
        let bytes = embedded_asset_bytes(path)
            .ok_or_else(|| format!("Built-in theme resource '{path}' is missing."))?;
        let destination = staging.join(relative);
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("ErrorThemeInstall: {e}"))?;
        }
        fs::write(&destination, bytes).map_err(|e| format!("ErrorThemeInstall: {e}"))?;
        written += 1;
    }
    // A missing id would leave a half-installed set after the swap.
    for id in BUNDLED_THEME_IDS {
        if !staging.join(id).join(MANIFEST_FILE_NAME).is_file() {
            return Err(format!("Built-in theme '{id}' is incomplete."));
        }
    }
    Ok(written)
}

/// Moves the staged built-in folders into place, keeping the previous ones in
/// [`BUNDLED_BACKUP_FOLDER`] until the generation marker is committed.
fn swap_bundled(root: &Path, staging: &Path) -> Result<(), String> {
    let backup_root = root.join(BUNDLED_BACKUP_FOLDER);
    fs::create_dir_all(&backup_root).map_err(|e| format!("ErrorThemeInstall: {e}"))?;
    let mut swapped: Vec<&str> = Vec::new();
    for id in BUNDLED_THEME_IDS {
        if let Err(error) = swap_one(root, staging, &backup_root, id) {
            return Err(match restore_bundled(root, &backup_root, &swapped) {
                Ok(()) => error,
                Err(rollback) => format!("{error}; rollback: {rollback}"),
            });
        }
        swapped.push(id);
    }
    Ok(())
}

/// Replaces one built-in folder; the old folder is left in `backup_root`.
fn swap_one(root: &Path, staging: &Path, backup_root: &Path, id: &str) -> Result<(), String> {
    let target = root.join(id);
    let staged = staging.join(id);
    let backup = backup_root.join(id);
    let moved_old = if target.exists() {
        fs::rename(&target, &backup).map_err(|e| format!("ErrorThemeInstall: {e}"))?;
        true
    } else {
        false
    };
    if let Err(error) = fs::rename(&staged, &target) {
        let restore = if moved_old {
            fs::rename(&backup, &target).err()
        } else {
            None
        };
        return Err(match restore {
            Some(restore) => format!("ErrorThemeInstall: {error}; restore {id}: {restore}"),
            None => format!("ErrorThemeInstall: {error}"),
        });
    }
    Ok(())
}

/// Restores the folders captured before a failed refresh.
///
/// A folder without a previous copy is removed again so the set matches the
/// pre-refresh state. Backups stay on disk when a restore fails, so no theme
/// content is ever lost.
fn restore_bundled(root: &Path, backup_root: &Path, ids: &[&str]) -> Result<(), String> {
    let mut problems = Vec::new();
    for id in ids.iter().rev() {
        let target = root.join(id);
        let backup = backup_root.join(id);
        if let Err(error) = remove_path(&target) {
            problems.push(format!("{id}: {error}"));
            continue;
        }
        if backup.exists()
            && let Err(error) = fs::rename(&backup, &target)
        {
            problems.push(format!("{id}: {error}"));
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("; "))
    }
}

/// Removes a file or directory, treating an already missing path as success.
fn remove_path(path: &Path) -> io::Result<()> {
    match fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(_) => fs::remove_file(path),
    }
}

/// Restores folders left half-swapped by a crash and drops superseded backups.
///
/// Entries that cannot be restored are kept so a later run can retry; the
/// backup folder is removed only once it is empty.
fn recover_bundled(root: &Path) {
    let backup_root = root.join(BUNDLED_BACKUP_FOLDER);
    if !backup_root.is_dir() {
        return;
    }
    for id in BUNDLED_THEME_IDS {
        let target = root.join(id);
        let backup = backup_root.join(id);
        if !backup.exists() {
            continue;
        }
        if target.exists() {
            // The swap for this id completed; the backup is superseded.
            let _ = remove_path(&backup);
        } else {
            let _ = fs::rename(&backup, &target);
        }
    }
    let empty = fs::read_dir(&backup_root).is_ok_and(|mut entries| entries.next().is_none());
    if empty {
        let _ = fs::remove_dir(&backup_root);
    }
}

/// Records the installed generation atomically, never lowering a marker that a
/// newer build already wrote.
fn write_bundled_generation(root: &Path, installed: Option<u64>) -> Result<(), String> {
    if installed.is_some_and(|generation| generation >= BUNDLED_THEME_GENERATION) {
        return Ok(());
    }
    write_file_atomic(
        &root.join(BUNDLED_GENERATION_FILE),
        &format!("{BUNDLED_THEME_GENERATION}\n"),
    )
}

/// Installs the bundled themes into the user themes folder, refreshing them when
/// the embedded generation changed. Returns the number of files written.
///
/// An existing install is updated in place, but only the twelve built-in ids are
/// touched: custom theme folders are never read, moved or removed. A refresh
/// that fails leaves the previous packs in place and keeps the old marker, so
/// it is retried on the next start.
pub fn install_bundled() -> Result<usize, String> {
    let destination_root = root();
    fs::create_dir_all(&destination_root).map_err(|e| e.to_string())?;
    if !bundled_refresh_needed(
        &destination_root,
        installed_bundled_generation(&destination_root),
    ) {
        // Common path: only pay for cleanup when a crash left something behind.
        if bundled_leftovers_exist(&destination_root)
            && let Some(_lock) = BundledLock::try_acquire(&destination_root)?
        {
            return refresh_bundled_locked(&destination_root);
        }
        return Ok(0);
    }
    let Some(_lock) = BundledLock::acquire(&destination_root)? else {
        // The winner owns the refresh; this process keeps its current pack.
        return Ok(0);
    };
    refresh_bundled_locked(&destination_root)
}

/// Refreshes the built-in packs while the caller owns the refresh lock.
///
/// The marker is re-checked first: another process may have refreshed while
/// this one waited for the lock. Crash leftovers are removed before staging.
fn refresh_bundled_locked(root: &Path) -> Result<usize, String> {
    let installed = installed_bundled_generation(root);
    if !bundled_refresh_needed(root, installed) {
        clean_bundled_leftovers(root);
        return Ok(0);
    }
    recover_bundled(root);
    let staging = root.join(BUNDLED_STAGING_FOLDER);
    let _ = remove_path(&staging);
    let result = (|| -> Result<usize, String> {
        fs::create_dir_all(&staging).map_err(|e| format!("ErrorThemeInstall: {e}"))?;
        let written = stage_bundled(&staging)?;
        swap_bundled(root, &staging)?;
        if let Err(error) = write_bundled_generation(root, installed) {
            // The marker is the commit point: a failed write restores the old packs.
            let backup_root = root.join(BUNDLED_BACKUP_FOLDER);
            let rollback = restore_bundled(root, &backup_root, &BUNDLED_THEME_IDS);
            if rollback.is_ok() {
                let _ = remove_path(&backup_root);
            }
            return Err(match rollback {
                Ok(()) => error,
                Err(rollback) => format!("{error}; rollback: {rollback}"),
            });
        }
        let _ = remove_path(&root.join(BUNDLED_BACKUP_FOLDER));
        Ok(written)
    })();
    let _ = remove_path(&staging);
    result
}

/// Whether a crashed refresh left its staging or backup folder behind.
fn bundled_leftovers_exist(root: &Path) -> bool {
    root.join(BUNDLED_STAGING_FOLDER).exists() || root.join(BUNDLED_BACKUP_FOLDER).exists()
}

/// Removes crash leftovers; the caller must own the refresh lock.
fn clean_bundled_leftovers(root: &Path) {
    let _ = remove_path(&root.join(BUNDLED_STAGING_FOLDER));
    let _ = remove_path(&root.join(BUNDLED_BACKUP_FOLDER));
}

fn is_safe_relative(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
        && !path.to_string_lossy().contains("..")
}

/// Validates manifest field lengths (`ThemePackTransfer.Validate`).
pub fn validate_manifest(manifest: &ThemePackManifest) -> Option<&'static str> {
    if manifest
        .author
        .as_ref()
        .is_some_and(|author| author.chars().count() > MAX_AUTHOR_LEN)
    {
        return Some("theme.json Author is too long.");
    }
    if manifest
        .description
        .as_ref()
        .is_some_and(|description| description.chars().count() > MAX_DESCRIPTION_LEN)
    {
        return Some("theme.json Description is too long.");
    }
    None
}

/// Recursive copy helper from `ThemePackTransfer.CopyDirectory`.
/// Skips symbolic links so saving/copying a theme cannot disclose files outside its folder.
pub fn copy_directory(source: &Path, destination: &Path) -> std::io::Result<()> {
    fs::create_dir_all(destination)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            continue;
        }
        let from = entry.path();
        let to = destination.join(entry.file_name());
        if file_type.is_dir() {
            copy_directory(&from, &to)?;
        } else if file_type.is_file() {
            fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

/// Full creation API used by the settings UI (name + author).
pub fn create_theme_named(
    name: &str,
    author: Option<&str>,
    based_on_id: Option<&str>,
) -> Result<ThemePack, String> {
    let themes_root = root();
    fs::create_dir_all(&themes_root).map_err(|e| e.to_string())?;
    let id = unique_id(&themes_root, Some(name));
    let target = themes_root.join(&id);
    fs::create_dir_all(&target).map_err(|e| e.to_string())?;

    if let Some(based) = based_on_id.filter(|id| is_safe_id(id)) {
        let source = themes_root.join(based);
        if source.is_dir() {
            copy_directory(&source, &target).map_err(|e| e.to_string())?;
        }
    }

    let manifest = ThemePackManifest {
        name: Some(name.trim().to_owned()),
        author: author
            .map(str::trim)
            .filter(|a| !a.is_empty())
            .map(str::to_owned),
        description: None,
    };
    if let Some(error) = validate_manifest(&manifest) {
        return Err(error.to_owned());
    }
    let text = manifest.to_string_pretty()?;
    fs::write(target.join(MANIFEST_FILE_NAME), text).map_err(|e| e.to_string())?;
    ThemePack::load(&target)
}

/// C5 API name: resolves typed widget tokens for a theme from a widget pack manifest.
pub fn resolve_widget_tokens(
    manifest: &WidgetPackManifest,
    theme: opentaskbar_core::settings::AppTheme,
    current: impl Fn(&str) -> Option<crate::tokens::TokenKind>,
) -> WidgetTokenResolution {
    crate::widget_pack::resolve_widget_tokens(manifest, theme, current)
}

/// Applies a selected theme pack's widget tokens as a layered `TokenMap` for `ThemeManager`.
///
/// This is the runtime bridge, so resolution problems (unknown token, wrong
/// type, too many tokens) are published to the diagnostic log here instead of
/// being discarded. Unknown keys are still rejected and never applied.
pub fn widgets_override(pack: &ThemePack, theme: opentaskbar_core::settings::AppTheme) -> TokenMap {
    let resolution = pack.resolve_widgets(theme);
    if !resolution.problems.is_empty() {
        resolution.report_problems(&format!("Theme '{}'", pack.id));
    }
    resolution.tokens
}

/// Five representative swatches extracted from a theme pack for settings cards and pickers.
///
/// The `Rgba` fields are the compact summary contract: a gradient is flattened
/// to its first stop and an authored transparent value stays transparent
/// (alpha 0) instead of being replaced with a stock colour. `detail` keeps the
/// full resolved brushes for consumers that can render gradients and
/// transparency faithfully.
#[derive(Debug, Clone, PartialEq)]
pub struct ThemePreviewSwatches {
    pub surface: TokenRgba,
    pub card: TokenRgba,
    pub accent: TokenRgba,
    pub text: TokenRgba,
    pub border: TokenRgba,
    pub detail: ThemePreviewDetail,
}

impl ThemePreviewSwatches {
    fn from_detail(detail: ThemePreviewDetail) -> Self {
        Self {
            surface: detail.surface.summary_rgba(),
            card: detail.card.summary_rgba(),
            accent: detail.accent.summary_rgba(),
            text: detail.text.summary_rgba(),
            border: detail.border.summary_rgba(),
            detail,
        }
    }
}

/// One resolved preview brush. Unlike a flat summary colour it keeps the
/// authored gradient stops and an explicit transparent value, so a card can
/// show what the theme would actually paint.
#[derive(Clone, Debug, PartialEq)]
pub enum PreviewSwatch {
    Solid(TokenRgba),
    Gradient(Gradient),
    Radial(RadialGradient),
}

impl Default for PreviewSwatch {
    fn default() -> Self {
        Self::Solid(TokenRgba::new(0, 0, 0, 0))
    }
}

impl PreviewSwatch {
    /// Lossy single-colour summary: a solid colour as authored (alpha
    /// included), or a gradient's first stop. Gradients keep their full stops
    /// in the variant; transparent is never replaced with a stock colour.
    pub fn summary_rgba(&self) -> TokenRgba {
        match self {
            Self::Solid(color) => *color,
            Self::Gradient(gradient) => gradient
                .stops
                .first()
                .map_or(TokenRgba::default(), |stop| stop.color),
            Self::Radial(gradient) => gradient
                .stops
                .first()
                .map_or(TokenRgba::default(), |stop| stop.color),
        }
    }

    /// Fully transparent paint (every stop has alpha 0).
    pub fn is_transparent(&self) -> bool {
        match self {
            Self::Solid(color) => color.a == 0,
            Self::Gradient(gradient) => gradient.stops.iter().all(|stop| stop.color.a == 0),
            Self::Radial(gradient) => gradient.stops.iter().all(|stop| stop.color.a == 0),
        }
    }

    /// CSS/GPUI angle for a linear gradient (`0` = up, clockwise). `None` for
    /// other swatches. Derived from the resolved endpoints so `direction`-based
    /// packs and angle-based packs behave the same.
    pub fn linear_angle_deg(&self) -> Option<f32> {
        let Self::Gradient(gradient) = self else {
            return None;
        };
        let dx = gradient.end.0 - gradient.start.0;
        let dy = gradient.end.1 - gradient.start.1;
        Some(dx.atan2(-dy).to_degrees().rem_euclid(360.0) as f32)
    }
}

/// Full resolved brushes behind a theme card's compact swatch summary.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ThemePreviewDetail {
    pub surface: PreviewSwatch,
    pub card: PreviewSwatch,
    pub accent: PreviewSwatch,
    pub text: PreviewSwatch,
    pub border: PreviewSwatch,
}

fn effective_preview_theme(theme: AppTheme) -> AppTheme {
    match theme {
        AppTheme::Dark | AppTheme::Light => theme,
        AppTheme::System | AppTheme::Unknown => {
            if crate::windows_palette::system_is_dark() {
                AppTheme::Dark
            } else {
                AppTheme::Light
            }
        }
    }
}

/// Stock palette layer for the preview: the same map the live engine seeds, so
/// the two resolvers cannot drift.
fn preview_base_tokens(is_dark: bool) -> TokenMap {
    crate::theme::default_palette(is_dark)
}

/// Reusable preview inputs for one theme polarity: the stock palette layer and
/// the Windows personalization layer. Build it once per gallery fill and
/// resolve any number of candidate packs without re-reading the registry or
/// touching global theme state.
#[derive(Clone, Debug)]
pub struct ThemePreviewLayers {
    theme: AppTheme,
    base: TokenMap,
    windows: TokenMap,
}

impl ThemePreviewLayers {
    /// Resolves the polarity once and reads the Windows palette once.
    pub fn new(theme: AppTheme) -> Self {
        let theme = effective_preview_theme(theme);
        let is_dark = theme == AppTheme::Dark;
        Self {
            theme,
            base: preview_base_tokens(is_dark),
            windows: crate::windows_palette::read_for(is_dark).tokens().clone(),
        }
    }

    /// Full preview detail for `pack` (gradients and transparency preserved).
    ///
    /// This is the render-side resolver: it never reports token problems and
    /// never writes diagnostics. Only the runtime bridge
    /// [`widgets_override`] reports them.
    pub fn detail(&self, pack: &ThemePack) -> ThemePreviewDetail {
        let pack_tokens = pack.resolve_widgets(self.theme).tokens;
        self.resolve(&pack_tokens)
    }

    /// Compact swatches for `pack`.
    pub fn swatches(&self, pack: &ThemePack) -> ThemePreviewSwatches {
        ThemePreviewSwatches::from_detail(self.detail(pack))
    }

    /// Swatches for the "Windows appearance" card: no theme pack applied.
    pub fn windows_swatches(&self) -> ThemePreviewSwatches {
        ThemePreviewSwatches::from_detail(self.resolve(&TokenMap::new()))
    }

    fn resolve(&self, pack: &TokenMap) -> ThemePreviewDetail {
        let layers = [&self.base, &self.windows, pack];
        ThemePreviewDetail {
            surface: resolve_preview_swatch(&layers, &["DockMaterial"], false),
            card: resolve_preview_swatch(
                &layers,
                &["SettingsControl", "WidgetCard", "SettingsBackground"],
                false,
            ),
            accent: resolve_preview_swatch(&layers, &["AccentBrush", "WidgetAccent"], true),
            text: resolve_preview_swatch(&layers, &["TextPrimary"], true),
            border: resolve_preview_swatch(
                &layers,
                &["DockBorderMaterial", "StrokeSubtle", "WidgetCardStroke"],
                false,
            ),
        }
    }
}

fn resolve_preview_swatch(layers: &[&TokenMap], keys: &[&str], visible: bool) -> PreviewSwatch {
    // Same layer-first alias and dock-chrome suppression policy as the live theme.
    let resolved = if visible {
        crate::theme::stack_resolve_alias_visible(layers, keys)
    } else {
        crate::theme::stack_resolve_alias(layers, keys)
    };
    match resolved {
        Some(TokenValue::Solid(color) | TokenValue::Color(color)) => PreviewSwatch::Solid(color),
        Some(TokenValue::Gradient(gradient)) => PreviewSwatch::Gradient(gradient),
        Some(TokenValue::RadialGradient(gradient)) => PreviewSwatch::Radial(gradient),
        _ => PreviewSwatch::default(),
    }
}

/// Full preview detail for `pack` (gradients and transparency preserved).
pub fn preview_detail(pack: &ThemePack, theme: AppTheme) -> ThemePreviewDetail {
    ThemePreviewLayers::new(theme).detail(pack)
}

/// Resolves five representative preview swatches from `pack` for `theme`
/// through the real layer chain (stock palette, Windows personalization,
/// candidate pack) without mutating global state.
pub fn preview_swatches(pack: &ThemePack, theme: AppTheme) -> ThemePreviewSwatches {
    ThemePreviewLayers::new(theme).swatches(pack)
}

/// Swatches for the "Windows appearance" card: stock palette plus Windows
/// personalization, with no theme pack applied.
pub fn preview_windows_swatches(theme: AppTheme) -> ThemePreviewSwatches {
    ThemePreviewLayers::new(theme).windows_swatches()
}

/// Moves a freshly written temporary file onto `destination`, replacing it
/// atomically (the shared retrying `MoveFileExW` helper keeps the previous file
/// intact when the move fails).
fn replace_file(source: &Path, destination: &Path) -> Result<(), String> {
    opentaskbar_core::settings::replace_file_with_retry(source, destination)
        .map_err(|e| format!("ErrorThemeInstall: {e}"))
}

fn write_file_atomic(path: &Path, contents: &str) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| "ErrorThemeInstall: missing parent directory".to_owned())?;
    fs::create_dir_all(parent).map_err(|e| format!("ErrorThemeInstall: {e}"))?;
    let temporary = temp_path(parent, "tmp");
    if let Err(error) = fs::write(&temporary, contents) {
        let _ = fs::remove_file(&temporary);
        return Err(format!("ErrorThemeInstall: {error}"));
    }
    replace_file(&temporary, path)
}

/// Writes the two files of a saved pack as one rollback-safe unit: the previous
/// contents are captured first, and a failure of the second write restores the
/// first instead of leaving a half-updated pack behind. This is error-safe, not
/// crash-atomic across both files: a process stop between the two replacements
/// can leave one file new and one old (each file is replaced atomically and is
/// never lost).
fn write_pack_files(target: &Path, manifest_json: &str, widgets_json: &str) -> Result<(), String> {
    let manifest_path = target.join(MANIFEST_FILE_NAME);
    let widgets_path = target
        .join(WIDGET_FOLDER)
        .join(crate::widget_pack::MANIFEST_FILE_NAME);
    if let Some(parent) = widgets_path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("ErrorThemeInstall: {e}"))?;
    }
    // Both files are small and already bounded by the manifest size limits.
    // Only a truly missing manifest may later be removed on rollback; an
    // existing but unreadable one aborts before anything is written.
    let previous_manifest = match fs::read(&manifest_path) {
        Ok(contents) => Some(contents),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(format!("ErrorThemeInstall: {error}")),
    };
    write_file_atomic(&manifest_path, manifest_json)?;
    if let Err(error) = write_file_atomic(&widgets_path, widgets_json) {
        return Err(
            match restore_file(&manifest_path, previous_manifest.as_deref()) {
                Ok(()) => error,
                Err(restore_error) => format!("{error}; {restore_error}"),
            },
        );
    }
    Ok(())
}

/// Puts `contents` back at `path`, removing it when it did not exist before.
fn restore_file(path: &Path, contents: Option<&[u8]>) -> Result<(), String> {
    match contents {
        Some(contents) => {
            let text =
                std::str::from_utf8(contents).map_err(|e| format!("ErrorThemeInstall: {e}"))?;
            write_file_atomic(path, text)
        }
        None => fs::remove_file(path)
            .or_else(|error| {
                if error.kind() == io::ErrorKind::NotFound {
                    Ok(())
                } else {
                    Err(error)
                }
            })
            .map_err(|e| format!("ErrorThemeInstall: {e}")),
    }
}

/// Creates or updates a user-authored custom theme pack under `root` with `theme.json`
/// and `widgets/pack.json`. Rejects built-in theme IDs and unsafe folder slugs.
pub fn save_custom_theme(
    root: &Path,
    id: Option<&str>,
    manifest: &ThemePackManifest,
    widgets: &WidgetPackManifest,
) -> Result<ThemePack, String> {
    save_custom_theme_from(root, None, id, manifest, widgets)
}

/// Like [`save_custom_theme`], but a newly created pack starts as a full copy of
/// `source_id`: custom icons, extra assets and manifest metadata (author,
/// description, license, unknown fields) survive "Save as new". Updating an
/// existing `id` keeps the folder's assets and only rewrites the two manifests.
pub fn save_custom_theme_from(
    root: &Path,
    source_id: Option<&str>,
    id: Option<&str>,
    manifest: &ThemePackManifest,
    widgets: &WidgetPackManifest,
) -> Result<ThemePack, String> {
    if let Some(error) = validate_manifest(manifest) {
        return Err(error.to_owned());
    }
    fs::create_dir_all(root).map_err(|e| format!("ErrorThemeInstall: {e}"))?;
    let folder_id = if let Some(explicit) = id {
        let trimmed = explicit.trim();
        if !is_safe_id(trimmed) {
            return Err("ErrorThemeInvalid: invalid theme id".to_owned());
        }
        if is_built_in_theme(trimmed) {
            return Err(format!("Built-in theme '{trimmed}' cannot be overwritten."));
        }
        trimmed.to_owned()
    } else {
        let mut candidate = unique_id(root, manifest.name.as_deref());
        if is_built_in_theme(&candidate) {
            let custom_name = format!("{candidate}-custom");
            candidate = unique_id(root, Some(&custom_name));
        }
        candidate
    };
    let Some(target) = theme_path(root, &folder_id) else {
        return Err("ErrorThemeInvalid".to_owned());
    };
    let created = !target.exists();
    let source = source_id
        .filter(|source| *source != folder_id.as_str())
        .and_then(|source| theme_path(root, source))
        .filter(|source| source.is_dir());
    // Read the files we are about to replace (or inherit, for a new copy) before
    // writing anything so a serialization error cannot leave a partial pack.
    let base = if created {
        source.as_deref()
    } else {
        Some(target.as_path())
    };
    let manifest_json = manifest_json_with_base(
        read_merge_base(base, Path::new(MANIFEST_FILE_NAME), MAX_MANIFEST_BYTES)?,
        manifest,
    )?;
    let widgets_json = widgets_json_with_base(
        read_merge_base(
            base,
            &Path::new(WIDGET_FOLDER).join(crate::widget_pack::MANIFEST_FILE_NAME),
            MAX_WIDGET_BYTES,
        )?,
        widgets,
    )?;
    if widgets_json.len() as u64 > MAX_WIDGET_BYTES {
        return Err("ErrorThemeInvalid: widgets/pack.json too large".to_owned());
    }

    if created {
        // Build the new pack beside its final location and move it in as one
        // rename, so an interrupted copy never looks like a valid theme.
        let staging = temp_path(root, "theme");
        let written = fs::create_dir_all(&staging)
            .map_err(|e| format!("ErrorThemeInstall: {e}"))
            .and_then(|()| match &source {
                Some(source) => {
                    copy_directory(source, &staging).map_err(|e| format!("ErrorThemeInstall: {e}"))
                }
                None => Ok(()),
            })
            .and_then(|()| write_pack_files(&staging, &manifest_json, &widgets_json))
            .and_then(|()| {
                fs::rename(&staging, &target).map_err(|e| format!("ErrorThemeInstall: {e}"))
            });
        if let Err(error) = written {
            let _ = fs::remove_dir_all(&staging);
            return Err(error);
        }
    } else {
        write_pack_files(&target, &manifest_json, &widgets_json)?;
    }
    match ThemePack::load(&target) {
        Ok(pack) => Ok(pack),
        Err(error) => {
            if created {
                let _ = fs::remove_dir_all(&target);
            }
            Err(error)
        }
    }
}

/// Replaces `key` in `object`, dropping differently-cased duplicates so a
/// legacy `"Name"` never survives next to the canonical `"name"`.
fn insert_manifest_key(object: &mut Map<String, Value>, key: &str, value: Value) {
    object.retain(|existing, _| !existing.eq_ignore_ascii_case(key));
    object.insert(key.to_owned(), value);
}

/// Serializes a theme manifest, keeping keys of the base object (license, version,
/// future metadata) that [`ThemePackManifest`] does not model.
fn manifest_json_with_base(
    base: Option<Value>,
    manifest: &ThemePackManifest,
) -> Result<String, String> {
    let mut object = base
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    for (key, value) in [
        ("name", &manifest.name),
        ("author", &manifest.author),
        ("description", &manifest.description),
    ] {
        if let Some(value) = value {
            insert_manifest_key(&mut object, key, Value::String(value.clone()));
        }
    }
    serde_json::to_string_pretty(&Value::Object(object)).map_err(|e| e.to_string())
}

/// Serializes a widget pack, keeping unmodelled keys of the base object.
fn widgets_json_with_base(
    base: Option<Value>,
    widgets: &WidgetPackManifest,
) -> Result<String, String> {
    let mut object = base
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    let typed = widgets.to_value();
    if let Value::Object(typed) = typed {
        for (key, value) in typed {
            insert_manifest_key(&mut object, &key, value);
        }
    }
    serde_json::to_string_pretty(&Value::Object(object)).map_err(|e| e.to_string())
}

#[cfg(test)]
mod parity_tests;
