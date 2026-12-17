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
pub fn zip_store(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    write_stored_zip(entries).unwrap_or_default()
}

/// Largest `.otbackup` archive accepted from disk (and largest total payload
/// unpacked from one archive).
pub const MAX_BACKUP_ARCHIVE_BYTES: u64 = 32 * 1024 * 1024;
/// Largest single entry accepted from a `.otbackup` archive.
pub const MAX_BACKUP_ENTRY_BYTES: u64 = 16 * 1024 * 1024;

fn read_bounded(mut reader: impl std::io::Read, limit: u64) -> Result<Vec<u8>, String> {
    use std::io::Read as _;
    let mut data = Vec::new();
    reader
        .by_ref()
        .take(limit.saturating_add(1))
        .read_to_end(&mut data)
        .map_err(|e| e.to_string())?;
    if data.len() as u64 > limit {
        return Err(loc::t("BackupInvalidArchive"));
    }
    Ok(data)
}

/// Reads a backup archive from disk without trusting its size.
pub fn read_backup_file(path: &std::path::Path) -> Result<Vec<u8>, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    if let Ok(metadata) = file.metadata()
        && metadata.len() > MAX_BACKUP_ARCHIVE_BYTES
    {
        return Err(loc::t("BackupInvalidArchive"));
    }
    read_bounded(file, MAX_BACKUP_ARCHIVE_BYTES)
}

/// Reads stored ZIP entries (rejects compressed entries with a clear error).
///
/// Entry sizes in the ZIP header are attacker-controlled, so payloads are
/// streamed through a bounded reader instead of being pre-allocated from them.
pub fn zip_unstore(bytes: &[u8]) -> Result<BTreeMap<String, Vec<u8>>, String> {
    if bytes.len() as u64 > MAX_BACKUP_ARCHIVE_BYTES {
        return Err(loc::t("BackupInvalidArchive"));
    }
    let mut archive =
        zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| e.to_string())?;
    let mut out = BTreeMap::new();
    let mut remaining = MAX_BACKUP_ARCHIVE_BYTES;
    for i in 0..archive.len() {
        let mut file = archive.by_index(i).map_err(|e| e.to_string())?;
        if file.compression() != zip::CompressionMethod::Stored {
            return Err(loc::t("BackupCompressedEntriesUnsupported"));
        }
        let name = file.name().map_err(|e| e.to_string())?.into_owned();
        let limit = MAX_BACKUP_ENTRY_BYTES.min(remaining);
        let data = read_bounded(&mut file, limit)?;
        remaining -= data.len() as u64;
        if out.insert(name, data).is_some() {
            return Err(loc::t("BackupInvalidArchive"));
        }
    }
    Ok(out)
}

/// Longest Windows file-name component, in UTF-16 code units.
const MAX_ARCHIVE_COMPONENT_UTF16: usize = 255;

/// DOS device names are reserved even with an extension (`CON.txt`).
fn is_reserved_windows_name(component: &str) -> bool {
    let stem = component.split('.').next().unwrap_or(component);
    let upper = stem
        .trim_end_matches(|c| c == ' ' || c == '.')
        .to_ascii_uppercase();
    if matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL") {
        return true;
    }
    let bytes = upper.as_bytes();
    bytes.len() == 4
        && (bytes.starts_with(b"COM") || bytes.starts_with(b"LPT"))
        && matches!(bytes[3], b'1'..=b'9')
}

/// Strict, unambiguous component policy for archive-relative paths. Windows
/// ignores trailing dots/spaces and treats device names specially, so those
/// spellings must never reach the filesystem.
fn valid_archive_component(component: &str) -> bool {
    !component.is_empty()
        && component != "."
        && component != ".."
        && !component.ends_with(|c| c == ' ' || c == '.')
        && !is_reserved_windows_name(component)
        && component.encode_utf16().count() <= MAX_ARCHIVE_COMPONENT_UTF16
        && !component
            .chars()
            .any(|c| c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '\\' | '|' | '?' | '*'))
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

/// Resolves `rel` under `root` and verifies (after creating the parent) that
/// the canonicalized parent is still inside the canonicalized root, so a
/// junction or reparse point cannot redirect the write elsewhere.
fn target_within_root(
    root: &std::path::Path,
    rel: &std::path::Path,
) -> Result<std::path::PathBuf, String> {
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    let target = root.join(rel);
    let parent = target
        .parent()
        .ok_or_else(|| loc::t("BackupInvalidArchive"))?;
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let parent = parent.canonicalize().map_err(|e| e.to_string())?;
    if !parent.starts_with(&root) {
        return Err(loc::t("BackupInvalidArchive"));
    }
    let name = target
        .file_name()
        .ok_or_else(|| loc::t("BackupInvalidArchive"))?;
    Ok(parent.join(name))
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
        return Err(loc::t("BackupInvalidArchive"));
    }
    *total = total
        .checked_add(data.len() as u64)
        .ok_or_else(|| loc::t("BackupInvalidArchive"))?;
    if *total > MAX_BACKUP_ARCHIVE_BYTES {
        return Err(loc::t("BackupInvalidArchive"));
    }
    files.push((name, data));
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

    let mut theme_files: Vec<(String, Vec<u8>)> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(theme_folder()) {
        for entry in entries {
            let entry = entry.map_err(|e| e.to_string())?;
            if !entry.path().is_file() {
                continue;
            }
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| loc::t("BackupInvalidArchive"))?;
            let rel = safe_backup_path(&format!("theme/{name}"))
                .ok_or_else(|| loc::t("BackupInvalidArchive"))?;
            let file = std::fs::File::open(entry.path()).map_err(|e| e.to_string())?;
            let data = read_bounded(file, MAX_BACKUP_ENTRY_BYTES)?;
            theme_files.push((rel.to_string_lossy().into_owned(), data));
        }
    }
    theme_files.sort_by(|a, b| a.0.cmp(&b.0));
    for (name, data) in theme_files {
        push_backup_entry(&mut files, &mut total, name, data)?;
    }
    let archive = write_stored_zip(&files)?;
    if archive.len() as u64 > MAX_BACKUP_ARCHIVE_BYTES {
        return Err(loc::t("BackupInvalidArchive"));
    }
    Ok(archive)
}

