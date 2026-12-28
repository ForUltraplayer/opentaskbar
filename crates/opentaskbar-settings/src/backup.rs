// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
use crate::*;

// ---------------------------------------------------------------------------
// Full backup (.otbackup) stored-ZIP writer/reader via the workspace `zip` crate.
// `FullBackupArchive.cs` packs manifest + settings + pins + active theme folder.
// ---------------------------------------------------------------------------

fn write_stored_zip(entries: &[(String, Vec<u8>)]) -> Result<Vec<u8>, String> {
    use std::io::Write as _;
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut cursor);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for (name, data) in entries {
            writer.start_file(name, opts).map_err(|e| e.to_string())?;
            writer.write_all(data).map_err(|e| e.to_string())?;
        }
        writer.finish().map_err(|e| e.to_string())?;
    }
    Ok(cursor.into_inner())
}

/// Creates a ZIP archive with stored (uncompressed) entries.
#[cfg(test)]
pub fn zip_store(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    write_stored_zip(entries).unwrap_or_default()
}

/// Largest `.otbackup` archive accepted from disk (and largest total payload
/// unpacked from one archive).
pub const MAX_BACKUP_ARCHIVE_BYTES: u64 = 32 * 1024 * 1024;
/// Largest single entry accepted from a `.otbackup` archive.
pub const MAX_BACKUP_ENTRY_BYTES: u64 = 16 * 1024 * 1024;
/// Largest number of central-directory entries accepted from a `.otbackup` archive.
/// Covers `manifest.json`, `settings.json`, `pins.json`, up to `MAX_THEME_FILES`
/// theme files, and directory entries with headroom while bounding map/metadata work.
pub const MAX_BACKUP_ENTRIES: usize = 1024;

fn read_bounded(mut reader: impl std::io::Read, limit: u64) -> Result<Vec<u8>, String> {
    use std::io::Read as _;
    let mut data = Vec::new();
    reader
        .by_ref()
        .take(limit.saturating_add(1))
        .read_to_end(&mut data)
        .map_err(|e| e.to_string())?;
    if data.len() as u64 > limit {
        return Err(loc::t(loc::Key::BackupInvalidArchive).to_owned());
    }
    Ok(data)
}

/// Reads a backup archive from disk without trusting its size.
pub fn read_backup_file(path: &std::path::Path) -> Result<Vec<u8>, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    if let Ok(metadata) = file.metadata()
        && metadata.len() > MAX_BACKUP_ARCHIVE_BYTES
    {
        return Err(loc::t(loc::Key::BackupInvalidArchive).to_owned());
    }
    read_bounded(file, MAX_BACKUP_ARCHIVE_BYTES)
}

/// Reads stored ZIP entries (rejects compressed entries with a clear error).
///
/// Entry sizes in the ZIP header are attacker-controlled, so payloads are
/// streamed through a bounded reader instead of being pre-allocated from them.
pub fn zip_unstore(bytes: &[u8]) -> Result<BTreeMap<String, Vec<u8>>, String> {
    if bytes.len() as u64 > MAX_BACKUP_ARCHIVE_BYTES {
        return Err(loc::t(loc::Key::BackupInvalidArchive).to_owned());
    }
    let mut archive =
        zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| e.to_string())?;
    if archive.len() > MAX_BACKUP_ENTRIES {
        return Err(loc::t(loc::Key::BackupInvalidArchive).to_owned());
    }
    let mut out = BTreeMap::new();
    let mut remaining = MAX_BACKUP_ARCHIVE_BYTES;
    for i in 0..archive.len() {
        let mut file = archive.by_index(i).map_err(|e| e.to_string())?;
        if file.is_dir() {
            continue;
        }
        if file.compression() != zip::CompressionMethod::Stored {
            return Err(loc::t(loc::Key::BackupCompressedEntriesUnsupported).to_owned());
        }
        let name = file.name().map_err(|e| e.to_string())?.into_owned();
        let limit = MAX_BACKUP_ENTRY_BYTES.min(remaining);
        let data = read_bounded(&mut file, limit)?;
        remaining -= data.len() as u64;
        if out.insert(name, data).is_some() {
            return Err(loc::t(loc::Key::BackupInvalidArchive).to_owned());
        }
    }
    Ok(out)
}

