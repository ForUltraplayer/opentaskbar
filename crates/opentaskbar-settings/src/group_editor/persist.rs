//! Commits an editor decision to the settings file.
//!
//! The editor never writes the snapshot it started from: it re-reads the
//! latest file under the settings write lock, applies exactly one core edit
//! (create/update or ungroup) and writes the result, so concurrent changes by
//! the dock or Settings survive. The dock picks the change up through the
//! reload broadcast the caller sends afterwards.

use std::io;
use std::path::Path;

use opentaskbar_core::settings::{self, AppGroupDraft, DockSettings};

/// What the editor asks to persist.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum EditorCommit {
    /// Create a group (`group_id: None`) or replace an existing one.
    Upsert(AppGroupDraft),
    /// Dissolve the group: its members go back on the dock in its place.
    Ungroup(String),
}

/// Applies `commit` to the latest settings at `path` and writes them.
///
/// A missing file starts from defaults; an unreadable file is never
/// overwritten. Returns the saved group id for an upsert and the ungrouped
/// id for an ungroup.
pub(crate) fn commit(path: &Path, commit: &EditorCommit) -> io::Result<String> {
    let mut saved_id = String::new();
    settings::update_settings(path, |loaded| {
        let mut latest = match loaded {
            Ok(latest) => latest,
            Err(error) if error.kind() == io::ErrorKind::NotFound => DockSettings::default(),
            Err(error) => {
                return Err(io::Error::new(
                    error.kind(),
                    format!("settings file is unreadable; refusing to overwrite it ({error})"),
                ));
            }
        };
        saved_id = apply(&mut latest, commit)?;
        Ok(Some(latest))
    })?;
    Ok(saved_id)
}

/// Applies `commit` to `settings` in memory.
pub(crate) fn apply(settings: &mut DockSettings, commit: &EditorCommit) -> io::Result<String> {
    match commit {
        EditorCommit::Upsert(draft) => settings::upsert_group(settings, draft).map_err(|error| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("app group rejected: {error:?}"),
            )
        }),
        EditorCommit::Ungroup(group_id) => {
            if settings::ungroup(settings, group_id) {
                Ok(group_id.clone())
            } else {
                Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("app group '{group_id}' no longer exists"),
                ))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opentaskbar_core::settings::DockAppGroup;

    fn temp_settings_path(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "otb-group-editor-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_nanos())
                .unwrap_or_default()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("settings.json")
    }

    fn draft(group_id: Option<&str>, name: &str, members: &[&str]) -> AppGroupDraft {
        AppGroupDraft {
            group_id: group_id.map(str::to_owned),
            name: name.to_owned(),
            members: members.iter().map(|member| (*member).to_owned()).collect(),
        }
    }

    #[test]
    fn create_writes_the_group_to_a_missing_file() {
        let path = temp_settings_path("create");
        let id = commit(
            &path,
            &EditorCommit::Upsert(draft(None, "Work", &[r"C:\Apps\a.exe", r"C:\Apps\b.exe"])),
        )
        .unwrap();
        let saved = settings::try_load_from(&path).unwrap();
        assert_eq!(saved.app_groups.len(), 1);
        assert_eq!(saved.app_groups[0].id, id);
        assert_eq!(saved.app_groups[0].name, "Work");
        assert_eq!(
            saved.app_groups[0].executable_paths,
            vec![r"C:\Apps\a.exe".to_owned(), r"C:\Apps\b.exe".to_owned()]
        );
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn edit_keeps_concurrent_changes_from_the_file() {
        let path = temp_settings_path("edit");
        let mut on_disk = DockSettings::default();
        on_disk.app_groups.push(DockAppGroup {
            id: "work".to_owned(),
            name: "Work".to_owned(),
            executable_paths: vec![r"C:\Apps\a.exe".to_owned()],
        });
        // A change made elsewhere after the editor opened.
        on_disk
            .user_pinned_apps
            .push(r"C:\Apps\other.exe".to_owned());
        settings::save_to(&path, &on_disk).unwrap();

        commit(
            &path,
            &EditorCommit::Upsert(draft(
                Some("work"),
                "Work tools",
                &[r"C:\Apps\a.exe", r"C:\Apps\c.exe"],
            )),
        )
        .unwrap();
        let saved = settings::try_load_from(&path).unwrap();
        assert_eq!(saved.app_groups.len(), 1);
        assert_eq!(saved.app_groups[0].name, "Work tools");
        assert_eq!(saved.app_groups[0].executable_paths.len(), 2);
        assert!(
            saved
                .user_pinned_apps
                .iter()
                .any(|pin| pin == r"C:\Apps\other.exe")
        );
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn ungroup_removes_the_group_and_unknown_groups_fail() {
        let path = temp_settings_path("ungroup");
        let mut on_disk = DockSettings::default();
        on_disk.app_groups.push(DockAppGroup {
            id: "work".to_owned(),
            name: "Work".to_owned(),
            executable_paths: vec![r"C:\Apps\a.exe".to_owned(), r"C:\Apps\b.exe".to_owned()],
        });
        settings::save_to(&path, &on_disk).unwrap();

        commit(&path, &EditorCommit::Ungroup("work".to_owned())).unwrap();
        let saved = settings::try_load_from(&path).unwrap();
        assert_eq!(saved.app_groups.len(), 0);
        for member in [r"C:\Apps\a.exe", r"C:\Apps\b.exe"] {
            assert!(saved.user_pinned_apps.iter().any(|pin| pin == member));
        }

        let error = commit(&path, &EditorCommit::Ungroup("work".to_owned())).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
        let error = commit(
            &path,
            &EditorCommit::Upsert(draft(Some("missing"), "Gone", &[r"C:\Apps\a.exe"])),
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn unreadable_settings_are_never_overwritten() {
        let path = temp_settings_path("unreadable");
        std::fs::write(&path, "{ not json").unwrap();
        let result = commit(
            &path,
            &EditorCommit::Upsert(draft(None, "Work", &[r"C:\Apps\a.exe"])),
        );
        assert!(result.is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ not json");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}
