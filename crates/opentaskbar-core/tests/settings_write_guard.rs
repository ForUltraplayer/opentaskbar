//! Process-wide settings write guard used by Safe Mode.
//!
//! This file intentionally contains one test: the guard is a process global,
//! and integration-test binaries run their tests in parallel. Keeping the
//! mutation alone in its own binary makes the test deterministic.

// Tests exercise failure paths by design.
#![allow(
    clippy::expect_used,
    clippy::let_underscore_must_use,
    clippy::let_underscore_untyped
)]

use std::path::PathBuf;

use opentaskbar_core::settings::{self, DockSettings};

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |duration| duration.as_nanos());
        let path =
            std::env::temp_dir().join(format!("opentaskbar-{tag}-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Guard;

impl Drop for Guard {
    fn drop(&mut self) {
        settings::set_settings_writes_blocked(false);
    }
}

#[test]
fn blocked_writes_and_backups_leave_the_user_file_untouched() {
    let dir = TempDir::new("settings-write-guard");
    let path = dir.0.join("settings.json");
    settings::save_to(&path, &DockSettings::default()).expect("initial save");
    let before = std::fs::read(&path).expect("read original");

    let _guard = Guard;
    settings::set_settings_writes_blocked(true);

    let changed = DockSettings {
        animations_enabled: !DockSettings::default().animations_enabled,
        ..DockSettings::default()
    };
    let error = settings::save_to(&path, &changed).expect_err("blocked save must fail");
    assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);

    let preserving_error = settings::save_preserving_unreadable(&path, &changed)
        .expect_err("blocked preserving save must fail");
    assert_eq!(
        preserving_error.kind(),
        std::io::ErrorKind::PermissionDenied
    );

    let overwrite_error = settings::overwrite_rejected_settings(&path, &changed)
        .expect_err("blocked overwrite must fail");
    assert_eq!(overwrite_error.kind(), std::io::ErrorKind::PermissionDenied);

    // A rejected-file backup is a write too: no `settings.json.backup-*`
    // sibling may appear while the guard is set.
    settings::backup_invalid_settings(&path);

    assert_eq!(std::fs::read(&path).expect("read after"), before);
    let siblings: Vec<_> = std::fs::read_dir(&dir.0)
        .expect("list temp dir")
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        // The advisory lock file is a normal artifact of the settings lock.
        .filter(|name| name != ".settings.json.lock")
        .collect();
    assert_eq!(siblings, vec!["settings.json".to_owned()]);
}