/// Longest Windows file-name component, in UTF-16 code units.
const MAX_ARCHIVE_COMPONENT_UTF16: usize = 255;

/// DOS device names are reserved even with an extension (`CON.txt`). Windows
/// also reserves the superscript digits (`COM¹`, `LPT³`).
fn is_reserved_windows_name(component: &str) -> bool {
    let stem = component.split('.').next().unwrap_or(component);
    let upper = stem.trim_end_matches([' ', '.']).to_uppercase();
    if matches!(
        upper.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$"
    ) {
        return true;
    }
    let prefix: String = upper.chars().take(3).collect();
    let rest: Vec<char> = upper.chars().skip(3).collect();
    (prefix == "COM" || prefix == "LPT")
        && rest.len() == 1
        && matches!(rest[0], '1'..='9' | '¹' | '²' | '³')
}

/// Case-insensitive Windows ordinal comparison of archive-relative names.
fn compare_windows_names(a: &[u16], b: &[u16]) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    use windows_sys::Win32::Globalization::{
        CSTR_EQUAL, CSTR_GREATER_THAN, CSTR_LESS_THAN, CompareStringOrdinal,
    };
    let (Ok(len_a), Ok(len_b)) = (i32::try_from(a.len()), i32::try_from(b.len())) else {
        return a.len().cmp(&b.len());
    };
    // SAFETY: both pointers reference `len` initialized UTF-16 code units for
    // the duration of the call, and CompareStringOrdinal only reads them.
    let result = unsafe { CompareStringOrdinal(a.as_ptr(), len_a, b.as_ptr(), len_b, 1) };
    match result {
        CSTR_LESS_THAN => Ordering::Less,
        CSTR_EQUAL => Ordering::Equal,
        CSTR_GREATER_THAN => Ordering::Greater,
        _ => a.cmp(b),
    }
}

/// Strict, unambiguous component policy for archive-relative paths. Windows
/// ignores trailing dots/spaces and treats device names specially, so those
/// spellings must never reach the filesystem.
fn valid_archive_component(component: &str) -> bool {
    !component.is_empty()
        && component != "."
        && component != ".."
        && !component.ends_with([' ', '.'])
        && !is_reserved_windows_name(component)
        && component.encode_utf16().count() <= MAX_ARCHIVE_COMPONENT_UTF16
        && !component
            .chars()
            .any(|c| c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '\\' | '|' | '?' | '*'))
}

/// Mirrors the theme-pack file-count limit.
const MAX_THEME_FILES: usize = 512;
/// Mirrors the theme-pack extension allowlist.
const ALLOWED_THEME_EXTENSIONS: &[&str] = &[
    ".json", ".png", ".ico", ".jpg", ".jpeg", ".bmp", ".md", ".txt",
];

fn allowed_theme_extension(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .map(|extension| format!(".{}", extension.to_ascii_lowercase()))
        .is_some_and(|extension| ALLOWED_THEME_EXTENSIONS.contains(&extension.as_str()))
}

/// Accepts only relative paths made exclusively of normal components with
/// unambiguous Windows spellings.
///
/// Rooted paths (`/Users/...`), drive/UNC prefixes, `.`/`..`, empty
/// components, trailing dots/spaces, reserved device names, control
/// characters, Windows-invalid characters and overlong components are all
/// rejected. The caller must still verify the joined destination stays under
/// its intended root (see [`target_within_root`]).
pub fn safe_backup_path(name: &str) -> Option<std::path::PathBuf> {
    if name.is_empty() {
        return None;
    }
    let path = std::path::Path::new(name);
    if path.is_absolute() {
        return None;
    }
    // Defense in depth: reject `..` explicitly so traversal stays rejected
    // even if the Normal-only loop below is refactored.
    if path
        .components()
        .any(|component| matches!(component, std::path::Component::ParentDir))
    {
        return None;
    }
    if name
        .split('/')
        .any(|component| !valid_archive_component(component))
    {
        return None;
    }
    let mut any = false;
    for component in path.components() {
        if !matches!(component, std::path::Component::Normal(_)) {
            return None;
        }
        any = true;
    }
    any.then(|| path.to_path_buf())
}

