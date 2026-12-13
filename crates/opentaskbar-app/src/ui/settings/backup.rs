// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
use crate::ui::settings::*;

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

/// Reads stored ZIP entries (rejects compressed entries with a clear error).
pub fn zip_unstore(bytes: &[u8]) -> Result<BTreeMap<String, Vec<u8>>, String> {
    use std::io::Read as _;
    let mut archive =
        zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| e.to_string())?;
    let mut out = BTreeMap::new();
    for i in 0..archive.len() {
        let mut file = archive.by_index(i).map_err(|e| e.to_string())?;
        if file.compression() != zip::CompressionMethod::Stored {
            return Err(loc::t("BackupCompressedEntriesUnsupported"));
        }
        let name = file.name().map_err(|e| e.to_string())?.into_owned();
        let mut data = Vec::with_capacity(file.size() as usize);
        file.read_to_end(&mut data).map_err(|e| e.to_string())?;
        out.insert(name, data);
    }
    Ok(out)
}

pub fn safe_backup_path(name: &str) -> Option<std::path::PathBuf> {
    let path = std::path::Path::new(name);
    if path.is_absolute()
        || name.contains('\\')
        || name.contains(':')
        || path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return None;
    }
    Some(path.to_path_buf())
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
    let manifest_ok = entries
        .get("manifest.json")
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
    let settings = entries
        .get("settings.json")
        .and_then(|raw| serde_json::from_slice::<DockSettings>(raw).ok());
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

pub fn staging_dir(root: &std::path::Path) -> std::path::PathBuf {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    root.join(format!(
        "{THEME_STAGING_PREFIX}{}-{unique}",
        std::process::id()
    ))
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

impl PreparedBackupImport {
    pub fn settings(&self) -> &DockSettings {
        &self.settings
    }

    /// Copies the staged theme payloads into the live folder, removes the
    /// staging directory, and returns the imported settings.
    pub fn commit_themes(mut self) -> Result<DockSettings, String> {
        let committed = (|| -> Result<(), String> {
            for rel in &self.themes {
                let source = self.staging.join(rel);
                let target = self.root.join(rel);
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                }
                let data = std::fs::read(&source).map_err(|e| e.to_string())?;
                std::fs::write(&target, data).map_err(|e| e.to_string())?;
            }
            Ok(())
        })();
        let _ = std::fs::remove_dir_all(&self.staging);
        // The staging folder is gone either way; keep Drop from removing a
        // recycled path later in this process.
        self.staging = self.root.join("nonexistent-after-commit");
        committed?;
        Ok(self.settings.clone())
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
            for (rel, data) in &themes {
                let target = staging.join(rel);
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                }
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
