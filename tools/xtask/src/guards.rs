//! Source-inspection guard tests for the modularized trees.
//!
//! Several unit tests read source text via `concat!(include_str!(...))`. When
//! a new module file is added, those lists must grow too; otherwise the guard
//! silently stops seeing part of the production code. These tests keep the
//! lists in sync with the actual module directories.

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use crate::repo_root;

    fn is_unit_test_file(path: &Path) -> bool {
        path.file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name == "tests.rs" || name.ends_with("_tests.rs"))
    }

    fn rust_files(dir: &Path) -> Vec<PathBuf> {
        let mut files = Vec::new();
        let Ok(entries) = fs::read_dir(dir) else {
            return files;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                files.extend(rust_files(&path));
            } else if path.extension().is_some_and(|ext| ext == "rs") && !is_unit_test_file(&path) {
                files.push(path);
            }
        }
        files.sort();
        files
    }

    fn assert_concat_covers(test_rel: &str, source_dir_rel: &str, prefix: &str, recursive: bool) {
        let root = repo_root();
        let test_text = fs::read_to_string(root.join(test_rel))
            .unwrap_or_else(|error| panic!("cannot read {test_rel}: {error}"));
        let source_dir = root.join(source_dir_rel);
        let files = if recursive {
            rust_files(&source_dir)
        } else {
            let mut files = Vec::new();
            for entry in fs::read_dir(&source_dir).expect("module directory") {
                let path = entry.expect("directory entry").path();
                if path.extension().is_some_and(|ext| ext == "rs") && !is_unit_test_file(&path) {
                    files.push(path);
                }
            }
            files.sort();
            files
        };
        assert!(
            !files.is_empty(),
            "module directory {source_dir_rel} has no Rust files"
        );
        for file in files {
            let relative = file
                .strip_prefix(&source_dir)
                .expect("file lives under source_dir");
            let include_arg = format!("{prefix}{}", relative.to_string_lossy().replace('\\', "/"));
            let needle = format!("include_str!(\"{include_arg}\")");
            assert!(
                test_text.contains(&needle),
                "{test_rel} is missing {needle}; update the concat! list"
            );
        }
    }

    #[test]
    fn settings_concat_lists_cover_every_settings_module() {
        assert_concat_covers(
            "crates/opentaskbar-app/src/ui/settings/tests.rs",
            "crates/opentaskbar-app/src/ui/settings",
            "",
            true,
        );
        assert_concat_covers(
            "crates/opentaskbar-app/tests/verification_suite.rs",
            "crates/opentaskbar-app/src/ui/settings",
            "../src/ui/settings/",
            true,
        );
    }

    #[test]
    fn dock_concat_lists_cover_every_dock_module() {
        assert_concat_covers(
            "crates/opentaskbar-app/src/dock/tests.rs",
            "crates/opentaskbar-app/src/dock",
            "",
            true,
        );
        assert_concat_covers(
            "crates/opentaskbar-app/src/dock/dynamic_island/tests.rs",
            "crates/opentaskbar-app/src/dock/dynamic_island",
            "",
            false,
        );
    }

    #[test]
    fn flyout_concat_lists_cover_every_flyout_module() {
        assert_concat_covers(
            "crates/opentaskbar-ui/src/flyout/tests.rs",
            "crates/opentaskbar-ui/src/flyout",
            "",
            true,
        );
    }
}
