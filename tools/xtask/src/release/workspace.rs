//! Serialize writes and stage complete release bundles before replacing live output.

use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) struct Lock(PathBuf);

impl Lock {
    pub(super) fn acquire(root: &Path) -> Result<Self, String> {
        let artifacts = root.join("artifacts");
        fs::create_dir_all(&artifacts).map_err(|error| error.to_string())?;
        let path = artifacts.join("release.lock");
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|error| {
                format!("cannot acquire {}: {error}; if no release process is running, remove the stale lock", path.display())
            })?;
        Ok(Self(path))
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

pub(super) struct Stage {
    path: PathBuf,
}

impl Stage {
    pub(super) fn new(parent: &Path, label: &str) -> Result<Self, String> {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos();
        let path = parent.join(format!(".{label}-{}-{nanos}", std::process::id()));
        fs::create_dir(&path).map_err(|error| error.to_string())?;
        Ok(Self { path })
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    /// Promote a fully verified bundle on the same filesystem. Keep the last
    /// successful release until promotion succeeds; never delete a backup
    /// left by an interrupted promotion automatically.
    pub(super) fn promote(&self, live: &Path) -> Result<(), String> {
        let backup = live.with_extension("backup");
        if backup.exists() {
            return Err(format!(
                "recover or remove {} before packaging",
                backup.display()
            ));
        }
        if live.exists() {
            fs::rename(live, &backup).map_err(|error| error.to_string())?;
        }
        if let Err(error) = fs::rename(&self.path, live) {
            if backup.exists()
                && let Err(restore) = fs::rename(&backup, live)
            {
                return Err(format!(
                    "promotion failed: {error}; restore {} manually: {restore}",
                    backup.display()
                ));
            }
            return Err(format!("promotion failed: {error}"));
        }
        if backup.exists()
            && let Err(error) = fs::remove_dir_all(&backup)
        {
            eprintln!("warning: could not remove {}: {error}", backup.display());
        }
        Ok(())
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        if self.path.exists() {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

/// Removes generated release bundles under `artifacts/`.
///
/// The directories are `release`, `msi-rust`, `msix-rust` and `zip-cache`. This
/// command does not remove the Cargo target directory. `--dry-run` only prints
/// the paths; `--yes` deletes them.
pub(super) fn clean(args: &[String]) -> Result<(), String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!("Usage: cargo xtask release clean [--dry-run|--yes]");
        return Ok(());
    }
    let [mode] = args else {
        return Err("clean requires --dry-run or --yes".to_owned());
    };
    if !matches!(mode.as_str(), "--dry-run" | "--yes") {
        return Err("clean requires --dry-run or --yes".to_owned());
    }
    let artifacts = crate::repo_root().join("artifacts");
    for name in ["release", "msi-rust", "msix-rust", "zip-cache"] {
        let path = artifacts.join(name);
        println!("Remove {}", path.display());
        if mode == "--yes" && path.exists() {
            fs::remove_dir_all(&path).map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn promotion_replaces_old_bundle_and_lock_is_exclusive() {
        let directory =
            Stage::new(&std::env::temp_dir(), "release-workspace-test").expect("test directory");
        let root = directory.path();
        let lock = Lock::acquire(root).expect("first lock");
        assert!(Lock::acquire(root).is_err());
        drop(lock);
        assert!(Lock::acquire(root).is_ok());
        let live = root.join("artifacts/release");
        fs::create_dir(&live).expect("existing release");
        fs::write(live.join("old"), b"old").expect("old bundle");
        let stage = Stage::new(&root.join("artifacts"), "new-bundle").expect("stage");
        fs::write(stage.path().join("new"), b"new").expect("new bundle");
        stage.promote(&live).expect("promotion");
        assert!(live.join("new").is_file());
        assert!(!live.join("old").exists());
        assert!(!live.with_extension("backup").exists());
    }
}