/// Resolves `rel` under `root`, checking every existing ancestor before
/// creating the next missing component and re-checking containment after each
/// step. A junction or reparse point therefore cannot redirect the write
/// outside the root.
///
/// Residual risk (TOCTOU): a directory can still be swapped for a reparse
/// point between the containment check and the subsequent file operation,
/// because the operations are path-based rather than handle-relative.
fn target_within_root(
    root: &std::path::Path,
    rel: &std::path::Path,
) -> Result<std::path::PathBuf, String> {
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    let name = rel
        .file_name()
        .ok_or_else(|| loc::t(loc::Key::BackupInvalidArchive))?;
    let mut current = root.clone();
    for component in rel
        .parent()
        .unwrap_or(std::path::Path::new(""))
        .components()
    {
        let std::path::Component::Normal(part) = component else {
            return Err(loc::t(loc::Key::BackupInvalidArchive).to_owned());
        };
        current.push(part);
        match std::fs::symlink_metadata(&current) {
            Ok(metadata) if metadata.file_type().is_dir() => {}
            Ok(_) => return Err(loc::t(loc::Key::BackupInvalidArchive).to_owned()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                match std::fs::create_dir(&current) {
                    Ok(()) => {}
                    Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
                    Err(err) => return Err(err.to_string()),
                }
            }
            Err(err) => return Err(err.to_string()),
        }
        current = current.canonicalize().map_err(|e| e.to_string())?;
        if !current.starts_with(&root) {
            return Err(loc::t(loc::Key::BackupInvalidArchive).to_owned());
        }
    }
    Ok(current.join(name))
}

pub fn theme_folder() -> std::path::PathBuf {
    paths::theme_root()
}

fn push_backup_entry(
    files: &mut Vec<(String, Vec<u8>)>,
    total: &mut u64,
    name: String,
    data: Vec<u8>,
) -> Result<(), String> {
    if data.len() as u64 > MAX_BACKUP_ENTRY_BYTES {
        return Err(loc::t(loc::Key::BackupInvalidArchive).to_owned());
    }
    *total = total
        .checked_add(data.len() as u64)
        .ok_or_else(|| loc::t(loc::Key::BackupInvalidArchive))?;
    if *total > MAX_BACKUP_ARCHIVE_BYTES {
        return Err(loc::t(loc::Key::BackupInvalidArchive).to_owned());
    }
    files.push((name, data));
    Ok(())
}

/// Maximum nesting accepted while collecting theme assets for export.
const MAX_THEME_DEPTH: usize = 32;

/// Logs a bounded, single-line reason for leaving a theme entry out of an
/// export. Import remains strict; export skips only what it cannot safely pack.
fn log_theme_export_skip(path: &std::path::Path, reason: &str) {
    let mut message = format!("Theme export skipped {}: {reason}", path.display());
    if message.chars().count() > 240 {
        message = message.chars().take(239).collect();
        message.push('…');
    }
    opentaskbar_core::log::warn(message);
}