/// Compatibility wrapper for callers that cannot surface an export error.
/// The UI uses [`try_build_backup`] so failures are reported instead of
/// producing an empty archive.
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
            v.get("Format")
                .and_then(Value::as_str)
                .map(|s| s == "OpenTaskbarFullBackup")
        })
        .unwrap_or(false);
    if !manifest_ok {
        return BackupPreview {
            valid: false,
            error: Some(loc::t("BackupNotOtbackupArchive")),
            ..Default::default()
        };
    }
    if !settings::backup_manifest_version_supported(manifest) {
        return BackupPreview {
            valid: false,
            error: Some(loc::t("BackupInvalidArchive")),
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
            Some(loc::t("BackupSettingsMissingOrCorrupt"))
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

fn unique_dir(root: &std::path::Path, prefix: &str) -> std::path::PathBuf {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    root.join(format!("{prefix}{}-{unique}", std::process::id()))
}

pub fn staging_dir(root: &std::path::Path) -> std::path::PathBuf {
    unique_dir(root, THEME_STAGING_PREFIX)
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
    let mut seen = HashSet::new();
    for (name, data) in entries {
        let Some(rel) = name.strip_prefix("theme/") else {
            continue;
        };
        let path = safe_backup_path(rel).ok_or_else(|| loc::t("BackupInvalidArchive"))?;
        if path.as_os_str().is_empty() || !seen.insert(path.to_string_lossy().to_lowercase()) {
            return Err(loc::t("BackupInvalidArchive"));
        }
        themes.push((path, data.as_slice()));
    }
    Ok(themes)
}

/// Full backup import prepared in two phases: [`PreparedBackupImport::prepare`]
/// validates the archive and stages theme payloads, and
/// [`PreparedBackupImport::commit_themes`] copies them into the live theme
/// folder. Callers that must persist settings first (the unreadable-settings
/// guard in `replace_settings`) can prepare, save, and only then commit, so a
/// refused settings write never leaves imported theme files behind. Dropping
/// a prepared import removes its staging directory.
pub struct PreparedBackupImport {
    settings: DockSettings,
    root: std::path::PathBuf,
    staging: std::path::PathBuf,
    themes: Vec<std::path::PathBuf>,
}

impl Drop for PreparedBackupImport {
    fn drop(&mut self) {
        remove_temp_dir(&self.staging, "theme staging");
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

    fn rollback(&mut self) {
        for target in self.written.iter().rev() {
            if let Err(err) = std::fs::remove_file(target)
                && err.kind() != std::io::ErrorKind::NotFound
            {
                opentaskbar_core::log::error(format!(
                    "Theme rollback could not remove {}: {err}",
                    target.display()
                ));
            }
        }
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
            if let Err(err) = std::fs::rename(backup, target) {
                opentaskbar_core::log::error(format!(
                    "Theme rollback could not restore {} from {}: {err}",
                    target.display(),
                    backup.display()
                ));
                restored = false;
            }
        }
        if restored {
            remove_temp_dir(&self.rollback, "theme rollback");
        } else {
            opentaskbar_core::log::error(format!(
                "Theme import rollback was incomplete; original files were kept in {}",
                self.rollback.display()
            ));
        }
        remove_temp_dir(&self.staging, "theme staging");
    }
}

impl Drop for ThemeCommit {
    fn drop(&mut self) {
        if !self.finalized {
            self.rollback();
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
        let rollback = unique_dir(&self.root, THEME_ROLLBACK_PREFIX);
        let staging = std::mem::take(&mut self.staging);
        // The staging directory now belongs to the guard; keep this import's
        // Drop from touching a recycled path later in this process.
        self.staging = self.root.join("nonexistent-after-commit");
        let settings = self.settings.clone();
        let mut written: Vec<std::path::PathBuf> = Vec::new();
        let mut backups: Vec<(std::path::PathBuf, std::path::PathBuf)> = Vec::new();
        let committed = (|| -> Result<(), String> {
            std::fs::create_dir_all(&rollback).map_err(|e| e.to_string())?;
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
                        std::fs::rename(&target, &backup).map_err(|e| e.to_string())?;
                        backups.push((target.clone(), backup));
                    }
                    Ok(_) => return Err(loc::t("BackupInvalidArchive")),
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                    Err(err) => return Err(err.to_string()),
                }
                // Track the target before writing: a failed write may still
                // have created or truncated it, and rollback must remove it.
                written.push(target.clone());
                std::fs::write(&target, data).map_err(|e| e.to_string())?;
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
                // Dropping the guard performs the rollback and reports each
                // failed cleanup operation.
                drop(ThemeCommit {
                    settings,
                    staging,
                    rollback,
                    written,
                    backups,
                    finalized: false,
                });
                Err(message)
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
                .unwrap_or_else(|| loc::t("BackupInvalidArchive")));
        }
        let entries = zip_unstore(bytes)?;
        let mut next = preview
            .settings
            .ok_or_else(|| loc::t("BackupNoSettingsInArchive"))?;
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
        let staging = staging_dir(root);
        std::fs::create_dir_all(&staging).map_err(|e| e.to_string())?;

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
            staging,
            themes: themes.into_iter().map(|(rel, _)| rel).collect(),
        })
    }
}
