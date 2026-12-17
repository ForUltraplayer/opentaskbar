// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
use crate::*;

// ---------------------------------------------------------------------------
// Full backup (.otbackup) stored-ZIP writer/reader via the workspace `zip` crate.
// `FullBackupArchive.cs` packs manifest + settings + pins + active theme folder.
// ---------------------------------------------------------------------------

/// Creates a ZIP archive with stored (uncompressed) entries.
pub fn zip_store(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    use std::io::Write as _;
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut cursor);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for (name, data) in entries {
            if writer.start_file(name, opts).is_ok() {
                let _ = writer.write_all(data);
            }
        }
        let _ = writer.finish();
    }
    cursor.into_inner()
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
        out.insert(name, data);
    }
    Ok(out)
}

/// Accepts only relative paths made exclusively of normal components.
///
/// Rooted paths (`/Users/...`), drive/UNC prefixes, `.`/`..` and empty
/// components are all rejected. The caller must still verify the joined
/// destination stays under its intended root (see [`target_within_root`]).
pub fn safe_backup_path(name: &str) -> Option<std::path::PathBuf> {
    if name.is_empty()
        || name.contains('\\')
        || name.contains(':')
        || name.split('/').any(str::is_empty)
    {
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

pub fn build_backup(settings: &DockSettings) -> Vec<u8> {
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
    files.push((
        "manifest.json".to_owned(),
        serde_json::to_vec_pretty(&json!({
            "Format": "OpenTaskbarFullBackup",
            "Version": 1,
            "CreatedUtc": chrono_stamp(),
        }))
        .unwrap_or_default(),
    ));
    files.push((
        "settings.json".to_owned(),
        serde_json::to_vec_pretty(settings).unwrap_or_default(),
    ));
    files.push((
        "pins.json".to_owned(),
        serde_json::to_vec_pretty(&pins).unwrap_or_default(),
    ));

    let mut theme_files: Vec<(String, Vec<u8>)> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(theme_folder()) {
        for entry in entries.flatten().filter(|e| e.path().is_file()) {
            let name = entry.file_name().to_string_lossy().into_owned();
            if let Some(rel) = safe_backup_path(&format!("theme/{name}"))
                && let Ok(data) = std::fs::read(entry.path())
            {
                theme_files.push((rel.to_string_lossy().into_owned(), data));
            }
        }
    }
    theme_files.sort_by(|a, b| a.0.cmp(&b.0));
    for (name, data) in &theme_files {
        files.push((name.clone(), data.clone()));
    }
    zip_store(&files)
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
    let settings = entries
        .get("settings.json")
        .and_then(|raw| settings::parse_settings_json(raw).ok());
    let pinned_apps = entries
        .get("pins.json")
        .and_then(|raw| serde_json::from_slice::<Value>(raw).ok())
        .and_then(|v| v.get("PinnedApps")?.as_array().map(Vec::len))
        .unwrap_or(0);
    let theme_files = entries.keys().filter(|k| k.starts_with("theme/")).count();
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
pub fn theme_entries(entries: &BTreeMap<String, Vec<u8>>) -> Vec<(std::path::PathBuf, &[u8])> {
    entries
        .iter()
        .filter_map(|(name, data)| {
            let rel = name.strip_prefix("theme/")?;
            let path = safe_backup_path(rel)?;
            (!path.as_os_str().is_empty()).then_some((path, data.as_slice()))
        })
        .collect()
}

/// Rejects archive entries that resolve to the same Windows destination.
/// Otherwise one entry could overwrite another and the rollback bookkeeping
/// (which keys backups by relative path) would no longer match the targets.
fn ensure_unique_theme_targets(themes: &[(std::path::PathBuf, &[u8])]) -> Result<(), String> {
    let mut seen = HashSet::new();
    for (rel, _) in themes {
        if !seen.insert(rel.to_string_lossy().to_lowercase()) {
            return Err(loc::t("BackupInvalidArchive"));
        }
    }
    Ok(())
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
        let _ = std::fs::remove_dir_all(&self.staging);
    }
}

/// Failure from the theme commit pass. `rollback_restored` is false when at
/// least one original file could not be put back, in which case the rollback
/// directory must be preserved.
struct CommitError {
    message: String,
    rollback_restored: bool,
}

impl CommitError {
    fn restored(message: String) -> Self {
        Self {
            message,
            rollback_restored: true,
        }
    }
}

impl PreparedBackupImport {
    pub fn settings(&self) -> &DockSettings {
        &self.settings
    }

    /// Copies the staged theme payloads into the live folder and returns the
    /// imported settings. Any pre-existing target is moved aside first and
    /// restored if a later write fails, so the theme folder is never left in a
    /// partially imported state.
    pub fn commit_themes(mut self) -> Result<DockSettings, String> {
        let rollback = unique_dir(&self.root, THEME_ROLLBACK_PREFIX);
        let committed = self.commit_themes_inner(&rollback);
        let rollback_restored = match &committed {
            Ok(()) => true,
            Err(err) => err.rollback_restored,
        };
        if rollback_restored {
            let _ = std::fs::remove_dir_all(&rollback);
        } else {
            opentaskbar_core::log::error(format!(
                "Theme import rollback was incomplete; original files were kept in {}",
                rollback.display()
            ));
        }
        let _ = std::fs::remove_dir_all(&self.staging);
        // The staging folder is gone either way; keep Drop from removing a
        // recycled path later in this process.
        self.staging = self.root.join("nonexistent-after-commit");
        committed.map_err(|err| err.message)?;
        Ok(self.settings.clone())
    }

    fn commit_themes_inner(&self, rollback: &std::path::Path) -> Result<(), CommitError> {
        std::fs::create_dir_all(rollback).map_err(|e| CommitError::restored(e.to_string()))?;
        let mut written: Vec<std::path::PathBuf> = Vec::new();
        let mut backups: Vec<(std::path::PathBuf, std::path::PathBuf)> = Vec::new();
        let committed = (|| -> Result<(), String> {
            for rel in &self.themes {
                let source = self.staging.join(rel);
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
        if let Err(message) = committed {
            for target in written.iter().rev() {
                let _ = std::fs::remove_file(target);
            }
            let mut rollback_restored = true;
            for (target, backup) in backups.iter().rev() {
                if let Some(parent) = target.parent()
                    && std::fs::create_dir_all(parent).is_err()
                {
                    rollback_restored = false;
                }
                if std::fs::rename(backup, target).is_err() {
                    rollback_restored = false;
                }
            }
            return Err(CommitError {
                message,
                rollback_restored,
            });
        }
        Ok(())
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

        std::fs::create_dir_all(root).map_err(|e| e.to_string())?;
        let staging = staging_dir(root);
        std::fs::create_dir_all(&staging).map_err(|e| e.to_string())?;

        let themes = theme_entries(&entries);
        let staged = (|| -> Result<(), String> {
            ensure_unique_theme_targets(&themes)?;
            for (rel, data) in &themes {
                let target = target_within_root(&staging, rel)?;
                std::fs::write(&target, data).map_err(|e| e.to_string())?;
            }
            Ok(())
        })();
        if let Err(err) = staged {
            let _ = std::fs::remove_dir_all(&staging);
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