fn collect_theme_files(
    dir: &std::path::Path,
    relative: &str,
    files: &mut Vec<(String, Vec<u8>)>,
    total: &mut u64,
    count: &mut usize,
    depth: usize,
) -> Result<(), String> {
    if depth > MAX_THEME_DEPTH {
        log_theme_export_skip(dir, "maximum theme directory depth reached");
        return Ok(());
    }
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err.to_string()),
    };
    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(err) => {
                log_theme_export_skip(&path, &err.to_string());
                continue;
            }
        };
        if file_type.is_symlink() {
            continue;
        }
        let name = if let Ok(name) = entry.file_name().into_string() {
            name
        } else {
            log_theme_export_skip(&path, "non-Unicode file name");
            continue;
        };
        let relative = if relative.is_empty() {
            name
        } else {
            format!("{relative}/{name}")
        };
        if file_type.is_dir() {
            collect_theme_files(&path, &relative, files, total, count, depth + 1)?;
        } else if file_type.is_file() {
            if *count >= MAX_THEME_FILES {
                log_theme_export_skip(dir, "theme file limit reached");
                return Ok(());
            }
            let archive_name = format!("theme/{relative}");
            let Some(valid_path) = safe_backup_path(&archive_name) else {
                log_theme_export_skip(&path, "invalid archive name");
                continue;
            };
            if !allowed_theme_extension(&valid_path) {
                log_theme_export_skip(&path, "unsupported theme file extension");
                continue;
            }
            let remaining = MAX_BACKUP_ARCHIVE_BYTES.saturating_sub(*total);
            if remaining == 0 {
                log_theme_export_skip(dir, "theme size limit reached");
                return Ok(());
            }
            let limit = MAX_BACKUP_ENTRY_BYTES.min(remaining);
            let file = match std::fs::File::open(&path) {
                Ok(file) => file,
                Err(err) => {
                    log_theme_export_skip(&path, &err.to_string());
                    continue;
                }
            };
            let data = match read_bounded(file, limit) {
                Ok(data) => data,
                Err(err) => {
                    log_theme_export_skip(&path, &err);
                    continue;
                }
            };
            if let Err(err) = push_backup_entry(files, total, archive_name, data) {
                log_theme_export_skip(&path, &err);
                continue;
            }
            *count += 1;
        }
    }
    Ok(())
}

/// Builds a full backup, enforcing the same limits the importer accepts.
pub fn try_build_backup(settings: &DockSettings) -> Result<Vec<u8>, String> {
    let mut pins = Map::new();
    pins.insert("PinnedApps".to_owned(), json!(settings.user_pinned_apps));
    pins.insert(
        "UnpinnedApps".to_owned(),
        json!(settings.user_unpinned_apps),
    );
    pins.insert(
        "PinnedBackgroundApps".to_owned(),
        json!(settings.user_pinned_background_apps),
    );
    pins.insert("PinOrder".to_owned(), json!(settings.pin_order));

    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    let mut total = 0u64;
    // The repository contract pins this spelling; keep it in sync with
    // settings::BACKUP_MANIFEST_VERSION (checked at compile time below).
    const _: () = assert!(settings::BACKUP_MANIFEST_VERSION == 1);
    push_backup_entry(
        &mut files,
        &mut total,
        "manifest.json".to_owned(),
        serde_json::to_vec_pretty(&json!({
            "Format": "OpenTaskbarFullBackup",
            "Version": 1,
            "CreatedUtc": chrono_stamp(),
        }))
        .map_err(|e| e.to_string())?,
    )?;
    push_backup_entry(
        &mut files,
        &mut total,
        "settings.json".to_owned(),
        serde_json::to_vec_pretty(settings).map_err(|e| e.to_string())?,
    )?;
    push_backup_entry(
        &mut files,
        &mut total,
        "pins.json".to_owned(),
        serde_json::to_vec_pretty(&pins).map_err(|e| e.to_string())?,
    )?;

    let theme_start = files.len();
    let mut theme_count = 0usize;
    collect_theme_files(
        &theme_folder(),
        "",
        &mut files,
        &mut total,
        &mut theme_count,
        0,
    )?;
    files[theme_start..].sort_by(|a, b| a.0.cmp(&b.0));
    let archive = write_stored_zip(&files)?;
    if archive.len() as u64 > MAX_BACKUP_ARCHIVE_BYTES {
        return Err(loc::t(loc::Key::BackupInvalidArchive).to_owned());
    }
    Ok(archive)
}

/// Test-only compatibility wrapper. Production callers use
/// [`try_build_backup`] so a failure cannot silently produce an empty archive.
#[cfg(test)]
pub fn build_backup(settings: &DockSettings) -> Vec<u8> {
    try_build_backup(settings).unwrap_or_default()
}

