//! Shared discovery for Rust source gates.

use std::fs;
use std::path::{Path, PathBuf};

pub(crate) const POLICY_CRATES: &[&str] = &[
    "opentaskbar-core",
    "opentaskbar-shell",
    "opentaskbar-platform",
    "opentaskbar-widgets",
    "opentaskbar-app",
];

/// Read the policy sources once so the batch gate can also use them for i18n.
pub(crate) fn policy_sources(root: &Path, errors: &mut Vec<String>) -> Vec<(PathBuf, String)> {
    let mut files = Vec::new();
    for crate_name in POLICY_CRATES {
        rust_files(
            &root.join("crates").join(crate_name).join("src"),
            &mut files,
            errors,
        );
    }
    files
        .into_iter()
        .filter_map(|file| match fs::read_to_string(&file) {
            Ok(text) => Some((file, text)),
            Err(error) => {
                errors.push(format!("cannot read {}: {error}", file.display()));
                None
            }
        })
        .collect()
}

pub(crate) fn rust_files(dir: &Path, out: &mut Vec<PathBuf>, errors: &mut Vec<String>) {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) => {
            errors.push(format!("cannot scan {}: {error}", dir.display()));
            return;
        }
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                errors.push(format!("cannot read entry in {}: {error}", dir.display()));
                continue;
            }
        };
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, out, errors);
        } else if path.extension().is_some_and(|ext| ext == "rs")
            && !path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name == "tests.rs" || name.ends_with("_tests.rs"))
        {
            out.push(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct Fixture(PathBuf);

    impl Drop for Fixture {
        fn drop(&mut self) {
            if let Err(error) = fs::remove_dir_all(&self.0) {
                eprintln!("cannot remove source fixture: {error}");
            }
        }
    }

    #[test]
    fn policy_snapshot_includes_only_its_sources_and_reports_read_errors() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock after Unix epoch")
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "opentaskbar-sources-{}-{nonce}",
            std::process::id()
        ));
        fs::create_dir(&root).expect("create isolated fixture");
        let fixture = Fixture(root);
        let core = fixture.0.join("crates/opentaskbar-core/src");
        let design = fixture.0.join("crates/opentaskbar-design/src");
        for name in POLICY_CRATES {
            fs::create_dir_all(fixture.0.join("crates").join(name).join("src"))
                .expect("create policy source directory");
        }
        fs::create_dir_all(&design).expect("create design fixture");
        fs::write(core.join("lib.rs"), "valid source").expect("write core source");
        fs::write(core.join("tests.rs"), "test source").expect("write excluded test source");
        fs::write(core.join("invalid.rs"), [0xff]).expect("write invalid source");
        fs::write(design.join("lib.rs"), "other crate").expect("write unrelated source");

        let mut errors = Vec::new();
        let sources = policy_sources(&fixture.0, &mut errors);
        assert_eq!(sources, [(core.join("lib.rs"), "valid source".to_owned())]);
        assert_eq!(errors.len(), 1);
        assert!(errors[0].contains("invalid.rs"));

        let mut missing = Vec::new();
        assert_eq!(policy_sources(&fixture.0.join("missing"), &mut missing), []);
        assert_eq!(missing.len(), POLICY_CRATES.len());
        assert!(missing.iter().all(|error| error.contains("cannot scan")));
    }
}