pub fn chrono_stamp() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    // ISO-like UTC stamp without a chrono dependency; only used for display in the manifest.
    let days = secs / 86_400;
    let (year, month, day) = civil_from_days(days as i64);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        (secs / 3600) % 24,
        (secs / 60) % 60,
        secs % 60
    )
}

use opentaskbar_core::civil_from_days;

#[derive(Clone, Debug, Default)]
pub struct BackupPreview {
    pub valid: bool,
    pub error: Option<String>,
    pub settings: Option<DockSettings>,
    pub theme_files: usize,
    pub pinned_apps: usize,
}

pub fn inspect_backup(bytes: &[u8]) -> BackupPreview {
    let entries = match zip_unstore(bytes) {
        Ok(entries) => entries,
        Err(err) => {
            return BackupPreview {
                valid: false,
                error: Some(err),
                ..Default::default()
            };
        }
    };
    let manifest = entries.get("manifest.json").map(Vec::as_slice);
    let manifest_ok = manifest
        .and_then(|raw| serde_json::from_slice::<Value>(raw).ok())
        .and_then(|v| {
            v.as_object().and_then(|map| {
                map.iter()
                    .find(|(key, _)| key.eq_ignore_ascii_case("format"))
                    .and_then(|(_, val)| val.as_str())
                    .map(|s| s == "OpenTaskbarFullBackup")
            })
        })
        .unwrap_or(false);
    if !manifest_ok {
        return BackupPreview {
            valid: false,
            error: Some(loc::t(loc::Key::BackupNotOtbackupArchive).to_owned()),
            ..Default::default()
        };
    }
    if !settings::backup_manifest_version_supported(manifest) {
        return BackupPreview {
            valid: false,
            error: Some(loc::t(loc::Key::BackupInvalidArchive).to_owned()),
            ..Default::default()
        };
    }
    let theme_files = match theme_entries(&entries) {
        Ok(themes) => themes.len(),
        Err(err) => {
            return BackupPreview {
                valid: false,
                error: Some(err),
                ..Default::default()
            };
        }
    };
    let settings = entries
        .get("settings.json")
        .and_then(|raw| settings::parse_settings_json(raw).ok());
    let pinned_apps = entries
        .get("pins.json")
        .and_then(|raw| serde_json::from_slice::<Value>(raw).ok())
        .and_then(|v| v.get("PinnedApps")?.as_array().map(Vec::len))
        .unwrap_or(0);
    BackupPreview {
        valid: settings.is_some(),
        error: if settings.is_some() {
            None
        } else {
            Some(loc::t(loc::Key::BackupSettingsMissingOrCorrupt).to_owned())
        },
        settings,
        theme_files,
        pinned_apps,
    }
}

/// Prefix of the temporary staging folder used while importing theme files.
/// A `.otbackup` is unpacked here first so a failure can never leave a
/// half-written theme file in the live theme folder.
pub const THEME_STAGING_PREFIX: &str = ".staging-";
/// Prefix of the temporary folder that holds originals while themes commit.
pub const THEME_ROLLBACK_PREFIX: &str = ".rollback-";

static NEXT_TEMP_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn unique_name(prefix: &str) -> String {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    let sequence = NEXT_TEMP_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{prefix}{}-{unique}-{sequence}", std::process::id())
}

fn unique_dir(root: &std::path::Path, prefix: &str) -> std::path::PathBuf {
    root.join(unique_name(prefix))
}

fn unique_file(parent: &std::path::Path, prefix: &str) -> std::path::PathBuf {
    parent.join(unique_name(prefix))
}

/// Creates a unique leaf directory under an existing root, retrying with a
/// fresh name if another process raced us to the same path.
fn create_unique_dir(root: &std::path::Path, prefix: &str) -> Result<std::path::PathBuf, String> {
    for _ in 0..16 {
        let path = unique_dir(root, prefix);
        match std::fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(err.to_string()),
        }
    }
    Err(loc::t(loc::Key::BackupInvalidArchive).to_owned())
}

/// Validated `theme/…` entries shared by the staging and commit passes.
///
/// Any invalid theme path rejects the whole archive instead of being skipped,
/// and destinations are compared case-insensitively so two entries can never
/// resolve to the same Windows file.
pub fn theme_entries(
    entries: &BTreeMap<String, Vec<u8>>,
) -> Result<Vec<(std::path::PathBuf, &[u8])>, String> {
    let mut themes = Vec::new();
    for (name, data) in entries {
        let Some(rel) = name.strip_prefix("theme/") else {
            continue;
        };
        let path = safe_backup_path(rel).ok_or_else(|| loc::t(loc::Key::BackupInvalidArchive))?;
        if path.as_os_str().is_empty()
            || themes.len() >= MAX_THEME_FILES
            || !allowed_theme_extension(&path)
        {
            return Err(loc::t(loc::Key::BackupInvalidArchive).to_owned());
        }
        themes.push((path, data.as_slice()));
    }
    // Sort with the Windows ordinal comparator so the duplicate check uses the
    // same case-insensitive identity as the filesystem.
    let mut order: Vec<(Vec<u16>, usize)> = themes
        .iter()
        .enumerate()
        .map(|(index, (path, _))| {
            (
                path.to_string_lossy().encode_utf16().collect::<Vec<_>>(),
                index,
            )
        })
        .collect();
    order.sort_by(|a, b| compare_windows_names(&a.0, &b.0));
    if order
        .windows(2)
        .any(|pair| compare_windows_names(&pair[0].0, &pair[1].0) == std::cmp::Ordering::Equal)
    {
        return Err(loc::t(loc::Key::BackupInvalidArchive).to_owned());
    }
    Ok(themes)
}

/// Full backup import prepared in two phases: [`PreparedBackupImport::prepare`]
/// validates the archive and stages theme payloads, and
/// [`PreparedBackupImport::commit_themes_guarded`] writes them into the live
/// theme folder behind an RAII guard. The Settings UI saves settings after the
/// theme commit and finalizes the guard only when that save succeeds; dropping
/// an unfinalized guard restores the original themes, so a refused settings
/// write never leaves imported theme files behind. Dropping a prepared import
/// removes its staging directory.
pub struct PreparedBackupImport {
    settings: DockSettings,
    root: std::path::PathBuf,
    staging: Option<std::path::PathBuf>,
    themes: Vec<std::path::PathBuf>,
}

impl Drop for PreparedBackupImport {
    fn drop(&mut self) {
        if let Some(staging) = self.staging.take() {
            remove_temp_dir(&staging, "theme staging");
        }
    }
}

fn remove_temp_dir(path: &std::path::Path, label: &str) {
    if let Err(err) = std::fs::remove_dir_all(path)
        && err.kind() != std::io::ErrorKind::NotFound
    {
        opentaskbar_core::log::error(format!(
            "Could not remove {label} directory {}: {err}",
            path.display()
        ));
    }
}

/// Atomically writes `data` over `target` through a temporary file in the same
/// directory, so the target is never absent or partially written.
fn atomic_write(target: &std::path::Path, data: &[u8]) -> Result<(), String> {
    use std::io::Write as _;
    let parent = target
        .parent()
        .ok_or_else(|| loc::t(loc::Key::BackupInvalidArchive))?;
    let tmp = unique_file(parent, ".theme-import-");
    let result = (|| -> std::io::Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        file.write_all(data)?;
        file.sync_all()?;
        drop(file);
        settings::replace_file_with_retry(&tmp, target)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result.map_err(|e| e.to_string())
}

/// Atomically restores `source` over `target` while leaving `source` intact
/// for a later recovery attempt if the replace fails.
fn atomic_restore(source: &std::path::Path, target: &std::path::Path) -> Result<(), String> {
    let parent = target
        .parent()
        .ok_or_else(|| loc::t(loc::Key::BackupInvalidArchive))?;
    let tmp = unique_file(parent, ".theme-restore-");
    std::fs::copy(source, &tmp).map_err(|e| e.to_string())?;
    settings::replace_file_with_retry(&tmp, target).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        e.to_string()
    })
}

/// A committed theme import that rolls back on drop unless
/// [`ThemeCommit::finalize`] is called.
///
/// The Settings UI commits themes first, saves settings second, and finalizes
/// only after that save succeeded. Dropping the guard restores the original
/// theme files, so a refused settings write never leaves imported themes
/// behind.
pub struct ThemeCommit {
    settings: DockSettings,
    staging: std::path::PathBuf,
    rollback: std::path::PathBuf,
    written: Vec<std::path::PathBuf>,
    backups: Vec<(std::path::PathBuf, std::path::PathBuf)>,
    finalized: bool,
}

impl ThemeCommit {
    pub fn settings(&self) -> &DockSettings {
        &self.settings
    }

    /// Keeps the committed themes and removes the temporary directories.
    pub fn finalize(mut self) {
        self.finalized = true;
        remove_temp_dir(&self.rollback, "theme rollback");
        remove_temp_dir(&self.staging, "theme staging");
    }

    /// Rolls the theme writes back and reports whether every original could be
    /// restored. On error the rollback directory is kept for recovery.
    pub fn rollback(mut self) -> Result<(), String> {
        self.finalized = true;
        self.rollback_inner()
    }

    fn rollback_inner(&mut self) -> Result<(), String> {
        let mut restored = true;
        for (target, backup) in self.backups.iter().rev() {
            if let Some(parent) = target.parent()
                && let Err(err) = std::fs::create_dir_all(parent)
            {
                opentaskbar_core::log::error(format!(
                    "Theme rollback could not create {}: {err}",
                    parent.display()
                ));
                restored = false;
            }
            if let Err(err) = atomic_restore(backup, target) {
                opentaskbar_core::log::error(format!(
                    "Theme rollback could not restore {} from {}: {err}",
                    target.display(),
                    backup.display()
                ));
                restored = false;
            }
        }
        for target in self.written.iter().rev() {
            // Targets with a backup were restored atomically above.
            if self
                .backups
                .iter()
                .any(|(backup_target, _)| backup_target == target)
            {
                continue;
            }
            if let Err(err) = std::fs::remove_file(target)
                && err.kind() != std::io::ErrorKind::NotFound
            {
                opentaskbar_core::log::error(format!(
                    "Theme rollback could not remove {}: {err}",
                    target.display()
                ));
                restored = false;
            }
        }
        if restored {
            if let Err(err) = std::fs::remove_dir_all(&self.rollback)
                && err.kind() != std::io::ErrorKind::NotFound
            {
                opentaskbar_core::log::error(format!(
                    "Theme rollback could not remove {}: {err}",
                    self.rollback.display()
                ));
                restored = false;
            }
        } else {
            opentaskbar_core::log::error(format!(
                "Theme import rollback was incomplete; original files were kept in {}",
                self.rollback.display()
            ));
        }
        remove_temp_dir(&self.staging, "theme staging");
        if restored {
            Ok(())
        } else {
            Err(format!(
                "{}: {}",
                loc::t(loc::Key::BackupImportFailed),
                self.rollback.display()
            ))
        }
    }
}

impl Drop for ThemeCommit {
    fn drop(&mut self) {
        if !self.finalized {
            // Best-effort fallback; explicit callers use `rollback` and can
            // surface an incomplete restore.
            let _ = self.rollback_inner();
        }
    }
}

impl PreparedBackupImport {
    pub fn settings(&self) -> &DockSettings {
        &self.settings
    }

    /// Writes the staged themes into the live folder and returns an RAII guard
    /// that restores them on drop unless it is finalized.
    pub fn commit_themes_guarded(mut self) -> Result<ThemeCommit, String> {
        let rollback = create_unique_dir(&self.root, THEME_ROLLBACK_PREFIX)?;
        let staging = self
            .staging
            .take()
            .ok_or_else(|| loc::t(loc::Key::BackupInvalidArchive))?;
        let settings = self.settings.clone();
        let mut written: Vec<std::path::PathBuf> = Vec::new();
        let mut backups: Vec<(std::path::PathBuf, std::path::PathBuf)> = Vec::new();
        let committed = (|| -> Result<(), String> {
            for rel in &self.themes {
                let source = staging.join(rel);
                let data = std::fs::read(&source).map_err(|e| e.to_string())?;
                let target = target_within_root(&self.root, rel)?;
                match std::fs::symlink_metadata(&target) {
                    Ok(metadata) if metadata.file_type().is_file() => {
                        let backup = rollback.join(rel);
                        if let Some(parent) = backup.parent() {
                            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                        }
                        // Copy, never rename: the original must stay in place
                        // until the atomic replace below succeeds.
                        std::fs::copy(&target, &backup).map_err(|e| e.to_string())?;
                        backups.push((target.clone(), backup));
                    }
                    Ok(_) => return Err(loc::t(loc::Key::BackupInvalidArchive).to_owned()),
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                    Err(err) => return Err(err.to_string()),
                }
                atomic_write(&target, &data)?;
                written.push(target);
            }
            Ok(())
        })();
        match committed {
            Ok(()) => Ok(ThemeCommit {
                settings,
                staging,
                rollback,
                written,
                backups,
                finalized: false,
            }),
            Err(message) => {
                let guard = ThemeCommit {
                    settings,
                    staging,
                    rollback,
                    written,
                    backups,
                    finalized: false,
                };
                match guard.rollback() {
                    Ok(()) => Err(message),
                    Err(rollback_error) => Err(format!("{message}; {rollback_error}")),
                }
            }
        }
    }

    /// Commits themes and keeps them. Callers that persist settings afterwards
    /// must use [`Self::commit_themes_guarded`] so a failed save can roll back.
    pub fn commit_themes(self) -> Result<DockSettings, String> {
        let guard = self.commit_themes_guarded()?;
        let settings = guard.settings.clone();
        guard.finalize();
        Ok(settings)
    }
}

impl PreparedBackupImport {
    pub fn prepare(bytes: &[u8], root: &std::path::Path) -> Result<Self, String> {
        let preview = inspect_backup(bytes);
        if !preview.valid {
            return Err(preview
                .error
                .unwrap_or_else(|| loc::t(loc::Key::BackupInvalidArchive).to_owned()));
        }
        let entries = zip_unstore(bytes)?;
        let mut next = preview
            .settings
            .ok_or_else(|| loc::t(loc::Key::BackupNoSettingsInArchive))?;
        if let Some(pins) = entries.get("pins.json")
            && let Ok(value) = serde_json::from_slice::<Value>(pins)
        {
            let list = |key: &str| -> Vec<String> {
                value
                    .get(key)
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_owned)
                            .collect()
                    })
                    .unwrap_or_default()
            };
            next.user_pinned_apps = list("PinnedApps");
            next.user_unpinned_apps = list("UnpinnedApps");
            next.user_pinned_background_apps = list("PinnedBackgroundApps");
            next.pin_order = value.get("PinOrder").and_then(Value::as_array).map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            });
        }

        let themes = theme_entries(&entries)?;

        std::fs::create_dir_all(root).map_err(|e| e.to_string())?;
        let staging = create_unique_dir(root, THEME_STAGING_PREFIX)?;

        let staged = (|| -> Result<(), String> {
            for (rel, data) in &themes {
                let target = target_within_root(&staging, rel)?;
                std::fs::write(&target, data).map_err(|e| e.to_string())?;
            }
            Ok(())
        })();
        if let Err(err) = staged {
            remove_temp_dir(&staging, "theme staging");
            return Err(err);
        }

        Ok(Self {
            settings: next,
            root: root.to_path_buf(),
            staging: Some(staging),
            themes: themes.into_iter().map(|(rel, _)| rel).collect(),
        })
    }
}
